//! Vault/OpenBao KV v2 storage: one KV secret per Secrets API secret, holding only the sealed record.
//!
//! Paths: `{mount}/data/{prefix}/{network}/{blog}/{name}` for a site, `{mount}/data/{prefix}/{network}/network/{name}`
//! for a network. The stored data is `{"record": base64(SealedRecord::to_bytes())}`, so a KV export without the
//! keyring reveals nothing, and the local keyring works over Vault storage as well as Transit does.
//!
//! [`SecretStorage::store_if`] is an optimistic offline lock on KV v2's check-and-set: it reads the record and its
//! version, compares the record with what the caller expects, and writes with `cas` set to that version. Two
//! replicas racing the same secret never coordinate; the loser sees [`SecretsError::Conflict`].

use std::rc::Rc;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use speedyspec_secrets_contracts::{Scope, SealedRecord, SecretName, SecretStorage, SecretsError};

use crate::client::{Method, VaultClient, VaultRequest, VaultResponse};

/// The [`SecretStorage`] adapter for Vault/OpenBao KV v2.
pub struct VaultKvStorage {
    client: Rc<VaultClient>,
    mount: String,
    prefix: String,
}

#[derive(serde::Deserialize)]
struct DataAnswer<'a> {
    #[serde(borrow)]
    data: DataBody<'a>,
}

#[derive(serde::Deserialize)]
struct DataBody<'a> {
    #[serde(borrow)]
    data: Option<Stored<'a>>,
    metadata: Version,
}

#[derive(serde::Deserialize)]
struct Stored<'a> {
    record: &'a str,
}

#[derive(serde::Deserialize)]
struct Version {
    version: u64,
}

#[derive(serde::Deserialize)]
struct MetadataAnswer {
    data: Metadata,
}

#[derive(serde::Deserialize)]
struct Metadata {
    current_version: u64,
    #[serde(default)]
    versions: std::collections::HashMap<String, VersionState>,
}

#[derive(serde::Deserialize)]
struct VersionState {
    #[serde(default)]
    deletion_time: String,
    #[serde(default)]
    destroyed: bool,
}

#[derive(serde::Deserialize)]
struct ListAnswer {
    data: Keys,
}

#[derive(serde::Deserialize)]
struct Keys {
    keys: Vec<String>,
}

#[derive(serde::Serialize)]
struct Write<'a> {
    data: WriteData<'a>,
    #[serde(skip_serializing_if = "Option::is_none")]
    options: Option<Cas>,
}

#[derive(serde::Serialize)]
struct WriteData<'a> {
    record: &'a str,
}

#[derive(serde::Serialize)]
struct Cas {
    cas: u64,
}

impl VaultKvStorage {
    pub fn new(client: Rc<VaultClient>, mount: &str, prefix: &str) -> VaultKvStorage {
        VaultKvStorage {
            client,
            mount: mount.trim_matches('/').to_owned(),
            prefix: prefix.trim_matches('/').to_owned(),
        }
    }

    fn dir(&self, scope: &Scope) -> String {
        match scope {
            Scope::Site { network, blog } => format!("{}/{network}/{blog}", self.prefix),
            Scope::Network { network } => format!("{}/{network}/network", self.prefix),
        }
    }

    fn data_path(&self, scope: &Scope, name: &SecretName) -> String {
        format!("{}/data/{}/{}", self.mount, self.dir(scope), name.as_str())
    }

    fn metadata_path(&self, scope: &Scope, name: &SecretName) -> String {
        format!(
            "{}/metadata/{}/{}",
            self.mount,
            self.dir(scope),
            name.as_str()
        )
    }

    /// The record and the version holding it; `None` when there is none, or its latest version is deleted.
    fn read(
        &self,
        scope: &Scope,
        name: &SecretName,
    ) -> Result<Option<(SealedRecord, u64)>, SecretsError> {
        let Some(response) = self.client.call(VaultRequest::new(
            Method::Get,
            self.data_path(scope, name),
            None,
        ))?
        else {
            return Ok(None);
        };
        refuse_client_error(&response)?;
        let answer: DataAnswer<'_> = response.parse()?;
        let Some(stored) = answer.data.data else {
            return Ok(None);
        };
        let bytes = STANDARD
            .decode(stored.record)
            .map_err(|_| SecretsError::Tampered)?;
        let record = SealedRecord::from_bytes(&bytes).map_err(|_| SecretsError::Tampered)?;
        Ok(Some((record, answer.data.metadata.version)))
    }

    /// The version a create must check-and-set against, after the data read found no record: 0 when the secret
    /// has never existed, or its current version when that version is deleted or destroyed (outside SpeedySpec).
    /// A live current version means another writer created it between the two reads: [`SecretsError::Conflict`].
    fn create_version(&self, scope: &Scope, name: &SecretName) -> Result<u64, SecretsError> {
        let Some(response) = self.client.call(VaultRequest::new(
            Method::Get,
            self.metadata_path(scope, name),
            None,
        ))?
        else {
            return Ok(0);
        };
        refuse_client_error(&response)?;
        let answer: MetadataAnswer = response.parse()?;
        let current = answer.data.current_version;
        let gone = answer
            .data
            .versions
            .get(&current.to_string())
            .is_some_and(|v| v.destroyed || !v.deletion_time.is_empty());
        if current == 0 || gone {
            Ok(current)
        } else {
            Err(SecretsError::Conflict)
        }
    }

    fn write(
        &self,
        scope: &Scope,
        name: &SecretName,
        record: &SealedRecord,
        cas: Option<u64>,
    ) -> Result<(), SecretsError> {
        let encoded = STANDARD.encode(record.to_bytes()?);
        let body = Write {
            data: WriteData { record: &encoded },
            options: cas.map(|cas| Cas { cas }),
        };
        let Some(response) = self
            .client
            .call(VaultRequest::post(self.data_path(scope, name), &body))?
        else {
            return Err(SecretsError::Storage(
                "vault has no such KV mount (404)".to_owned(),
            ));
        };
        if response.status == 400 && response.error_mentions("check-and-set") {
            return Err(SecretsError::Conflict);
        }
        refuse_client_error(&response)
    }
}

/// A 4xx that isn't 403 or 404 (those the client maps) is a refused request, never retried as a conflict.
fn refuse_client_error(response: &VaultResponse) -> Result<(), SecretsError> {
    if (200..300).contains(&response.status) {
        Ok(())
    } else {
        Err(SecretsError::Storage(format!(
            "vault refused the request ({})",
            response.status
        )))
    }
}

impl SecretStorage for VaultKvStorage {
    fn load(&self, scope: &Scope, name: &SecretName) -> Result<Option<SealedRecord>, SecretsError> {
        Ok(self.read(scope, name)?.map(|(record, _)| record))
    }

    fn store(
        &self,
        scope: &Scope,
        name: &SecretName,
        record: &SealedRecord,
    ) -> Result<(), SecretsError> {
        self.write(scope, name, record, None)
    }

    fn store_if(
        &self,
        scope: &Scope,
        name: &SecretName,
        expected: Option<&SealedRecord>,
        record: &SealedRecord,
    ) -> Result<(), SecretsError> {
        let stored = self.read(scope, name)?;
        if stored.as_ref().map(|(r, _)| r) != expected {
            return Err(SecretsError::Conflict);
        }
        let version = match stored {
            Some((_, version)) => version,
            None => self.create_version(scope, name)?,
        };
        self.write(scope, name, record, Some(version))
    }

    fn delete(&self, scope: &Scope, name: &SecretName) -> Result<bool, SecretsError> {
        let path = self.metadata_path(scope, name);
        if self
            .client
            .call(VaultRequest::new(Method::Get, path.clone(), None))?
            .is_none()
        {
            return Ok(false);
        }
        // Every version and the metadata: a deleted secret leaves nothing behind.
        match self
            .client
            .call(VaultRequest::new(Method::Delete, path, None))?
        {
            None => Ok(false),
            Some(response) => refuse_client_error(&response).map(|()| true),
        }
    }

    fn names(&self, scope: &Scope) -> Result<Vec<SecretName>, SecretsError> {
        let path = format!("{}/metadata/{}", self.mount, self.dir(scope));
        let Some(response) = self
            .client
            .call(VaultRequest::new(Method::List, path, None))?
        else {
            return Ok(Vec::new());
        };
        refuse_client_error(&response)?;
        let answer: ListAnswer = response.parse()?;
        Ok(answer
            .data
            .keys
            .iter()
            .filter(|k| !k.ends_with('/'))
            .filter_map(|k| SecretName::new(k).ok())
            .collect())
    }
}

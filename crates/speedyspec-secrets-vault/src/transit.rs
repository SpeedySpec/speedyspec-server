//! The Vault/OpenBao Transit keyring: data keys are wrapped by one operator-created Transit key with
//! `derived=true`, using the scope as the derivation context, so each site and network gets its own key and the
//! master key never leaves Vault. Nothing here creates or rotates keys: give the runtime a policy with `update`
//! (never `create`) on `encrypt`, `decrypt`, `rewrap` and `hmac` for that one key.
//!
//! The keyring id is `vault-transit:{mount}/{key}`, and a wrapped key's id is Transit's version (`v3`), so
//! `SecretsApi::rotate_secret` skips records already under the latest version. Fingerprints come from Transit's
//! `hmac` over `{scope label}\0{value}`; they change after the Transit key is rotated, but stored fingerprints are
//! never recomputed.

use std::rc::Rc;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use speedyspec_secrets_contracts::{DataKey, Keyring, Scope, SecretsError, WrappedKey, Zeroizing};

use crate::client::{VaultClient, VaultRequest, VaultResponse};

/// The [`Keyring`] adapter for Vault/OpenBao Transit.
pub struct TransitKeyring {
    client: Rc<VaultClient>,
    mount: String,
    key: String,
    id: String,
}

#[derive(serde::Serialize)]
struct Encrypt<'a> {
    plaintext: &'a str,
    context: &'a str,
}

#[derive(serde::Serialize)]
struct Decrypt<'a> {
    ciphertext: &'a str,
    context: &'a str,
}

#[derive(serde::Serialize)]
struct Hmac<'a> {
    input: &'a str,
}

#[derive(serde::Deserialize)]
struct Answer<'a> {
    #[serde(borrow)]
    data: AnswerData<'a>,
}

#[derive(serde::Deserialize)]
struct AnswerData<'a> {
    #[serde(borrow, default)]
    ciphertext: Option<&'a str>,
    #[serde(borrow, default)]
    plaintext: Option<&'a str>,
    #[serde(borrow, default)]
    hmac: Option<&'a str>,
}

impl TransitKeyring {
    pub fn new(client: Rc<VaultClient>, mount: &str, key: &str) -> TransitKeyring {
        let mount = mount.trim_matches('/').to_owned();
        let key = key.trim_matches('/').to_owned();
        TransitKeyring {
            client,
            id: format!("vault-transit:{mount}/{key}"),
            mount,
            key,
        }
    }

    fn context(scope: &Scope) -> String {
        STANDARD.encode(scope.aad_label())
    }

    /// The ciphertext as Vault wants it, checked before any call so a foreign record costs Vault nothing:
    /// another keyring, or a key id other than the ciphertext's own version, is [`SecretsError::KeyMismatch`] (a
    /// key this keyring doesn't hold, as the port's table says); bytes that aren't a Transit ciphertext are
    /// [`SecretsError::Tampered`].
    fn ciphertext<'a>(&self, wrapped: &'a WrappedKey) -> Result<&'a str, SecretsError> {
        if wrapped.keyring() != self.id {
            return Err(SecretsError::KeyMismatch);
        }
        let text = std::str::from_utf8(wrapped.bytes()).map_err(|_| SecretsError::Tampered)?;
        match version_of(text) {
            None => Err(SecretsError::Tampered),
            Some(v) if v == wrapped.key_id() => Ok(text),
            Some(_) => Err(SecretsError::KeyMismatch),
        }
    }

    fn post(&self, op: &str, body: &impl serde::Serialize) -> Result<VaultResponse, SecretsError> {
        let path = match op {
            "hmac" => format!("{}/hmac/{}/sha2-256", self.mount, self.key),
            _ => format!("{}/{op}/{}", self.mount, self.key),
        };
        let response = self
            .client
            .call(VaultRequest::post(path, body))?
            .ok_or_else(|| {
                SecretsError::Unavailable("vault has no such Transit mount (404)".to_owned())
            })?;
        if (200..300).contains(&response.status) {
            return Ok(response);
        }
        // Decrypt and rewrap refusals, mapped as the Keyring port's table says.
        if response.error_mentions("too old")
            || response.error_mentions("too new")
            || response.error_mentions("not found")
        {
            return Err(SecretsError::KeyMismatch);
        }
        if response.error_mentions("message authentication failed")
            || response.error_mentions("invalid ciphertext")
        {
            return Err(SecretsError::Tampered);
        }
        Err(SecretsError::Storage(format!(
            "vault refused the Transit request ({})",
            response.status
        )))
    }

    /// A wrapped key from an `encrypt` or `rewrap` answer.
    fn wrapped_from(&self, response: &VaultResponse) -> Result<WrappedKey, SecretsError> {
        let answer: Answer<'_> = response.parse()?;
        let ciphertext = answer.data.ciphertext.ok_or_else(|| {
            SecretsError::Unavailable("vault answered without a ciphertext".to_owned())
        })?;
        let version = version_of(ciphertext).ok_or_else(|| {
            SecretsError::Unavailable("vault answered with an unknown ciphertext form".to_owned())
        })?;
        Ok(WrappedKey::new(
            self.id.clone(),
            version,
            ciphertext.as_bytes().to_vec(),
        ))
    }
}

/// `v3` from `vault:v3:…`.
fn version_of(ciphertext: &str) -> Option<&str> {
    let rest = ciphertext.strip_prefix("vault:")?;
    let (version, body) = rest.split_once(':')?;
    let digits = version.strip_prefix('v')?;
    (!digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit()) && !body.is_empty())
        .then_some(version)
}

impl Keyring for TransitKeyring {
    fn id(&self) -> &str {
        &self.id
    }

    fn wrap(&self, scope: &Scope, key: &DataKey) -> Result<WrappedKey, SecretsError> {
        let plaintext = Zeroizing::new(STANDARD.encode(key.as_bytes()));
        let context = Self::context(scope);
        let response = self.post(
            "encrypt",
            &Encrypt {
                plaintext: &plaintext,
                context: &context,
            },
        )?;
        self.wrapped_from(&response)
    }

    fn unwrap(&self, scope: &Scope, wrapped: &WrappedKey) -> Result<DataKey, SecretsError> {
        let ciphertext = self.ciphertext(wrapped)?;
        let context = Self::context(scope);
        let response = self.post(
            "decrypt",
            &Decrypt {
                ciphertext,
                context: &context,
            },
        )?;
        let answer: Answer<'_> = response.parse()?;
        let encoded = answer.data.plaintext.ok_or(SecretsError::Tampered)?;
        let bytes = Zeroizing::new(
            STANDARD
                .decode(encoded)
                .map_err(|_| SecretsError::Tampered)?,
        );
        DataKey::from_slice(&bytes).map_err(|_| SecretsError::Tampered)
    }

    fn rewrap(&self, scope: &Scope, wrapped: &WrappedKey) -> Result<WrappedKey, SecretsError> {
        let ciphertext = self.ciphertext(wrapped)?;
        let context = Self::context(scope);
        let response = self.post(
            "rewrap",
            &Decrypt {
                ciphertext,
                context: &context,
            },
        )?;
        self.wrapped_from(&response)
    }

    fn fingerprint(&self, scope: &Scope, value: &[u8]) -> Result<String, SecretsError> {
        let mut input = Zeroizing::new(scope.aad_label().into_bytes());
        input.push(0);
        input.extend_from_slice(value);
        let input = Zeroizing::new(STANDARD.encode(&*input));
        let response = self.post("hmac", &Hmac { input: &input })?;
        let answer: Answer<'_> = response.parse()?;
        let mac = answer
            .data
            .hmac
            .and_then(|h| h.rsplit_once(':'))
            .and_then(|(_, b64)| STANDARD.decode(b64).ok())
            .filter(|m| m.len() >= 8)
            .ok_or_else(|| {
                SecretsError::Unavailable("vault answered without an hmac".to_owned())
            })?;
        Ok(mac[..8].iter().map(|b| format!("{b:02x}")).collect())
    }
}

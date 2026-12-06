//! The members area's connection secrets, over the Secrets API: the composition root's Adapter for the admin API's
//! `ConnectionSecrets` port, kept here so the admin crates never depend on the Secrets implementation.

use std::rc::Rc;

use speedyspec_admin_members_contracts::{ConnectionSecrets, MembersError, SecretRef};
use speedyspec_secrets::{CurrentScope, SecretsApi};
use speedyspec_secrets_contracts::{Scope, Secret, SecretVersion, SecretsError};

/// The Secrets API's Service Layer over the storage and keyring bound when it is called; an error when none is.
pub(crate) type SecretsApiSource = Rc<dyn Fn() -> Result<SecretsApi, SecretsError>>;

/// The fixed description of a secret store failure.
const SECRETS_FAILED: &str = "the connection secret store failed";

/// [`ConnectionSecrets`] over the Secrets API, in the current network's scope (Adapter). A secret is named by its
/// [`SecretRef`] (`member.{uuid}.db-password`, `member.{uuid}.token`). No error carries a value or a backend message.
pub(crate) struct SecretsConnectionSecrets {
    api: SecretsApiSource,
    scope: Rc<dyn CurrentScope>,
}

impl SecretsConnectionSecrets {
    /// The adapter over the Secrets API `api` builds, in the network `scope` names.
    pub(crate) fn new(api: SecretsApiSource, scope: Rc<dyn CurrentScope>) -> Self {
        Self { api, scope }
    }

    /// The Service Layer and the network scope; an unbound Secrets API is the `members` area unavailable.
    fn open(&self) -> Result<(SecretsApi, Scope), MembersError> {
        let api = (self.api)().map_err(secrets_error)?;
        let (network, _) = self.scope.current().map_err(secrets_error)?;
        Ok((api, Scope::Network { network }))
    }
}

/// The members error for a Secrets API error: unavailable is the `members` area unavailable, anything else a fixed
/// description.
fn secrets_error(e: SecretsError) -> MembersError {
    match e {
        SecretsError::Unavailable(_) => MembersError::Unavailable { area: "members" },
        _ => MembersError::Secrets(SECRETS_FAILED),
    }
}

impl ConnectionSecrets for SecretsConnectionSecrets {
    fn put(&self, secret: &SecretRef, value: &[u8], actor: u64) -> Result<(), MembersError> {
        let (api, scope) = self.open()?;
        api.set(&scope, secret.name(), value, actor)
            .map_err(secrets_error)
    }

    fn reveal(&self, secret: &SecretRef) -> Result<Option<Secret>, MembersError> {
        let (api, scope) = self.open()?;
        api.get(&scope, secret.name(), SecretVersion::Current)
            .map_err(secrets_error)
    }

    fn delete(&self, secret: &SecretRef, actor: u64) -> Result<bool, MembersError> {
        let (api, scope) = self.open()?;
        api.delete(&scope, secret.name(), actor)
            .map_err(secrets_error)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use speedyspec_admin_members_contracts::InstallationId;

    struct SingleSite;

    impl CurrentScope for SingleSite {
        fn current(&self) -> Result<(u64, u64), SecretsError> {
            Ok((1, 1))
        }

        fn is_multisite(&self) -> Result<bool, SecretsError> {
            Ok(false)
        }
    }

    #[test]
    fn an_unbound_secrets_api_is_the_members_area_unavailable() {
        let unbound: SecretsApiSource = Rc::new(|| {
            Err(SecretsError::Unavailable(
                "no secrets backend is bound".into(),
            ))
        });
        let secrets = SecretsConnectionSecrets::new(unbound, Rc::new(SingleSite));
        let secret = SecretRef::token(
            &InstallationId::parse("0191a2b4-7c3d-7e5f-8a90-1b2c3d4e5f60").unwrap(),
        );
        let want = MembersError::Unavailable { area: "members" };
        assert_eq!(secrets.reveal(&secret).err(), Some(want.clone()));
        assert_eq!(secrets.put(&secret, b"x", 1).err(), Some(want.clone()));
        assert_eq!(secrets.delete(&secret, 1).err(), Some(want));
    }
}

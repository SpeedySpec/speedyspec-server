//! The [`SecretsStore`] port bound in the container: the Secrets API behind the container's ports.

use std::rc::Rc;

use speedyspec_secrets_contracts::{
    Scope, Secret, SecretName, SecretsError, SecretsStore, Zeroizing,
};

use crate::natives::Natives;

/// Builds the Secrets API from the container on each call, as the PHP functions do, so a storage or keyring a PHP
/// object rebinds for the request is honoured. When no backend is bound, every call answers
/// [`SecretsError::Unavailable`].
pub struct ResolvedSecretsStore {
    natives: Rc<Natives>,
}

impl ResolvedSecretsStore {
    pub(crate) fn new(natives: Rc<Natives>) -> ResolvedSecretsStore {
        ResolvedSecretsStore { natives }
    }
}

impl SecretsStore for ResolvedSecretsStore {
    fn get(&self, scope: &Scope, name: &SecretName) -> Result<Option<Secret>, SecretsError> {
        SecretsStore::get(&self.natives.api()?, scope, name)
    }

    fn get_or_create(
        &self,
        scope: &Scope,
        name: &SecretName,
        generate: &dyn Fn() -> Result<Zeroizing<Vec<u8>>, SecretsError>,
    ) -> Result<Secret, SecretsError> {
        self.natives.api()?.get_or_create(scope, name, generate)
    }
}

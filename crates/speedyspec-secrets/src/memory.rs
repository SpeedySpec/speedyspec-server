//! The memory adapter of the [`SecretStorage`] Repository, for tests and single-process runs.

use std::cell::RefCell;
use std::collections::BTreeMap;

use speedyspec_secrets_contracts::{Scope, SealedRecord, SecretName, SecretStorage, SecretsError};

/// Sealed records in a map keyed by scope label and name. Like every adapter it holds sealed records only, and its
/// `store_if` compares the whole stored record. A SpeedySpec type: the
/// [proposal](https://make.wordpress.org/core/2026/08/25/proposal-a-secrets-api-for-wordpress-7-2/)
/// ([Trac #66187](https://core.trac.wordpress.org/ticket/66187)) stores secrets in options or a drop-in.
#[derive(Debug, Default)]
pub struct MemorySecretStorage {
    records: RefCell<BTreeMap<(String, SecretName), SealedRecord>>,
}

impl MemorySecretStorage {
    pub fn new() -> MemorySecretStorage {
        MemorySecretStorage::default()
    }
}

fn key(scope: &Scope, name: &SecretName) -> (String, SecretName) {
    (scope.aad_label(), name.clone())
}

impl SecretStorage for MemorySecretStorage {
    fn load(&self, scope: &Scope, name: &SecretName) -> Result<Option<SealedRecord>, SecretsError> {
        Ok(self.records.borrow().get(&key(scope, name)).cloned())
    }

    fn store(
        &self,
        scope: &Scope,
        name: &SecretName,
        record: &SealedRecord,
    ) -> Result<(), SecretsError> {
        self.records
            .borrow_mut()
            .insert(key(scope, name), record.clone());
        Ok(())
    }

    fn store_if(
        &self,
        scope: &Scope,
        name: &SecretName,
        expected: Option<&SealedRecord>,
        record: &SealedRecord,
    ) -> Result<(), SecretsError> {
        let mut records = self.records.borrow_mut();
        let key = key(scope, name);
        if records.get(&key) != expected {
            return Err(SecretsError::Conflict);
        }
        records.insert(key, record.clone());
        Ok(())
    }

    fn delete(&self, scope: &Scope, name: &SecretName) -> Result<bool, SecretsError> {
        Ok(self
            .records
            .borrow_mut()
            .remove(&key(scope, name))
            .is_some())
    }

    fn names(&self, scope: &Scope) -> Result<Vec<SecretName>, SecretsError> {
        let label = scope.aad_label();
        Ok(self
            .records
            .borrow()
            .keys()
            .filter(|(s, _)| *s == label)
            .map(|(_, n)| n.clone())
            .collect())
    }
}

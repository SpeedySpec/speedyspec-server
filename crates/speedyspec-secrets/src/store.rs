//! The [`SecretsStore`] Application Service over [`SecretsApi`]: read a secret, or create it once.

use speedyspec_secrets_contracts::{
    Scope, SealedRecord, Secret, SecretName, SecretVersion, SecretsError, SecretsStore, Zeroizing,
};

use crate::api::SecretsApi;
use crate::envelope;
use crate::hooks::{self, Change};

/// The actor a creation by the runtime itself records: no user.
const NO_ACTOR: i64 = 0;

impl SecretsStore for SecretsApi {
    /// The CURRENT version, as [`SecretsApi::get`] with [`SecretVersion::Current`].
    fn get(&self, scope: &Scope, name: &SecretName) -> Result<Option<Secret>, SecretsError> {
        SecretsApi::get(self, scope, name, SecretVersion::Current)
    }

    /// The stored CURRENT, or a new secret sealed from `generate` and stored through the compare-and-swap with
    /// `expected = None`. A writer that lost the race drops its value and answers the record that won. Only a
    /// creation fires `speedyspec_secret_changed` (actor 0); a stored secret that cannot be opened is an error, never
    /// regenerated over.
    ///
    /// A hook that fails after a successful create answers [`SecretsError::Hook`] while the secret stays stored, as
    /// [`SecretsApi::set`] does. If the winning record is deleted before the loser re-reads it, the answer is
    /// [`SecretsError::Conflict`].
    fn get_or_create(
        &self,
        scope: &Scope,
        name: &SecretName,
        generate: &dyn Fn() -> Result<Zeroizing<Vec<u8>>, SecretsError>,
    ) -> Result<Secret, SecretsError> {
        if let Some(stored) = SecretsStore::get(self, scope, name)? {
            return Ok(stored);
        }
        let value = generate()?;
        let fingerprint = self.keyring().fingerprint(scope, &value)?;
        let now = self.clock().now();
        let mut created = false;
        self.swap(scope, name, |existing| {
            created = false;
            if existing.is_some() {
                return Ok(None);
            }
            let current = envelope::seal(
                self.cipher(),
                self.keyring(),
                scope,
                name,
                SecretVersion::Current,
                &value,
                &fingerprint,
                now,
            )?;
            created = true;
            Ok(Some(SealedRecord::new(current, None)))
        })?;
        if !created {
            // Another writer got there first: its record is the answer.
            return SecretsStore::get(self, scope, name)?.ok_or(SecretsError::Conflict);
        }
        hooks::secret_changed(
            self.hooks(),
            &Change {
                name,
                scope,
                old_fingerprint: None,
                new_fingerprint: Some(&fingerprint),
                actor: NO_ACTOR,
                timestamp: now,
            },
        )?;
        Ok(Secret::new(value, fingerprint))
    }
}

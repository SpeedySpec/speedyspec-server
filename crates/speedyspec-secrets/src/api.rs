//! The Service Layer: the Secrets API's commands and queries over its ports.

use std::rc::Rc;
use std::time::{SystemTime, UNIX_EPOCH};

use speedyspec_secrets_contracts::{
    Cipher, Keyring, Scope, SealedRecord, SealedSecret, Secret, SecretName, SecretStorage,
    SecretVersion, SecretsError, WrappedKey,
};
use speedyspec_wp_hooks_contracts::HookApi;

use crate::envelope;
use crate::hooks::{self, Change};

/// How many times a read-modify-write tries its compare-and-swap before it gives up with
/// [`SecretsError::Conflict`].
pub const WRITE_ATTEMPTS: usize = 3;

/// The time a sealed version records as its creation and the change action carries: Unix seconds.
pub trait Clock {
    fn now(&self) -> i64;
}

/// The system clock.
#[derive(Debug, Default, Clone, Copy)]
pub struct SystemClock;

impl Clock for SystemClock {
    fn now(&self) -> i64 {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| i64::try_from(d.as_secs()).unwrap_or(i64::MAX))
    }
}

/// The Secrets API: set, get, delete and rotate named secrets in a scope.
///
/// Mirrors the [proposal](https://make.wordpress.org/core/2026/08/25/proposal-a-secrets-api-for-wordpress-7-2/)
/// ([Trac #66187](https://core.trac.wordpress.org/ticket/66187))'s functions: a set keeps the value it replaces as
/// PREVIOUS, and a change fires an action. It differs in that every value is sealed before it reaches storage, a
/// master key can be rotated in place ([`SecretsApi::rotate_master_key`]), and capabilities are checked by the
/// caller, not here.
///
/// A Service Layer over a Repository ([`SecretStorage`]), two Strategies ([`Cipher`], [`Keyring`]) and an Observer
/// hook ([`HookApi`]). Every read-modify-write uses the storage's compare-and-swap and retries up to
/// [`WRITE_ATTEMPTS`] times, so replicas never coordinate and a racing write is never lost.
pub struct SecretsApi {
    storage: Rc<dyn SecretStorage>,
    keyring: Rc<dyn Keyring>,
    cipher: Rc<dyn Cipher>,
    hooks: Rc<dyn HookApi>,
    clock: Rc<dyn Clock>,
}

impl SecretsApi {
    pub fn new(
        storage: Rc<dyn SecretStorage>,
        keyring: Rc<dyn Keyring>,
        cipher: Rc<dyn Cipher>,
        hooks: Rc<dyn HookApi>,
        clock: Rc<dyn Clock>,
    ) -> SecretsApi {
        SecretsApi {
            storage,
            keyring,
            cipher,
            hooks,
            clock,
        }
    }

    /// Sets the secret: the value becomes CURRENT, and the CURRENT it replaces becomes PREVIOUS, resealed for the
    /// PREVIOUS slot under a fresh data key. Then fires `speedyspec_secret_changed`; a hook failure is
    /// [`SecretsError::Hook`] after the write is done.
    ///
    /// Fails closed: when the CURRENT it replaces cannot be opened (a retired master key, tampering), nothing is
    /// written and the error ([`SecretsError::KeyMismatch`], [`SecretsError::Tampered`]) is returned. It never
    /// overwrites a value it cannot read, since a mistyped key would destroy values that are still recoverable. To
    /// replace such a secret on purpose, [`SecretsApi::delete`] it, then set it.
    pub fn set(
        &self,
        scope: &Scope,
        name: &SecretName,
        value: &[u8],
        actor: u64,
    ) -> Result<(), SecretsError> {
        let actor = actor_id(actor)?;
        let fingerprint = self.keyring.fingerprint(scope, value)?;
        let now = self.clock.now();
        let old = self.swap(scope, name, |existing| {
            let previous = existing
                .map(|record| self.demote(scope, name, record.current()))
                .transpose()?;
            let current = envelope::seal(
                &*self.cipher,
                &*self.keyring,
                scope,
                name,
                SecretVersion::Current,
                value,
                &fingerprint,
                now,
            )?;
            Ok(Some(SealedRecord::new(current, previous)))
        })?;
        hooks::secret_changed(
            &*self.hooks,
            &Change {
                name,
                scope,
                old_fingerprint: old.as_ref().map(|r| r.current().fingerprint()),
                new_fingerprint: Some(&fingerprint),
                actor,
                timestamp: now,
            },
        )
    }

    /// The `version` of the secret; `None` when there is no secret, or no PREVIOUS.
    pub fn get(
        &self,
        scope: &Scope,
        name: &SecretName,
        version: SecretVersion,
    ) -> Result<Option<Secret>, SecretsError> {
        let Some(record) = self.storage.load(scope, name)? else {
            return Ok(None);
        };
        let sealed = match version {
            SecretVersion::Current => record.current(),
            SecretVersion::Previous => match record.previous() {
                Some(previous) => previous,
                None => return Ok(None),
            },
        };
        envelope::open(&*self.cipher, &*self.keyring, scope, name, version, sealed).map(Some)
    }

    /// Deletes the secret, both versions; `false` when there was none. A delete that removed a secret fires
    /// `speedyspec_secret_changed` with an empty new fingerprint; a hook failure is [`SecretsError::Hook`] after
    /// the delete is done.
    ///
    /// It never opens the record, so it removes one sealed under a retired master key too: delete, then set, is how
    /// a secret [`SecretsApi::set`] refuses to overwrite is replaced. It is not compare-and-swap: under a racing
    /// set, the old fingerprint the hook carries may be the one that set replaced.
    pub fn delete(
        &self,
        scope: &Scope,
        name: &SecretName,
        actor: u64,
    ) -> Result<bool, SecretsError> {
        let actor = actor_id(actor)?;
        let old = self.storage.load(scope, name)?;
        if !self.storage.delete(scope, name)? {
            return Ok(false);
        }
        hooks::secret_changed(
            &*self.hooks,
            &Change {
                name,
                scope,
                old_fingerprint: old.as_ref().map(|r| r.current().fingerprint()),
                new_fingerprint: None,
                actor,
                timestamp: self.clock.now(),
            },
        )?;
        Ok(true)
    }

    /// Drops PREVIOUS, once a rotation is complete; `false` when there was no secret or no PREVIOUS.
    pub fn retire_previous(&self, scope: &Scope, name: &SecretName) -> Result<bool, SecretsError> {
        let mut retired = false;
        self.swap(scope, name, |existing| {
            retired = false;
            Ok(match existing {
                Some(record) if record.previous().is_some() => {
                    retired = true;
                    Some(SealedRecord::new(record.current().clone(), None))
                }
                _ => None,
            })
        })?;
        Ok(retired)
    }

    /// Re-wraps every data key in `scope` that is not under the keyring's current master key; the ciphertexts,
    /// times and fingerprints stay. Returns how many records were rewritten. A record sealed under a master key the
    /// keyring no longer holds fails the rotation with [`SecretsError::KeyMismatch`]: the scope's remaining records
    /// stay as they were, the ones already rewritten stay rewritten, and a rerun (once the key is back) is safe,
    /// since it skips records already under the current master key.
    pub fn rotate_master_key(&self, scope: &Scope) -> Result<u64, SecretsError> {
        let mut count = 0u64;
        for name in self.storage.names(scope)? {
            if self.rotate_secret(scope, &name)? {
                count += 1;
            }
        }
        Ok(count)
    }

    /// [`SecretsApi::rotate_master_key`] for one secret: re-wraps its data keys that are not under the keyring's
    /// current master key. `true` when the record was rewritten; `false` when it was already current, or is gone.
    /// A caller walking many secrets uses this to go on past one that fails ([`SecretsError::KeyMismatch`]).
    pub fn rotate_secret(&self, scope: &Scope, name: &SecretName) -> Result<bool, SecretsError> {
        // The keyring and key id a fresh wrap names: what a rotated record carries.
        let probe = self.keyring.wrap(scope, &self.cipher.random_key())?;
        let rotated =
            |w: &WrappedKey| w.keyring() == probe.keyring() && w.key_id() == probe.key_id();
        let rewrap = |s: &SealedSecret| -> Result<SealedSecret, SecretsError> {
            if rotated(s.wrapped()) {
                return Ok(s.clone());
            }
            Ok(s.clone()
                .with_wrapped(self.keyring.rewrap(scope, s.wrapped())?))
        };
        let mut rewrote = false;
        self.swap(scope, name, |existing| {
            rewrote = false;
            let Some(record) = existing else {
                return Ok(None);
            };
            if rotated(record.current().wrapped())
                && record.previous().is_none_or(|p| rotated(p.wrapped()))
            {
                return Ok(None);
            }
            rewrote = true;
            Ok(Some(SealedRecord::new(
                rewrap(record.current())?,
                record.previous().map(rewrap).transpose()?,
            )))
        })?;
        Ok(rewrote)
    }

    /// Every secret's name in `scope`.
    pub fn names(&self, scope: &Scope) -> Result<Vec<SecretName>, SecretsError> {
        self.storage.names(scope)
    }

    /// One read-modify-write: loads the record, asks `change` for its replacement (`None` writes nothing), and
    /// stores it with compare-and-swap. On [`SecretsError::Conflict`] it reloads and asks again, up to
    /// [`WRITE_ATTEMPTS`] times. Returns the record it replaced.
    pub(crate) fn swap(
        &self,
        scope: &Scope,
        name: &SecretName,
        mut change: impl FnMut(Option<&SealedRecord>) -> Result<Option<SealedRecord>, SecretsError>,
    ) -> Result<Option<SealedRecord>, SecretsError> {
        for _ in 0..WRITE_ATTEMPTS {
            let existing = self.storage.load(scope, name)?;
            let Some(record) = change(existing.as_ref())? else {
                return Ok(existing);
            };
            match self
                .storage
                .store_if(scope, name, existing.as_ref(), &record)
            {
                Ok(()) => return Ok(existing),
                Err(SecretsError::Conflict) => continue,
                Err(e) => return Err(e),
            }
        }
        Err(SecretsError::Conflict)
    }

    pub(crate) fn keyring(&self) -> &dyn Keyring {
        &*self.keyring
    }

    pub(crate) fn cipher(&self) -> &dyn Cipher {
        &*self.cipher
    }

    pub(crate) fn hooks(&self) -> &dyn HookApi {
        &*self.hooks
    }

    pub(crate) fn clock(&self) -> &dyn Clock {
        &*self.clock
    }

    /// CURRENT, opened and resealed for the PREVIOUS slot under a fresh data key; its time and fingerprint stay.
    fn demote(
        &self,
        scope: &Scope,
        name: &SecretName,
        current: &SealedSecret,
    ) -> Result<SealedSecret, SecretsError> {
        let secret = envelope::open(
            &*self.cipher,
            &*self.keyring,
            scope,
            name,
            SecretVersion::Current,
            current,
        )?;
        envelope::seal(
            &*self.cipher,
            &*self.keyring,
            scope,
            name,
            SecretVersion::Previous,
            secret.reveal(),
            current.fingerprint(),
            current.created_at(),
        )
    }
}

fn actor_id(actor: u64) -> Result<i64, SecretsError> {
    i64::try_from(actor)
        .map_err(|_| SecretsError::Invalid("an actor id is at most i64::MAX".to_owned()))
}

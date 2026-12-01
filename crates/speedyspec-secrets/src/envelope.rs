//! Envelope encryption of one version of a secret: a fresh data key seals the value, and the keyring wraps the
//! data key.
//!
//! The associated data binds the format, scope, name, version slot, creation time and fingerprint, so a sealed
//! version copied to another name, scope or slot, or with any stored field changed, fails to open
//! ([`SecretsError::Tampered`]). The
//! [proposal](https://make.wordpress.org/core/2026/08/25/proposal-a-secrets-api-for-wordpress-7-2/)
//! ([Trac #66187](https://core.trac.wordpress.org/ticket/66187)) leaves the at-rest form to its storage; SpeedySpec
//! fixes it here.

use speedyspec_secrets_contracts::{
    Cipher, Keyring, Scope, SealedSecret, Secret, SecretName, SecretVersion, SecretsError,
};

/// The sealing format this module writes and opens: XChaCha20-Poly1305 IETF, with the associated data below.
pub(crate) const SEAL_FORMAT: u8 = 1;

/// The associated data for one version:
/// `speedyspec-secret:{format}:{scope}:{name}:{current|previous}:{created_at}:{fingerprint}`. The scope label has
/// `:`s of its own (`site:{network}:{blog}`, `network:{network}`), but its tag (`site` or `network`) fixes how many
/// fields it spans, and names, slots, times and fingerprints hold no `:`, so the layout is still unambiguous.
pub(crate) fn associated_data(
    format: u8,
    scope: &Scope,
    name: &SecretName,
    slot: SecretVersion,
    created_at: i64,
    fingerprint: &str,
) -> Vec<u8> {
    let slot = match slot {
        SecretVersion::Current => "current",
        SecretVersion::Previous => "previous",
    };
    format!(
        "speedyspec-secret:{format}:{}:{}:{slot}:{created_at}:{fingerprint}",
        scope.aad_label(),
        name.as_str()
    )
    .into_bytes()
}

/// Seals `value` for `slot` under a fresh data key, which `keyring` wraps for `scope`. `fingerprint` and
/// `created_at` are stored as given.
#[allow(clippy::too_many_arguments)]
pub(crate) fn seal(
    cipher: &dyn Cipher,
    keyring: &dyn Keyring,
    scope: &Scope,
    name: &SecretName,
    slot: SecretVersion,
    value: &[u8],
    fingerprint: &str,
    created_at: i64,
) -> Result<SealedSecret, SecretsError> {
    let key = cipher.random_key();
    let wrapped = keyring.wrap(scope, &key)?;
    let aad = associated_data(SEAL_FORMAT, scope, name, slot, created_at, fingerprint);
    let (nonce, ciphertext) = cipher.seal(&key, &aad, value);
    Ok(SealedSecret::new(
        SEAL_FORMAT,
        wrapped,
        nonce,
        ciphertext,
        created_at,
        fingerprint,
    ))
}

/// Opens `sealed` as the `slot` version of `name` in `scope`. The fingerprint comes from the record, never
/// recomputed. An unknown format, a moved record or any changed field is [`SecretsError::Tampered`]; a data key wrapped under a master key the keyring does not hold is
/// [`SecretsError::KeyMismatch`].
pub(crate) fn open(
    cipher: &dyn Cipher,
    keyring: &dyn Keyring,
    scope: &Scope,
    name: &SecretName,
    slot: SecretVersion,
    sealed: &SealedSecret,
) -> Result<Secret, SecretsError> {
    if sealed.format() != SEAL_FORMAT {
        return Err(SecretsError::Tampered);
    }
    let key = keyring.unwrap(scope, sealed.wrapped())?;
    let aad = associated_data(
        sealed.format(),
        scope,
        name,
        slot,
        sealed.created_at(),
        sealed.fingerprint(),
    );
    let value = cipher.open(&key, &aad, sealed.nonce(), sealed.ciphertext())?;
    Ok(Secret::new(value, sealed.fingerprint().to_owned()))
}

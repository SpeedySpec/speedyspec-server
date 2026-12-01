//! The Secrets API's cipher over libsodium.
//!
//! [`SodiumCipher`] implements the contracts' [`Cipher`] and [`KeyDerivation`] ports by calling libsodium directly,
//! linked to the static PHP's own `libsodium.a` (`SODIUM_LIB_DIR`) like `speedyspec-wp-crypto-sodium`.
//!
//! It follows the
//! [Secrets API proposal](https://make.wordpress.org/core/2026/08/25/proposal-a-secrets-api-for-wordpress-7-2/)
//! ([Trac #66187](https://core.trac.wordpress.org/ticket/66187)) in sealing values with an authenticated cipher
//! under a fresh data key; it differs in fixing the cipher to XChaCha20-Poly1305 IETF and exposing no choice.

use std::sync::Once;

use libsodium_sys as ffi;
use speedyspec_secrets_contracts::{
    Cipher, DATA_KEY_LEN, DataKey, KeyDerivation, SecretsError, Zeroizing,
};

const NONCE_LEN: usize = ffi::crypto_aead_xchacha20poly1305_ietf_NPUBBYTES as usize;
const TAG_LEN: usize = ffi::crypto_aead_xchacha20poly1305_ietf_ABYTES as usize;

fn init() {
    static INIT: Once = Once::new();
    INIT.call_once(|| {
        // SAFETY: sodium_init() takes no arguments and may be called from any thread.
        let code = unsafe { ffi::sodium_init() };
        assert!(code == 0 || code == 1, "libsodium failed to initialize");
    });
}

/// The libsodium cipher. Constructing it initializes libsodium, once per process.
#[derive(Clone, Copy, Debug)]
pub struct SodiumCipher(());

impl SodiumCipher {
    /// Initializes libsodium (`sodium_init()`, once) and returns the cipher.
    ///
    /// # Panics
    ///
    /// When libsodium can't initialize, which leaves its functions unsafe to use.
    pub fn new() -> SodiumCipher {
        init();
        SodiumCipher(())
    }
}

impl Default for SodiumCipher {
    fn default() -> Self {
        SodiumCipher::new()
    }
}

impl Cipher for SodiumCipher {
    fn random_key(&self) -> DataKey {
        let mut bytes = Zeroizing::new([0u8; DATA_KEY_LEN]);
        // SAFETY: the buffer is DATA_KEY_LEN writable bytes.
        unsafe { ffi::randombytes_buf(bytes.as_mut_ptr().cast(), DATA_KEY_LEN) };
        DataKey::from_bytes(bytes)
    }

    fn seal(&self, key: &DataKey, aad: &[u8], plaintext: &[u8]) -> (Vec<u8>, Vec<u8>) {
        let mut nonce = vec![0u8; NONCE_LEN];
        // SAFETY: the nonce buffer is NONCE_LEN writable bytes.
        unsafe { ffi::randombytes_buf(nonce.as_mut_ptr().cast(), NONCE_LEN) };
        let mut ciphertext = vec![0u8; plaintext.len() + TAG_LEN];
        let mut written: u64 = 0;
        // SAFETY: the ciphertext buffer holds plaintext.len() + TAG_LEN bytes as libsodium requires; the nonce is
        // NPUBBYTES and the key KEYBYTES (32) long; the null secret nonce is what the IETF construction expects.
        let code = unsafe {
            ffi::crypto_aead_xchacha20poly1305_ietf_encrypt(
                ciphertext.as_mut_ptr(),
                &mut written,
                plaintext.as_ptr(),
                plaintext.len() as u64,
                aad.as_ptr(),
                aad.len() as u64,
                std::ptr::null(),
                nonce.as_ptr(),
                key.as_bytes().as_ptr(),
            )
        };
        assert_eq!(code, 0, "libsodium refused to seal");
        ciphertext.truncate(written as usize);
        (nonce, ciphertext)
    }

    fn open(
        &self,
        key: &DataKey,
        aad: &[u8],
        nonce: &[u8],
        ciphertext: &[u8],
    ) -> Result<Zeroizing<Vec<u8>>, SecretsError> {
        if nonce.len() != NONCE_LEN || ciphertext.len() < TAG_LEN {
            return Err(SecretsError::Tampered);
        }
        let mut plaintext = Zeroizing::new(vec![0u8; ciphertext.len() - TAG_LEN]);
        let mut written: u64 = 0;
        // SAFETY: the plaintext buffer holds ciphertext.len() - TAG_LEN bytes as libsodium requires; the nonce is
        // NPUBBYTES and the key KEYBYTES long, both checked above or by the type.
        let code = unsafe {
            ffi::crypto_aead_xchacha20poly1305_ietf_decrypt(
                plaintext.as_mut_ptr(),
                &mut written,
                std::ptr::null_mut(),
                ciphertext.as_ptr(),
                ciphertext.len() as u64,
                aad.as_ptr(),
                aad.len() as u64,
                nonce.as_ptr(),
                key.as_bytes().as_ptr(),
            )
        };
        if code != 0 {
            return Err(SecretsError::Tampered);
        }
        plaintext.truncate(written as usize);
        Ok(plaintext)
    }
}

impl KeyDerivation for SodiumCipher {
    fn derive(&self, master: &DataKey, subkey_id: u64, context: [u8; 8]) -> DataKey {
        let mut subkey = Zeroizing::new([0u8; DATA_KEY_LEN]);
        // SAFETY: the subkey buffer is 32 bytes (within libsodium's 16..=64), the context is the 8 bytes
        // libsodium reads, and the master key is KDF_KEYBYTES (32) long.
        let code = unsafe {
            ffi::crypto_kdf_derive_from_key(
                subkey.as_mut_ptr(),
                DATA_KEY_LEN,
                subkey_id,
                context.as_ptr().cast(),
                master.as_bytes().as_ptr(),
            )
        };
        assert_eq!(code, 0, "libsodium refused to derive a subkey");
        DataKey::from_bytes(subkey)
    }

    fn keyed_hash(&self, key: &DataKey, value: &[u8]) -> [u8; 32] {
        let mut out = [0u8; 32];
        // SAFETY: the output buffer is 32 bytes (within BYTES_MIN..=BYTES_MAX) and the key 32 bytes (within
        // KEYBYTES_MIN..=KEYBYTES_MAX).
        let code = unsafe {
            ffi::crypto_generichash(
                out.as_mut_ptr(),
                out.len(),
                value.as_ptr(),
                value.len() as u64,
                key.as_bytes().as_ptr(),
                DATA_KEY_LEN,
            )
        };
        assert_eq!(code, 0, "libsodium refused to hash");
        out
    }
}

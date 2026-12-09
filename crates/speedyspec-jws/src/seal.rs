//! The sealed box: ChaCha20-Poly1305 (RFC 8439) under a key derived for one purpose, with associated data the
//! sealer and the opener both know.
//!
//! A box is `nonce.ciphertext`, both unpadded base64url; the ciphertext ends with the 16-byte tag. The nonce is 12
//! random bytes per box. A box is opened only with the same key, the same associated data and an intact ciphertext.

use std::fmt;

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use ring::aead::{Aad, CHACHA20_POLY1305, LessSafeKey, NONCE_LEN, Nonce, UnboundKey};
use ring::rand::{SecureRandom, SystemRandom};
use zeroize::Zeroizing;

use crate::{encode, mac};

/// Why a box was not sealed or opened.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SealRejected {
    /// No random nonce could be had.
    Random,
    /// Not `nonce.ciphertext` in base64url, or a nonce of the wrong length.
    Malformed,
    /// Another key, other associated data, or a changed ciphertext.
    Forged,
}

/// A sealing key derived for one purpose: zeroized on drop (its source bytes), never shown by `Debug`.
pub struct Sealer {
    key: LessSafeKey,
}

impl fmt::Debug for Sealer {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Sealer(***)")
    }
}

impl Sealer {
    /// The key for `context`: HMAC-SHA256 with key `secret` over `context`, as [`crate::Hs256::derive`] derives.
    pub fn derive(secret: &[u8], context: &str) -> Sealer {
        let bytes = mac(secret, context.as_bytes());
        let key = UnboundKey::new(&CHACHA20_POLY1305, bytes.as_slice())
            .expect("a ChaCha20-Poly1305 key is 32 bytes");
        Sealer {
            key: LessSafeKey::new(key),
        }
    }

    /// `plaintext` sealed with `associated` bound to it.
    pub fn seal(&self, plaintext: &[u8], associated: &[u8]) -> Result<String, SealRejected> {
        let mut nonce = [0u8; NONCE_LEN];
        SystemRandom::new()
            .fill(&mut nonce)
            .map_err(|_| SealRejected::Random)?;
        let mut sealed = plaintext.to_vec();
        self.key
            .seal_in_place_append_tag(
                Nonce::assume_unique_for_key(nonce),
                Aad::from(associated),
                &mut sealed,
            )
            .map_err(|_| SealRejected::Random)?;
        Ok(format!("{}.{}", encode(&nonce), encode(&sealed)))
    }

    /// The plaintext of `sealed`, when it was sealed under this key with `associated`.
    pub fn open(
        &self,
        sealed: &str,
        associated: &[u8],
    ) -> Result<Zeroizing<Vec<u8>>, SealRejected> {
        let (nonce, ciphertext) = sealed.split_once('.').ok_or(SealRejected::Malformed)?;
        let nonce: [u8; NONCE_LEN] = URL_SAFE_NO_PAD
            .decode(nonce)
            .ok()
            .and_then(|n| n.try_into().ok())
            .ok_or(SealRejected::Malformed)?;
        let mut buffer = Zeroizing::new(
            URL_SAFE_NO_PAD
                .decode(ciphertext)
                .map_err(|_| SealRejected::Malformed)?,
        );
        let len = self
            .key
            .open_in_place(
                Nonce::assume_unique_for_key(nonce),
                Aad::from(associated),
                &mut buffer,
            )
            .map_err(|_| SealRejected::Forged)?
            .len();
        buffer.truncate(len);
        Ok(buffer)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_box_opens_with_its_key_and_associated_data_only() {
        let sealer = Sealer::derive(&[7; 32], "ctx");
        let sealed = sealer.seal(b"secret", b"ad").unwrap();
        assert_eq!(sealer.open(&sealed, b"ad").unwrap().as_slice(), b"secret");
        assert!(!sealed.contains("secret"));
        assert_eq!(sealer.open(&sealed, b"other"), Err(SealRejected::Forged));
        let other_context = Sealer::derive(&[7; 32], "ctx2");
        assert_eq!(
            other_context.open(&sealed, b"ad"),
            Err(SealRejected::Forged)
        );
        let other_key = Sealer::derive(&[8; 32], "ctx");
        assert_eq!(other_key.open(&sealed, b"ad"), Err(SealRejected::Forged));
        let (nonce, body) = sealed.split_once('.').unwrap();
        let flipped = format!(
            "{nonce}.{}{}",
            if body.starts_with('A') { 'B' } else { 'A' },
            &body[1..]
        );
        assert_eq!(sealer.open(&flipped, b"ad"), Err(SealRejected::Forged));
        assert_eq!(sealer.open("nodot", b"ad"), Err(SealRejected::Malformed));
        assert_eq!(
            sealer.open("AAAA.AAAA", b"ad"),
            Err(SealRejected::Malformed)
        );
        assert_ne!(
            sealer.seal(b"secret", b"ad").unwrap(),
            sealed,
            "each box has its own nonce"
        );
        assert_eq!(format!("{sealer:?}"), "Sealer(***)");
    }
}

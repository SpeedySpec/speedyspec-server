//! The front's per-request MACs: how a hub worker knows a request on its socket came from the front that started it
//! ([`HopKey::derive`]), and how the front knows a request on its internal socket came from the speedyspec-server
//! that started it ([`HopKey::derive_internal`]), and from nothing else running as the same OS user.

use std::fmt;

use subtle::ConstantTimeEq;
use zeroize::Zeroizing;

use crate::{encode, mac};

/// The context of the hop key.
pub const FRONT_HOP_CONTEXT: &str = "ss-front hop v1";
/// The context of the internal-door key.
pub const FRONT_INTERNAL_CONTEXT: &str = "ss-front internal v1";

/// The longest tag [`HopKey::verify`] reads: a 32-byte MAC as unpadded base64url is 43 characters.
const TAG_LEN: usize = 43;

/// The key a front tags each request to its hub workers with: HMAC-SHA256 with key `front_key` over the bytes of
/// [`FRONT_HOP_CONTEXT`], so it opens nothing else the front key does (a proof, an assertion, a sealed launch).
///
/// Zeroized on drop and never shown by `Debug`.
pub struct HopKey {
    key: Zeroizing<[u8; 32]>,
}

impl fmt::Debug for HopKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("HopKey(***)")
    }
}

impl HopKey {
    /// The hop key of `front_key`. The caller must not pass an empty key.
    pub fn derive(front_key: &[u8]) -> HopKey {
        HopKey {
            key: mac(front_key, FRONT_HOP_CONTEXT.as_bytes()),
        }
    }

    /// The key speedyspec-server tags its calls on a front's internal socket with: HMAC-SHA256 with key
    /// `internal_key` (the per-front key the server gave that front alone) over the bytes of
    /// [`FRONT_INTERNAL_CONTEXT`]. The caller must not pass an empty key.
    pub fn derive_internal(internal_key: &[u8]) -> HopKey {
        HopKey {
            key: mac(internal_key, FRONT_INTERNAL_CONTEXT.as_bytes()),
        }
    }

    /// The tag of `message`: its HMAC-SHA256 under this key, as unpadded base64url.
    pub fn tag(&self, message: &[u8]) -> String {
        encode(mac(self.key.as_slice(), message).as_ref())
    }

    /// Whether `tag` is the tag of `message`, compared in constant time. A tag of any other length or alphabet is
    /// refused before any MAC is computed.
    pub fn verify(&self, message: &[u8], tag: &str) -> bool {
        if tag.len() != TAG_LEN
            || !tag
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
        {
            return false;
        }
        let expected = self.tag(message);
        bool::from(expected.as_bytes().ct_eq(tag.as_bytes()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_tag_verifies_for_its_message_and_key_only() {
        let key = HopKey::derive(&[7u8; 32]);
        let tag = key.tag(b"one request");
        assert_eq!(tag.len(), TAG_LEN);
        assert!(key.verify(b"one request", &tag));
        assert!(!key.verify(b"another request", &tag));
        assert!(!HopKey::derive(&[8u8; 32]).verify(b"one request", &tag));
        assert!(!key.verify(b"one request", ""));
        assert!(!key.verify(b"one request", &tag[..42]));
        assert!(!key.verify(b"one request", &format!("{tag}=")));
    }

    #[test]
    fn the_hop_key_is_its_own_context() {
        // A proof's key (same front key, its own context) never tags a hop.
        let front = [9u8; 32];
        let hop = HopKey::derive(&front);
        let proof_key = mac(&front, crate::FRONT_PROOF_CONTEXT.as_bytes());
        let other = encode(mac(proof_key.as_slice(), b"m").as_ref());
        assert!(!hop.verify(b"m", &other));
    }

    #[test]
    fn the_internal_key_is_neither_the_hop_key_nor_another_fronts() {
        let key = [9u8; 32];
        let internal = HopKey::derive_internal(&key);
        let tag = internal.tag(b"m");
        assert!(internal.verify(b"m", &tag));
        assert!(!HopKey::derive(&key).verify(b"m", &tag));
        assert!(!HopKey::derive_internal(&[8u8; 32]).verify(b"m", &tag));
    }

    #[test]
    fn the_key_never_shows_in_debug() {
        assert_eq!(format!("{:?}", HopKey::derive(&[1u8; 32])), "HopKey(***)");
    }
}

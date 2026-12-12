//! speedyspec-server's side of the front's internal door: the tag each of its calls on a front's internal socket
//! carries ([`crate::hop::INTERNAL_TAG_PARAM`]), under the per-front key it gave that front alone
//! ([`crate::server::INTERNAL_KEY_ENV`], on the spec's standard input). The front's check is its own
//! (`speedyspec_php_front`); both sides build the same [`crate::hop::internal_message`].

use std::sync::atomic::{AtomicU64, Ordering};

use speedyspec_jws::HopKey;
use zeroize::Zeroizing;

use crate::hop::{Hop, INTERNAL_TAG_PARAM, internal_message};
use crate::server::LANE_PARAM;

/// The lane an internal call's tag covers: the last [`LANE_PARAM`] value, as the front reads it; empty when none.
pub fn tagged_lane(params: &[(String, String)]) -> &str {
    params
        .iter()
        .rev()
        .find(|(name, _)| name == LANE_PARAM)
        .map_or("", |(_, value)| value.as_str())
}

/// The OS random number generator failed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RandomUnavailable;

impl std::fmt::Display for RandomUnavailable {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("the OS random number generator failed")
    }
}

impl std::error::Error for RandomUnavailable {}

/// `bytes` as lowercase hex, zeroized when dropped.
fn hex(bytes: &[u8]) -> Zeroizing<String> {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    let mut hex = Zeroizing::new(String::with_capacity(bytes.len() * 2));
    for byte in bytes {
        hex.push(char::from(DIGITS[usize::from(byte >> 4)]));
        hex.push(char::from(DIGITS[usize::from(byte & 0x0f)]));
    }
    hex
}

/// Tags speedyspec-server's calls on one front's internal socket: the per-front key's internal-door key and a counter
/// of the server's own for that front. Never shown by `Debug`.
pub struct InternalSigner {
    key: HopKey,
    counter: AtomicU64,
}

impl std::fmt::Debug for InternalSigner {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("InternalSigner(<redacted>)")
    }
}

impl InternalSigner {
    /// A fresh per-front key: its signer, and the key as the 64 hex characters the front's spec carries in
    /// [`INTERNAL_KEY_ENV`] (on standard input only), zeroized on drop.
    ///
    /// # Errors
    ///
    /// [`RandomUnavailable`] when the OS random number generator fails.
    pub fn generate() -> Result<(InternalSigner, Zeroizing<String>), RandomUnavailable> {
        let mut key = Zeroizing::new([0u8; 32]);
        getrandom::fill(key.as_mut_slice()).map_err(|_| RandomUnavailable)?;
        Ok((Self::new(key.as_slice()), hex(key.as_slice())))
    }

    fn new(key: &[u8]) -> InternalSigner {
        InternalSigner {
            key: HopKey::derive_internal(key),
            counter: AtomicU64::new(0),
        }
    }

    /// Tags one call's `params` (its lane among them): any tag already there goes, then the next counter and its tag
    /// are added last.
    pub fn tag(&self, params: &mut Vec<(String, String)>) {
        params.retain(|(name, _)| name != INTERNAL_TAG_PARAM);
        let counter = self.counter.fetch_add(1, Ordering::SeqCst) + 1;
        let tag = self
            .key
            .tag(&internal_message(tagged_lane(params), counter, params));
        params.push((INTERNAL_TAG_PARAM.to_owned(), Hop { counter, tag }.value()));
    }

    /// [`InternalSigner::tag`] for params as bytes, as the front reads them (each name and value decoded as UTF-8,
    /// invalid sequences replaced).
    pub fn tag_bytes(&self, params: &mut Vec<(Vec<u8>, Vec<u8>)>) {
        params.retain(|(name, _)| name.as_slice() != INTERNAL_TAG_PARAM.as_bytes());
        let mut text: Vec<(String, String)> = params
            .iter()
            .map(|(name, value)| {
                (
                    String::from_utf8_lossy(name).into_owned(),
                    String::from_utf8_lossy(value).into_owned(),
                )
            })
            .collect();
        self.tag(&mut text);
        if let Some((name, value)) = text.pop() {
            params.push((name.into_bytes(), value.into_bytes()));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_call_gets_the_next_counter_and_the_tag_goes_last() {
        let (signer, key) = InternalSigner::generate().unwrap();
        assert_eq!(key.len(), 64);
        let mut params = vec![
            ("A".to_owned(), "1".to_owned()),
            (INTERNAL_TAG_PARAM.to_owned(), "old".to_owned()),
            (LANE_PARAM.to_owned(), "cron".to_owned()),
        ];
        signer.tag(&mut params);
        let (name, value) = params.last().unwrap();
        assert_eq!(name, INTERNAL_TAG_PARAM);
        assert_eq!(
            params
                .iter()
                .filter(|(n, _)| n == INTERNAL_TAG_PARAM)
                .count(),
            1
        );
        let hop = Hop::parse(value).unwrap();
        assert_eq!(hop.counter, 1);
        let key = HopKey::derive_internal(&decode(&key));
        assert!(key.verify(&internal_message("cron", 1, &params), &hop.tag));
        let mut bytes = vec![(b"A".to_vec(), b"1".to_vec())];
        signer.tag_bytes(&mut bytes);
        assert!(bytes[1].1.starts_with(b"2."));
    }

    #[test]
    fn the_signer_never_shows_its_key() {
        let (signer, _) = InternalSigner::generate().unwrap();
        assert_eq!(format!("{signer:?}"), "InternalSigner(<redacted>)");
    }

    fn decode(hex: &str) -> Vec<u8> {
        (0..hex.len())
            .step_by(2)
            .map(|i| u8::from_str_radix(&hex[i..i + 2], 16).unwrap())
            .collect()
    }
}

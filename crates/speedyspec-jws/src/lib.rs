//! Compact JWS with HS256 only (RFC 7515, RFC 7518 §3.2), shared by the admin session tokens and the identity
//! assertion.
//!
//! The header is fixed. A token whose header is anything but exactly [`HEADER`], byte for byte, is refused before
//! the signature is looked at, so neither `alg` nor any other header field is ever chosen by the token.
//!
//! It also holds the three other primitives the runtime front shares with its hub: per-installation key derivation
//! ([`member_assertion_secret`]), the sealed box ([`Sealer`], ChaCha20-Poly1305) the launch secret travels in, and the
//! per-request hop MAC ([`HopKey`]) every request to a hub worker carries.
//!
//! Patterns: Value Object ([`Hs256`] and [`Sealer`] are immutable derived keys), Strategy by context (each purpose
//! derives its own key from the same secret, so a token or box for one purpose never opens for another).

mod hop;
mod seal;

pub use hop::{FRONT_HOP_CONTEXT, FRONT_INTERNAL_CONTEXT, HopKey};
pub use seal::{SealRejected, Sealer};

use std::fmt;

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use hmac::{Hmac, KeyInit, Mac};
use serde::Serialize;
use serde::de::DeserializeOwned;
use sha2::Sha256;
use subtle::ConstantTimeEq;
use zeroize::Zeroizing;

/// The only header issued or accepted.
pub const HEADER: &str = r#"{"alg":"HS256","typ":"JWT"}"#;

/// The context of the admin session tokens.
pub const SESSION_CONTEXT: &str = "ss-admin-api session v1";
/// The context of the identity assertion.
pub const ASSERTION_CONTEXT: &str = "ss-admin-api assertion v1";
/// The context of the front proof.
pub const FRONT_PROOF_CONTEXT: &str = "ss-front proof v1";
/// The context of the key the hub's launch answer seals its secret under.
pub const LAUNCH_SEAL_CONTEXT: &str = "ss-front launch v1";
/// The context of a member installation's own assertion secret ([`member_assertion_secret`]).
pub const MEMBER_ASSERTION_CONTEXT: &str = "ss-member assertion v1";

/// The assertion secret of one member installation: HMAC-SHA256 with key `front_key` over the bytes of
/// [`MEMBER_ASSERTION_CONTEXT`], one `0x00` byte, then the bytes of `installation` (its id as text). Neither the
/// context nor an installation id holds a `0x00`, so no two installations share a message.
///
/// A member's worker gets this secret, never the front key: assertions for it are signed with
/// `Hs256::derive(secret, ASSERTION_CONTEXT)`, so it can verify (or forge) assertions for itself alone.
pub fn member_assertion_secret(front_key: &[u8], installation: &str) -> Zeroizing<[u8; 32]> {
    let mut message = Zeroizing::new(Vec::with_capacity(
        MEMBER_ASSERTION_CONTEXT.len() + 1 + installation.len(),
    ));
    message.extend_from_slice(MEMBER_ASSERTION_CONTEXT.as_bytes());
    message.push(0);
    message.extend_from_slice(installation.as_bytes());
    mac(front_key, &message)
}

type HmacSha256 = Hmac<Sha256>;

/// Why a token was refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum JwsRejected {
    /// Not three base64url parts, longer than the cap, or a payload that is not the expected JSON.
    Malformed,
    /// A header other than exactly [`HEADER`].
    Algorithm,
    /// The signature does not match.
    Signature,
}

/// An HS256 signing key derived for one purpose.
///
/// The key is zeroized on drop and never shown by `Debug`.
pub struct Hs256 {
    key: Zeroizing<[u8; 32]>,
}

impl fmt::Debug for Hs256 {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Hs256(***)")
    }
}

impl Hs256 {
    /// The key for `context`: HMAC-SHA256 with key `secret` over the message `context`, so the secret itself never
    /// signs anything. The caller must not pass an empty secret.
    pub fn derive(secret: &[u8], context: &str) -> Self {
        Hs256 {
            key: mac(secret, context.as_bytes()),
        }
    }

    /// `claims` as a compact JWS signed with this key.
    ///
    /// # Panics
    /// Never for a map or struct of plain values; a `Serialize` that fails (a map with non-string keys) panics.
    pub fn sign<T: Serialize>(&self, claims: &T) -> String {
        let payload = serde_json::to_vec(claims).expect("claims serialize to JSON");
        let signing_input = format!("{}.{}", encode(HEADER.as_bytes()), encode(&payload));
        let signature = mac(self.key.as_slice(), signing_input.as_bytes());
        format!("{signing_input}.{}", encode(signature.as_ref()))
    }

    /// The claims of `token` once its length, form, header and signature are checked, in that order: at most
    /// `max_len` bytes and three base64url parts ([`JwsRejected::Malformed`]), exactly [`HEADER`]
    /// ([`JwsRejected::Algorithm`]), then the signature in constant time ([`JwsRejected::Signature`]). The payload
    /// is not read before its signature is verified; one that is not valid JSON for `T` is
    /// [`JwsRejected::Malformed`].
    pub fn verify<T: DeserializeOwned>(
        &self,
        token: &str,
        max_len: usize,
    ) -> Result<T, JwsRejected> {
        if token.len() > max_len {
            return Err(JwsRejected::Malformed);
        }
        let mut parts = token.split('.');
        let (Some(header), Some(payload), Some(signature), None) =
            (parts.next(), parts.next(), parts.next(), parts.next())
        else {
            return Err(JwsRejected::Malformed);
        };
        if decode(header)? != HEADER.as_bytes() {
            return Err(JwsRejected::Algorithm);
        }
        let payload_bytes = decode(payload)?;
        // An empty signature (`alg: none` style) decodes to nothing and so never matches.
        let signature = if signature.is_empty() {
            Vec::new()
        } else {
            decode(signature)?
        };
        let signing_input = &token[..header.len() + 1 + payload.len()];
        let expected = mac(self.key.as_slice(), signing_input.as_bytes());
        // `ct_eq` on slices of different lengths is false without comparing contents.
        if !bool::from(expected.as_slice().ct_eq(&signature)) {
            return Err(JwsRejected::Signature);
        }
        serde_json::from_slice(&payload_bytes).map_err(|_| JwsRejected::Malformed)
    }
}

/// HMAC-SHA256 of `message` under `key`.
pub(crate) fn mac(key: &[u8], message: &[u8]) -> Zeroizing<[u8; 32]> {
    // HMAC takes a key of any length.
    let mut mac =
        <HmacSha256 as KeyInit>::new_from_slice(key).expect("HMAC accepts any key length");
    mac.update(message);
    let mut out = Zeroizing::new([0u8; 32]);
    out.copy_from_slice(&mac.finalize().into_bytes());
    out
}

pub(crate) fn encode(bytes: &[u8]) -> String {
    URL_SAFE_NO_PAD.encode(bytes)
}

/// Unpadded base64url, strictly: no padding, no other alphabet, no trailing bits.
fn decode(part: &str) -> Result<Vec<u8>, JwsRejected> {
    if part.is_empty() {
        return Err(JwsRejected::Malformed);
    }
    URL_SAFE_NO_PAD
        .decode(part)
        .map_err(|_| JwsRejected::Malformed)
}

//! Compact JWS with HS256 only (RFC 7515, RFC 7518 §3.2): signing, and splitting a token into its verified parts.
//!
//! The header is fixed. A token whose header is anything but exactly [`HEADER`], byte for byte, is refused before
//! the signature is looked at, so neither `alg` nor any other header field is ever chosen by the token.

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use hmac::{Hmac, KeyInit, Mac};
use sha2::Sha256;
use speedyspec_wp_users_contracts::TokenRejected;
use subtle::ConstantTimeEq;
use zeroize::Zeroizing;

/// The only header issued or accepted.
pub(crate) const HEADER: &str = r#"{"alg":"HS256","typ":"JWT"}"#;

/// What the signing key is derived with: the key is HMAC-SHA256 over this, keyed by the secret.
const KEY_CONTEXT: &[u8] = b"ss-admin-api session v1";

type HmacSha256 = Hmac<Sha256>;

/// The signing key for `secret`.
pub(crate) fn derive_key(secret: &[u8]) -> Zeroizing<[u8; 32]> {
    mac(secret, KEY_CONTEXT)
}

/// HMAC-SHA256 of `message` under `key`.
fn mac(key: &[u8], message: &[u8]) -> Zeroizing<[u8; 32]> {
    // HMAC takes a key of any length.
    let mut mac =
        <HmacSha256 as KeyInit>::new_from_slice(key).expect("HMAC accepts any key length");
    mac.update(message);
    let mut out = Zeroizing::new([0u8; 32]);
    out.copy_from_slice(&mac.finalize().into_bytes());
    out
}

fn encode(bytes: &[u8]) -> String {
    URL_SAFE_NO_PAD.encode(bytes)
}

/// Unpadded base64url, strictly: no padding, no other alphabet, no trailing bits.
fn decode(part: &str) -> Result<Vec<u8>, TokenRejected> {
    if part.is_empty() {
        return Err(TokenRejected::Malformed);
    }
    URL_SAFE_NO_PAD
        .decode(part)
        .map_err(|_| TokenRejected::Malformed)
}

/// `payload` as a compact JWS signed with `key`.
pub(crate) fn sign(key: &[u8; 32], payload: &[u8]) -> String {
    let signing_input = format!("{}.{}", encode(HEADER.as_bytes()), encode(payload));
    let signature = mac(key, signing_input.as_bytes());
    format!("{signing_input}.{}", encode(signature.as_ref()))
}

/// The payload of `token` once its form, header and signature are checked, in that order: three base64url parts
/// ([`TokenRejected::Malformed`]), exactly [`HEADER`] ([`TokenRejected::Algorithm`]), then the signature in constant
/// time ([`TokenRejected::Signature`]). The payload is not interpreted here.
pub(crate) fn verify(key: &[u8; 32], token: &str) -> Result<Vec<u8>, TokenRejected> {
    let mut parts = token.split('.');
    let (Some(header), Some(payload), Some(signature), None) =
        (parts.next(), parts.next(), parts.next(), parts.next())
    else {
        return Err(TokenRejected::Malformed);
    };
    if decode(header)? != HEADER.as_bytes() {
        return Err(TokenRejected::Algorithm);
    }
    let payload_bytes = decode(payload)?;
    // An empty signature (`alg: none` style) decodes to nothing and so never matches.
    let signature = if signature.is_empty() {
        Vec::new()
    } else {
        decode(signature)?
    };
    let signing_input = &token[..header.len() + 1 + payload.len()];
    let expected = mac(key, signing_input.as_bytes());
    // `ct_eq` on slices of different lengths is false without comparing contents.
    if !bool::from(expected.as_slice().ct_eq(&signature)) {
        return Err(TokenRejected::Signature);
    }
    Ok(payload_bytes)
}

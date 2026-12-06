//! The front proof: how a hub worker knows a request came from this front and not from a client.
//!
//! A proof is a compact JWS (`Hs256` under [`FRONT_PROOF_CONTEXT`], derived from the front key) over
//! `{iat, jti}`: the Unix second it was made and 16 random bytes as hex. The hub worker holds the same front key (in
//! its spec) and accepts a proof for 30 seconds after `iat`. It travels in [`FRONT_PROOF_PARAM`], which
//! `strip_reserved` removes from every client request, over the front's private worker sockets only.

use std::time::{SystemTime, UNIX_EPOCH};

use speedyspec_jws::{FRONT_PROOF_CONTEXT, Hs256};

use crate::{FrontError, FrontKey, hex};

/// The param that carries the proof.
pub(crate) const FRONT_PROOF_PARAM: &str = "SPEEDYSPEC_FRONT_PROOF";

/// Unix seconds now.
pub(crate) fn now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_secs()).unwrap_or(i64::MAX))
}

/// A fresh proof under `key`.
pub(crate) fn mint(key: &FrontKey) -> Result<String, FrontError> {
    mint_at(key, now())
}

/// A proof under `key` issued at `iat`.
pub(crate) fn mint_at(key: &FrontKey, iat: i64) -> Result<String, FrontError> {
    let mut jti = [0u8; 16];
    getrandom::fill(&mut jti).map_err(|_| FrontError::Random)?;
    let claims = serde_json::json!({ "iat": iat, "jti": hex(&jti).as_str() });
    Ok(Hs256::derive(key.bytes(), FRONT_PROOF_CONTEXT).sign(&claims))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(serde::Deserialize)]
    struct Claims {
        iat: i64,
        jti: String,
    }

    #[test]
    fn a_proof_verifies_under_the_front_key_and_its_context_only() {
        let key = FrontKey::generate().unwrap();
        let proof = mint_at(&key, 1234).unwrap();
        let claims: Claims = Hs256::derive(key.bytes(), FRONT_PROOF_CONTEXT)
            .verify(&proof, 512)
            .unwrap();
        assert_eq!(claims.iat, 1234);
        assert_eq!(claims.jti.len(), 32);
        let other = FrontKey::generate().unwrap();
        assert!(
            Hs256::derive(other.bytes(), FRONT_PROOF_CONTEXT)
                .verify::<Claims>(&proof, 512)
                .is_err()
        );
        assert!(
            Hs256::derive(key.bytes(), speedyspec_jws::ASSERTION_CONTEXT)
                .verify::<Claims>(&proof, 512)
                .is_err()
        );
        assert_ne!(
            mint_at(&key, 1234).unwrap(),
            proof,
            "each proof has its own jti"
        );
    }

    #[test]
    fn a_proof_never_carries_the_key() {
        let key = FrontKey::generate().unwrap();
        let proof = mint(&key).unwrap();
        assert!(!proof.contains(key.hex().as_str()));
    }
}

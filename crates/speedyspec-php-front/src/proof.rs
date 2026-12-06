//! The front proof: how a hub worker knows a request came from this front and not from a client, and which one.
//!
//! A proof is a compact JWS (`Hs256` under [`FRONT_PROOF_CONTEXT`], derived from the front key) over
//! [`ProofClaims`]: the Unix second it was made, 16 random bytes as hex, and the one request it is good for (P31): its
//! purpose (admit, launch or link) and the site that route names, plus the hub user for a link. The hub worker holds
//! the same front key (in its spec), accepts a proof for 30 seconds after `iat`, and only on the route and target it
//! names. It travels in `SPEEDYSPEC_FRONT_PROOF`, which `strip_reserved` removes from every client request, over the
//! front's private worker sockets only.

use std::time::{SystemTime, UNIX_EPOCH};

use speedyspec_front_wire::{ProofClaims, Purpose};
use speedyspec_jws::{FRONT_PROOF_CONTEXT, Hs256};

use crate::{FrontError, hex};

/// A proof and its id.
pub struct Minted {
    /// The compact JWS.
    pub token: String,
    /// Its `jti`: the launch answer seals its secret to it.
    pub jti: String,
}

/// Unix seconds now.
pub(crate) fn now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_secs()).unwrap_or(i64::MAX))
}

/// A fresh proof under `front_key` for `purpose` on `site` (and `user`, for a link).
///
/// # Errors
///
/// [`FrontError::Random`] when no random id could be had.
pub fn mint_proof(
    front_key: &[u8],
    purpose: Purpose,
    site: u64,
    user: Option<u64>,
) -> Result<Minted, FrontError> {
    mint_at(front_key, now(), purpose, site, user)
}

/// [`mint_proof`], issued at `iat`.
pub(crate) fn mint_at(
    front_key: &[u8],
    iat: i64,
    purpose: Purpose,
    site: u64,
    user: Option<u64>,
) -> Result<Minted, FrontError> {
    let mut id = [0u8; 16];
    getrandom::fill(&mut id).map_err(|_| FrontError::Random)?;
    let claims = ProofClaims {
        iat,
        jti: hex(&id).as_str().to_owned(),
        purpose,
        site,
        user,
    };
    Ok(Minted {
        token: Hs256::derive(front_key, FRONT_PROOF_CONTEXT).sign(&claims),
        jti: claims.jti,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::FrontKey;

    #[test]
    fn a_proof_names_its_purpose_and_verifies_under_the_front_key_and_its_context_only() {
        let key = FrontKey::generate().unwrap();
        let minted = mint_at(key.bytes(), 1234, Purpose::Link, 12, Some(5)).unwrap();
        let claims: ProofClaims = Hs256::derive(key.bytes(), FRONT_PROOF_CONTEXT)
            .verify(&minted.token, 512)
            .unwrap();
        assert_eq!(claims.iat, 1234);
        assert_eq!(claims.jti, minted.jti);
        assert_eq!(claims.jti.len(), 32);
        assert!(claims.is_for(Purpose::Link, 12, Some(5)));
        let other = FrontKey::generate().unwrap();
        assert!(
            Hs256::derive(other.bytes(), FRONT_PROOF_CONTEXT)
                .verify::<ProofClaims>(&minted.token, 512)
                .is_err()
        );
        assert!(
            Hs256::derive(key.bytes(), speedyspec_jws::ASSERTION_CONTEXT)
                .verify::<ProofClaims>(&minted.token, 512)
                .is_err()
        );
        let again = mint_at(key.bytes(), 1234, Purpose::Link, 12, Some(5)).unwrap();
        assert_ne!(again.token, minted.token, "each proof has its own jti");
    }

    #[test]
    fn a_proof_never_carries_the_key() {
        let key = FrontKey::generate().unwrap();
        let minted = mint_proof(key.bytes(), Purpose::Admit, 1, None).unwrap();
        assert!(!minted.token.contains(key.hex().as_str()));
    }
}

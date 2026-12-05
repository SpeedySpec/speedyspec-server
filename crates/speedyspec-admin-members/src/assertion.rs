//! The HMAC identity assertion signer.

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use speedyspec_admin_members_contracts::{
    AssertionClaims, AssertionRejected, AssertionSigner, InstallationId, MembersError,
};
use speedyspec_jws::{ASSERTION_CONTEXT, Hs256, JwsRejected};

/// How long an assertion lives, in seconds.
pub const ASSERTION_TTL_SECS: i64 = 30;

/// The longest token the signer accepts.
const MAX_TOKEN_LEN: usize = 4096;
/// Clock skew allowed between the hub and a member, in seconds.
const LEEWAY_SECS: i64 = 5;

/// Signs and verifies assertions with HS256 under a key derived from the front key.
pub struct HmacAssertionSigner {
    key: Hs256,
    hub: InstallationId,
}

impl HmacAssertionSigner {
    /// A signer for `hub` under `front_key` (which must not be empty).
    pub fn new(front_key: &[u8], hub: InstallationId) -> Self {
        Self {
            key: Hs256::derive(front_key, ASSERTION_CONTEXT),
            hub,
        }
    }
}

impl AssertionSigner for HmacAssertionSigner {
    fn sign(&self, claims: &AssertionClaims) -> Result<String, MembersError> {
        Ok(self.key.sign(claims))
    }

    /// Checks the signature, then `aud`, then `iss`, then the times with a 5 second leeway.
    ///
    /// A wrong `iss` is reported as [`AssertionRejected::Signature`]: only a holder of the front key can sign, so a
    /// token with a valid signature and another issuer is a misuse of the key, not a distinct failure to explain.
    fn verify(
        &self,
        token: &str,
        audience: &InstallationId,
        now: i64,
    ) -> Result<AssertionClaims, AssertionRejected> {
        let claims: AssertionClaims =
            self.key.verify(token, MAX_TOKEN_LEN).map_err(|e| match e {
                JwsRejected::Malformed => AssertionRejected::Malformed,
                JwsRejected::Algorithm => AssertionRejected::Algorithm,
                JwsRejected::Signature => AssertionRejected::Signature,
            })?;
        if claims.audience != *audience {
            return Err(AssertionRejected::Audience);
        }
        if claims.hub != self.hub {
            return Err(AssertionRejected::Signature);
        }
        if now > claims.expires + LEEWAY_SECS {
            return Err(AssertionRejected::Expired);
        }
        if now + LEEWAY_SECS < claims.issued {
            return Err(AssertionRejected::NotYetValid);
        }
        Ok(claims)
    }
}

/// A fresh token id: 16 random bytes, base64url.
pub(crate) fn new_token_id() -> Result<String, getrandom::Error> {
    let mut bytes = [0u8; 16];
    getrandom::fill(&mut bytes)?;
    Ok(URL_SAFE_NO_PAD.encode(bytes))
}

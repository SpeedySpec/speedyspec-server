//! The HMAC identity assertion signer.

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use speedyspec_admin_members_contracts::{
    AssertionClaims, AssertionRejected, AssertionSigner, InstallationId, MembersError,
};
use speedyspec_jws::{ASSERTION_CONTEXT, Hs256, JwsRejected, member_assertion_secret};
use zeroize::Zeroizing;

/// How long an assertion lives, in seconds.
pub const ASSERTION_TTL_SECS: i64 = 30;

/// The longest token the signer accepts.
const MAX_TOKEN_LEN: usize = 4096;
/// The shortest front key (or member secret) accepted, in bytes.
const MIN_KEY_LEN: usize = 32;
/// Clock skew allowed between the hub and a member, in seconds.
const LEEWAY_SECS: i64 = 5;

/// Signs and verifies assertions with HS256, each installation's under its own key (P34): `Hs256` under
/// [`ASSERTION_CONTEXT`] derived from [`member_assertion_secret`]`(front key, audience)`. A member's worker holds only
/// its own secret ([`HmacAssertionSigner::member`]), never the front key, so it can verify assertions addressed to it
/// and nothing else.
pub struct HmacAssertionSigner {
    keys: Keys,
    hub: InstallationId,
}

/// Where the signing key of an audience comes from.
enum Keys {
    /// The hub's: the front key, from which every installation's secret is derived.
    Front(Zeroizing<Vec<u8>>),
    /// A member's: its own key, good for its own installation only.
    Member {
        installation: InstallationId,
        key: Hs256,
    },
}

impl HmacAssertionSigner {
    /// The hub's signer for `hub` under `front_key`.
    ///
    /// # Panics
    /// When `front_key` is shorter than 32 bytes (the front key is 32 random bytes): a short key makes the derived
    /// key guessable, so the signer fails closed rather than sign forgeable assertions.
    pub fn new(front_key: &[u8], hub: InstallationId) -> Self {
        assert!(
            front_key.len() >= MIN_KEY_LEN,
            "the front key must be at least {MIN_KEY_LEN} bytes"
        );
        Self {
            keys: Keys::Front(Zeroizing::new(front_key.to_vec())),
            hub,
        }
    }

    /// A member's signer: `installation`'s own assertion secret (from its worker's environment), for assertions
    /// `hub` issued to it.
    ///
    /// # Panics
    /// When `secret` is shorter than 32 bytes.
    pub fn member(secret: &[u8], installation: InstallationId, hub: InstallationId) -> Self {
        assert!(
            secret.len() >= MIN_KEY_LEN,
            "the member's assertion secret must be at least {MIN_KEY_LEN} bytes"
        );
        Self {
            keys: Keys::Member {
                installation,
                key: Hs256::derive(secret, ASSERTION_CONTEXT),
            },
            hub,
        }
    }

    /// `f` over the signing key of `audience`; `None` for a member asked about another installation.
    fn with_key<R>(&self, audience: &InstallationId, f: impl FnOnce(&Hs256) -> R) -> Option<R> {
        match &self.keys {
            Keys::Front(front) => {
                let secret = member_assertion_secret(front, &audience.as_str());
                Some(f(&Hs256::derive(secret.as_slice(), ASSERTION_CONTEXT)))
            }
            Keys::Member { installation, key } => (installation == audience).then(|| f(key)),
        }
    }
}

impl AssertionSigner for HmacAssertionSigner {
    fn sign(&self, claims: &AssertionClaims) -> Result<String, MembersError> {
        self.with_key(&claims.audience, |key| key.sign(claims))
            .ok_or_else(|| MembersError::InvalidInstallation(claims.audience.as_str()))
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
        // Another installation's assertion was signed under another key: to a member it is not even signed.
        let verified = self
            .with_key(audience, |key| {
                key.verify::<AssertionClaims>(token, MAX_TOKEN_LEN)
            })
            .ok_or(AssertionRejected::Signature)?;
        let claims: AssertionClaims = verified.map_err(|e| match e {
            JwsRejected::Malformed => AssertionRejected::Malformed,
            JwsRejected::Algorithm => AssertionRejected::Algorithm,
            JwsRejected::Signature => AssertionRejected::Signature,
        })?;
        // The hub never issues these; a signed one is a bug or misuse, so refuse it before trusting its times.
        if claims.expires < claims.issued || claims.expires - claims.issued > ASSERTION_TTL_SECS {
            return Err(AssertionRejected::Malformed);
        }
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

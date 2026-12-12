//! The HMAC identity assertion signer, and the API token scopes an assertion carries.
//!
//! An assertion for a request an API token authenticated carries that token's scopes, as they reach the member
//! ([`crate::carried_scopes`]), in the claim `scp`: the member's admin routes then hold the request to them, as the
//! hub's hold a token request (I-1). The published `AssertionClaims` has no such field, so the payload here is those
//! claims with `scp` beside them ([`ScopedAssertionSigner`]; the contracts take it over at their next release).
//! Scopes never widen across the boundary: the contracts' `AssertionSigner::verify`, which cannot return them,
//! refuses an assertion that carries any.

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use serde::{Deserialize, Serialize};
use speedyspec_admin_members_contracts::{
    AssertionClaims, AssertionRejected, AssertionSigner, InstallationId, MembersError,
};
use speedyspec_front_wire::MAX_ASSERTION_LEN;
use speedyspec_jws::{ASSERTION_CONTEXT, Hs256, JwsRejected, member_assertion_secret};
use speedyspec_wp_tokens_contracts::TokenScope;
use zeroize::Zeroizing;

/// How long an assertion lives, in seconds.
pub const ASSERTION_TTL_SECS: i64 = 30;

/// The longest token the signer signs or accepts.
const MAX_TOKEN_LEN: usize = MAX_ASSERTION_LEN;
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

/// An assertion's claims and the API token scopes it carries.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScopedClaims {
    /// The contracts' claims.
    pub claims: AssertionClaims,
    /// The scopes of the API token that authenticated the hub's request, as they reach the member; `None` when no
    /// API token did.
    pub scopes: Option<Vec<TokenScope>>,
}

/// Signs and verifies assertions that may carry API token scopes (Port; it moves to the members contracts at their
/// next release, beside `AssertionSigner`).
pub trait ScopedAssertionSigner: AssertionSigner {
    /// Signs `claims` with `scopes` in `scp`; with `None`, exactly as `AssertionSigner::sign`.
    ///
    /// # Errors
    /// As `AssertionSigner::sign`, and [`MembersError::Storage`] when the assertion would be longer than any reader
    /// accepts.
    fn sign_scoped(
        &self,
        claims: &AssertionClaims,
        scopes: Option<&[TokenScope]>,
    ) -> Result<String, MembersError>;

    /// Verifies as `AssertionSigner::verify`, and returns the scopes the assertion carries.
    ///
    /// # Errors
    /// As `AssertionSigner::verify`.
    fn verify_scoped(
        &self,
        token: &str,
        audience: &InstallationId,
        now: i64,
    ) -> Result<ScopedClaims, AssertionRejected>;
}

/// The JWS payload: the contracts' claims, and `scp` when the request was a token's.
#[derive(Serialize, Deserialize)]
struct Payload {
    #[serde(flatten)]
    claims: AssertionClaims,
    #[serde(rename = "scp", default, skip_serializing_if = "Option::is_none")]
    scopes: Option<Vec<TokenScope>>,
}

impl AssertionSigner for HmacAssertionSigner {
    fn sign(&self, claims: &AssertionClaims) -> Result<String, MembersError> {
        self.sign_scoped(claims, None)
    }

    /// [`ScopedAssertionSigner::verify_scoped`], refusing ([`AssertionRejected::Malformed`]) an assertion that carries
    /// scopes: a caller that cannot see them must not serve the request without them.
    fn verify(
        &self,
        token: &str,
        audience: &InstallationId,
        now: i64,
    ) -> Result<AssertionClaims, AssertionRejected> {
        match self.verify_scoped(token, audience, now)? {
            ScopedClaims {
                claims,
                scopes: None,
            } => Ok(claims),
            ScopedClaims {
                scopes: Some(_), ..
            } => Err(AssertionRejected::Malformed),
        }
    }
}

impl ScopedAssertionSigner for HmacAssertionSigner {
    fn sign_scoped(
        &self,
        claims: &AssertionClaims,
        scopes: Option<&[TokenScope]>,
    ) -> Result<String, MembersError> {
        let payload = Payload {
            claims: claims.clone(),
            scopes: scopes.map(<[TokenScope]>::to_vec),
        };
        let token = self
            .with_key(&claims.audience, |key| key.sign(&payload))
            .ok_or_else(|| MembersError::InvalidInstallation(claims.audience.as_str()))?;
        if token.len() > MAX_TOKEN_LEN {
            return Err(MembersError::Storage("the assertion is too long"));
        }
        Ok(token)
    }

    /// Checks the signature, then `aud`, then `iss`, then the times with a 5 second leeway.
    ///
    /// A wrong `iss` is reported as [`AssertionRejected::Signature`]: only a holder of the front key can sign, so a
    /// token with a valid signature and another issuer is a misuse of the key, not a distinct failure to explain.
    fn verify_scoped(
        &self,
        token: &str,
        audience: &InstallationId,
        now: i64,
    ) -> Result<ScopedClaims, AssertionRejected> {
        // Another installation's assertion was signed under another key: to a member it is not even signed.
        let verified = self
            .with_key(audience, |key| key.verify::<Payload>(token, MAX_TOKEN_LEN))
            .ok_or(AssertionRejected::Signature)?;
        let Payload { claims, scopes } = verified.map_err(|e| match e {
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
        Ok(ScopedClaims { claims, scopes })
    }
}

/// A fresh token id: 16 random bytes, base64url.
pub(crate) fn new_token_id() -> Result<String, getrandom::Error> {
    let mut bytes = [0u8; 16];
    getrandom::fill(&mut bytes)?;
    Ok(URL_SAFE_NO_PAD.encode(bytes))
}

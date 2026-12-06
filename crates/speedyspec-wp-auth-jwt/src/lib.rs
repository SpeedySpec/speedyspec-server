#![doc = include_str!("../README.md")]

mod claims;

use std::rc::Rc;

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use serde_json::Value;
use speedyspec_jws::{Hs256, JwsRejected, SESSION_CONTEXT};
use speedyspec_wp_users_contracts::{
    Authentication, SessionClaims, SessionMethod, SessionTokens, SignedIn, TokenIssueError,
    TokenRejected,
};

use claims::Claims;

/// The `aud` every session token carries.
pub const AUDIENCE: &str = "ss-admin-api";

/// The longest token verified; a longer one is [`TokenRejected::Malformed`] before any decoding.
pub const MAX_TOKEN_LEN: usize = 4096;

/// Session tokens over WordPress sessions: compact JWS, HS256, with a key derived from the site's secret.
///
/// Patterns: Adapter (the [`SessionTokens`] port over JWS), with [`Authentication`] and the clock injected
/// (Dependency Injection) so the same tokens verify against any users implementation.
pub struct JwtSessionTokens {
    jws: Hs256,
    issuer: String,
    auth: Rc<dyn Authentication>,
    clock: Rc<dyn Fn() -> i64>,
}

impl JwtSessionTokens {
    /// Tokens issued as `issuer` (the site's `home_url( '/' )`), checked against `auth`'s sessions, at the Unix time
    /// `clock` gives.
    ///
    /// The signing key is HMAC-SHA256(key: `secret`, message: `"ss-admin-api session v1"`), so the secret itself
    /// (`wp_salt( 'auth' )`) never signs anything. The caller must not pass an empty secret.
    pub fn new(
        secret: &[u8],
        issuer: String,
        auth: Rc<dyn Authentication>,
        clock: Rc<dyn Fn() -> i64>,
    ) -> Self {
        JwtSessionTokens {
            jws: Hs256::derive(secret, SESSION_CONTEXT),
            issuer,
            auth,
            clock,
        }
    }
}

/// What a refused token is reported as.
fn rejected(reason: JwsRejected) -> TokenRejected {
    match reason {
        JwsRejected::Malformed => TokenRejected::Malformed,
        JwsRejected::Algorithm => TokenRejected::Algorithm,
        JwsRejected::Signature => TokenRejected::Signature,
    }
}

/// A token id: 16 random bytes, base64url.
fn token_id() -> Result<String, TokenIssueError> {
    let mut bytes = [0u8; 16];
    getrandom::fill(&mut bytes).map_err(|e| TokenIssueError::Random(e.to_string()))?;
    Ok(URL_SAFE_NO_PAD.encode(bytes))
}

impl SessionTokens for JwtSessionTokens {
    /// Never panics: a failing random source is [`TokenIssueError::Random`].
    fn issue(
        &self,
        signed_in: &SignedIn,
        method: SessionMethod,
    ) -> Result<String, TokenIssueError> {
        let now = (self.clock)();
        let claims = Claims {
            issuer: self.issuer.clone(),
            audience: Value::String(AUDIENCE.to_owned()),
            user: signed_in.user,
            session: signed_in.session.verifier.clone(),
            method,
            issued: now,
            not_before: now,
            expires: signed_in.session.expiration,
            id: token_id()?,
        };
        Ok(self.jws.sign(&claims.to_value()))
    }

    fn verify(&self, token: &str) -> Result<SessionClaims, TokenRejected> {
        // Nothing in the payload is read before its signature is verified.
        let payload: Value = self.jws.verify(token, MAX_TOKEN_LEN).map_err(rejected)?;
        let claims = Claims::parse(&payload)?;
        if claims.issuer != self.issuer {
            return Err(TokenRejected::Issuer);
        }
        if claims.audience.as_str() != Some(AUDIENCE) {
            return Err(TokenRejected::Audience);
        }
        // No leeway: expired at `exp`, valid from `nbf`.
        let now = (self.clock)();
        if now >= claims.expires {
            return Err(TokenRejected::Expired);
        }
        if now < claims.not_before {
            return Err(TokenRejected::NotYetValid);
        }
        // A session the users API cannot check is treated as ended.
        if !matches!(
            self.auth.session_active(claims.user, &claims.session),
            Ok(true)
        ) {
            return Err(TokenRejected::SessionEnded);
        }
        Ok(SessionClaims {
            user: claims.user,
            session: claims.session,
            method: claims.method,
            issued: claims.issued,
            expires: claims.expires,
            id: claims.id,
        })
    }
}

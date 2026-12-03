//! The token's claims (RFC 7519 §4.1, with `amr` from RFC 8176 and `sid` from OpenID Connect): written when a token
//! is issued, and read, strictly, only after its signature has been verified.

use serde_json::{Map, Value, json};
use speedyspec_wp_users_contracts::{SessionMethod, TokenRejected, UserId};

/// `amr` for a password sign-in.
const PASSWORD: &str = "pwd";
/// `amr` for an application password.
const APPLICATION_PASSWORD: &str = "app";

/// What a token says, before the issuer, audience, times and session are checked.
pub(crate) struct Claims {
    pub(crate) issuer: String,
    pub(crate) audience: Value,
    pub(crate) user: UserId,
    pub(crate) session: String,
    pub(crate) method: SessionMethod,
    pub(crate) issued: i64,
    pub(crate) not_before: i64,
    pub(crate) expires: i64,
    pub(crate) id: String,
}

impl Claims {
    /// The claims as the token's payload.
    pub(crate) fn to_json(&self) -> Vec<u8> {
        let (amr, apw) = match &self.method {
            SessionMethod::Password => (PASSWORD, None),
            SessionMethod::ApplicationPassword { uuid } => (APPLICATION_PASSWORD, Some(uuid)),
        };
        let mut claims = json!({
            "iss": self.issuer,
            "aud": self.audience,
            "sub": self.user.0.to_string(),
            "sid": self.session,
            "amr": [amr],
            "iat": self.issued,
            "nbf": self.not_before,
            "exp": self.expires,
            "jti": self.id,
        });
        if let (Some(uuid), Some(map)) = (apw, claims.as_object_mut()) {
            map.insert("apw".to_owned(), Value::String(uuid.clone()));
        }
        claims.to_string().into_bytes()
    }

    /// The claims in `payload`; [`TokenRejected::Malformed`] when it is not a JSON object with every claim, each of
    /// the type this crate issues.
    pub(crate) fn parse(payload: &[u8]) -> Result<Claims, TokenRejected> {
        let value: Value = serde_json::from_slice(payload).map_err(|_| TokenRejected::Malformed)?;
        let map = value.as_object().ok_or(TokenRejected::Malformed)?;
        let method = match strings(map, "amr")?.as_slice() {
            [amr] if amr == PASSWORD && !map.contains_key("apw") => SessionMethod::Password,
            [amr] if amr == APPLICATION_PASSWORD => SessionMethod::ApplicationPassword {
                uuid: string(map, "apw")?,
            },
            _ => return Err(TokenRejected::Malformed),
        };
        Ok(Claims {
            issuer: string(map, "iss")?,
            audience: map.get("aud").cloned().ok_or(TokenRejected::Malformed)?,
            user: user(&string(map, "sub")?)?,
            session: string(map, "sid")?,
            method,
            issued: integer(map, "iat")?,
            not_before: integer(map, "nbf")?,
            expires: integer(map, "exp")?,
            id: string(map, "jti")?,
        })
    }
}

fn string(map: &Map<String, Value>, name: &str) -> Result<String, TokenRejected> {
    map.get(name)
        .and_then(Value::as_str)
        .map(str::to_owned)
        .ok_or(TokenRejected::Malformed)
}

fn integer(map: &Map<String, Value>, name: &str) -> Result<i64, TokenRejected> {
    map.get(name)
        .and_then(Value::as_i64)
        .ok_or(TokenRejected::Malformed)
}

fn strings(map: &Map<String, Value>, name: &str) -> Result<Vec<String>, TokenRejected> {
    map.get(name)
        .and_then(Value::as_array)
        .ok_or(TokenRejected::Malformed)?
        .iter()
        .map(|v| {
            v.as_str()
                .map(str::to_owned)
                .ok_or(TokenRejected::Malformed)
        })
        .collect()
}

/// `sub`: a user id as issued, canonical decimal digits of a positive id.
fn user(sub: &str) -> Result<UserId, TokenRejected> {
    let canonical =
        !sub.is_empty() && sub.bytes().all(|b| b.is_ascii_digit()) && !sub.starts_with('0');
    match sub.parse::<i64>() {
        Ok(id) if canonical && id > 0 => Ok(UserId(id)),
        _ => Err(TokenRejected::Malformed),
    }
}

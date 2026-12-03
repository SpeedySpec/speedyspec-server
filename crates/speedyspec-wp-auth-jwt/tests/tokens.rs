//! Session tokens: what is issued verifies, and a forged, altered, expired, early or ended token never does.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use hmac::{Hmac, KeyInit, Mac};
use sha2::Sha256;
use speedyspec_wp_auth_jwt::{AUDIENCE, JwtSessionTokens, MAX_TOKEN_LEN};
use speedyspec_wp_users_contracts::{
    AuthFailure, Authentication, Credentials, SessionMethod, SessionTokens, SignedIn,
    TokenRejected, UserError, UserId, WpSession,
};

const SECRET: &[u8] = b"the auth salt";
const ISSUER: &str = "https://site.example/";
const NOW: i64 = 1_800_000_000;
const EXPIRES: i64 = NOW + 2 * 86_400;
const VERIFIER: &str = "0f1e2d3c4b5a69788796a5b4c3d2e1f00f1e2d3c4b5a69788796a5b4c3d2e1f0";

/// Sessions that are active until ended.
#[derive(Default)]
struct FakeAuth {
    ended: RefCell<Vec<(UserId, String)>>,
    asked: Cell<u32>,
}

impl Authentication for FakeAuth {
    fn sign_on(&self, _: &Credentials) -> Result<SignedIn, AuthFailure> {
        unimplemented!()
    }
    fn application_password_session(&self, _: UserId, _: &str) -> Result<SignedIn, AuthFailure> {
        unimplemented!()
    }
    fn session_active(&self, user: UserId, verifier: &str) -> Result<bool, UserError> {
        self.asked.set(self.asked.get() + 1);
        Ok(!self
            .ended
            .borrow()
            .iter()
            .any(|(u, v)| *u == user && v == verifier))
    }
    fn end_session(&self, user: UserId, verifier: &str) -> Result<(), UserError> {
        self.ended.borrow_mut().push((user, verifier.to_owned()));
        Ok(())
    }
    fn log_out(&self, _: UserId) -> Result<Vec<String>, UserError> {
        Ok(Vec::new())
    }
    fn validate_logged_in(&self, _: &str) -> Option<UserId> {
        None
    }
    fn logged_in_cookie_name(&self) -> String {
        String::new()
    }
}

struct Fixture {
    auth: Rc<FakeAuth>,
    clock: Rc<Cell<i64>>,
    tokens: JwtSessionTokens,
}

fn fixture_with(secret: &[u8], issuer: &str) -> Fixture {
    let auth = Rc::new(FakeAuth::default());
    let clock = Rc::new(Cell::new(NOW));
    let now = clock.clone();
    let tokens = JwtSessionTokens::new(
        secret,
        issuer.to_owned(),
        auth.clone(),
        Rc::new(move || now.get()),
    );
    Fixture {
        auth,
        clock,
        tokens,
    }
}

fn fixture() -> Fixture {
    fixture_with(SECRET, ISSUER)
}

fn signed_in() -> SignedIn {
    SignedIn {
        user: UserId(7),
        session: WpSession {
            verifier: VERIFIER.to_owned(),
            expiration: EXPIRES,
        },
        set_cookies: Vec::new(),
    }
}

fn b64(bytes: &[u8]) -> String {
    URL_SAFE_NO_PAD.encode(bytes)
}

fn unb64(part: &str) -> Vec<u8> {
    URL_SAFE_NO_PAD.decode(part).expect("base64url")
}

/// The key the tokens are signed with, derived as the crate documents it.
fn key(secret: &[u8]) -> Vec<u8> {
    let mut mac = <Hmac<Sha256> as KeyInit>::new_from_slice(secret).unwrap();
    mac.update(b"ss-admin-api session v1");
    mac.finalize().into_bytes().to_vec()
}

/// `header.payload` signed with `secret`'s key.
fn sign(header: &str, claims: &serde_json::Value, secret: &[u8]) -> String {
    let signing = format!(
        "{}.{}",
        b64(header.as_bytes()),
        b64(claims.to_string().as_bytes())
    );
    let mut mac = <Hmac<Sha256> as KeyInit>::new_from_slice(&key(secret)).unwrap();
    mac.update(signing.as_bytes());
    format!("{signing}.{}", b64(&mac.finalize().into_bytes()))
}

const HEADER: &str = r#"{"alg":"HS256","typ":"JWT"}"#;

/// The claims of an issued token, decoded.
fn claims_of(token: &str) -> serde_json::Value {
    serde_json::from_slice(&unb64(token.split('.').nth(1).unwrap())).unwrap()
}

#[test]
fn round_trip() {
    let f = fixture();
    let token = f
        .tokens
        .issue(&signed_in(), SessionMethod::Password)
        .expect("issued");
    let parts: Vec<&str> = token.split('.').collect();
    assert_eq!(parts.len(), 3);
    assert_eq!(unb64(parts[0]), HEADER.as_bytes());
    let claims = claims_of(&token);
    assert_eq!(claims["iss"], ISSUER);
    assert_eq!(claims["aud"], AUDIENCE);
    assert_eq!(claims["sub"], "7");
    assert_eq!(claims["sid"], VERIFIER);
    assert_eq!(claims["amr"], serde_json::json!(["pwd"]));
    assert!(claims.get("apw").is_none(), "{claims}");
    assert_eq!(claims["iat"], NOW);
    assert_eq!(claims["nbf"], NOW);
    assert_eq!(claims["exp"], EXPIRES);
    assert_eq!(unb64(claims["jti"].as_str().unwrap()).len(), 16);

    let verified = f.tokens.verify(&token).expect("verifies");
    assert_eq!(verified.user, UserId(7));
    assert_eq!(verified.session, VERIFIER);
    assert_eq!(verified.method, SessionMethod::Password);
    assert_eq!(verified.issued, NOW);
    assert_eq!(verified.expires, EXPIRES);
    assert_eq!(verified.id, claims["jti"]);
    assert_eq!(f.auth.asked.get(), 1);

    // An application password's session names it, and each token has its own id.
    let method = SessionMethod::ApplicationPassword {
        uuid: "6f9c1b6e-6a3c-4c0e-9d3e-0b8f6d5c4a21".into(),
    };
    let app = f
        .tokens
        .issue(&signed_in(), method.clone())
        .expect("issued");
    let claims = claims_of(&app);
    assert_eq!(claims["amr"], serde_json::json!(["app"]));
    assert_eq!(claims["apw"], "6f9c1b6e-6a3c-4c0e-9d3e-0b8f6d5c4a21");
    assert_ne!(claims["jti"], claims_of(&token)["jti"]);
    assert_eq!(f.tokens.verify(&app).expect("verifies").method, method);
}

fn issued_claims() -> serde_json::Value {
    serde_json::json!({
        "iss": ISSUER, "aud": AUDIENCE, "sub": "7", "sid": VERIFIER, "amr": ["pwd"],
        "iat": NOW, "nbf": NOW, "exp": EXPIRES, "jti": b64(&[1; 16]),
    })
}

#[test]
fn hand_signed_token_verifies() {
    // The test's own signer matches the crate's, so the rejections below differ from it only where they say.
    let f = fixture();
    assert!(
        f.tokens
            .verify(&sign(HEADER, &issued_claims(), SECRET))
            .is_ok()
    );
}

#[test]
fn alg_none_rejected() {
    let f = fixture();
    let unsigned = format!(
        "{}.{}.",
        b64(br#"{"alg":"none","typ":"JWT"}"#),
        b64(issued_claims().to_string().as_bytes())
    );
    assert_eq!(f.tokens.verify(&unsigned), Err(TokenRejected::Algorithm));
    // Even with an HS256 signature over it.
    let signed = sign(r#"{"alg":"none","typ":"JWT"}"#, &issued_claims(), SECRET);
    assert_eq!(f.tokens.verify(&signed), Err(TokenRejected::Algorithm));
    assert_eq!(f.auth.asked.get(), 0);
}

#[test]
fn alg_hs512_rejected() {
    let f = fixture();
    let token = sign(r#"{"alg":"HS512","typ":"JWT"}"#, &issued_claims(), SECRET);
    assert_eq!(f.tokens.verify(&token), Err(TokenRejected::Algorithm));
}

#[test]
fn rs256_header_rejected() {
    let f = fixture();
    let token = sign(r#"{"alg":"RS256","typ":"JWT"}"#, &issued_claims(), SECRET);
    assert_eq!(f.tokens.verify(&token), Err(TokenRejected::Algorithm));
}

#[test]
fn extra_header_field_rejected() {
    let f = fixture();
    for header in [
        r#"{"alg":"HS256","typ":"JWT","kid":"1"}"#,
        r#"{"alg":"HS256","typ":"JWT","jku":"https://evil.example/keys"}"#,
        r#"{"alg":"HS256"}"#,
        r#"{"alg":"HS256","typ":"jwt"}"#,
        r#"{"alg":"none","alg":"HS256","typ":"JWT"}"#,
        r#"{"typ":"JWT","alg":"HS256"}"#,
        r#"{"alg":"HS256","typ":"JWT"} "#,
        "not json",
    ] {
        let token = sign(header, &issued_claims(), SECRET);
        assert_eq!(
            f.tokens.verify(&token),
            Err(TokenRejected::Algorithm),
            "{header}"
        );
    }
}

#[test]
fn tampered_sub_rejected() {
    let f = fixture();
    let token = f
        .tokens
        .issue(&signed_in(), SessionMethod::Password)
        .expect("issued");
    let parts: Vec<&str> = token.split('.').collect();
    let mut claims = claims_of(&token);
    claims["sub"] = "1".into();
    let tampered = format!(
        "{}.{}.{}",
        parts[0],
        b64(claims.to_string().as_bytes()),
        parts[2]
    );
    assert_eq!(f.tokens.verify(&tampered), Err(TokenRejected::Signature));
    // A signature cut short, or one bit flipped.
    let mut signature = unb64(parts[2]);
    let short = format!("{}.{}.{}", parts[0], parts[1], b64(&signature[..31]));
    assert_eq!(f.tokens.verify(&short), Err(TokenRejected::Signature));
    signature[0] ^= 1;
    let flipped = format!("{}.{}.{}", parts[0], parts[1], b64(&signature));
    assert_eq!(f.tokens.verify(&flipped), Err(TokenRejected::Signature));
    assert_eq!(f.auth.asked.get(), 0);
}

#[test]
fn wrong_aud() {
    let f = fixture();
    let mut claims = issued_claims();
    claims["aud"] = "wp-admin".into();
    assert_eq!(
        f.tokens.verify(&sign(HEADER, &claims, SECRET)),
        Err(TokenRejected::Audience)
    );
    claims["aud"] = serde_json::json!([AUDIENCE]);
    assert_eq!(
        f.tokens.verify(&sign(HEADER, &claims, SECRET)),
        Err(TokenRejected::Audience)
    );
}

#[test]
fn wrong_iss() {
    let f = fixture();
    let mut claims = issued_claims();
    claims["iss"] = "https://other.example/".into();
    assert_eq!(
        f.tokens.verify(&sign(HEADER, &claims, SECRET)),
        Err(TokenRejected::Issuer)
    );
    // Another site's tokens, signed with the same secret, are another issuer's.
    let other = fixture_with(SECRET, "https://other.example/");
    let token = other
        .tokens
        .issue(&signed_in(), SessionMethod::Password)
        .expect("issued");
    assert_eq!(f.tokens.verify(&token), Err(TokenRejected::Issuer));
}

#[test]
fn expired() {
    let f = fixture();
    let token = f
        .tokens
        .issue(&signed_in(), SessionMethod::Password)
        .expect("issued");
    f.clock.set(EXPIRES - 1);
    assert!(f.tokens.verify(&token).is_ok());
    // No leeway: at `exp` it has expired.
    f.clock.set(EXPIRES);
    assert_eq!(f.tokens.verify(&token), Err(TokenRejected::Expired));
    f.clock.set(EXPIRES + 1);
    assert_eq!(f.tokens.verify(&token), Err(TokenRejected::Expired));
}

#[test]
fn not_yet_valid() {
    let f = fixture();
    let token = f
        .tokens
        .issue(&signed_in(), SessionMethod::Password)
        .expect("issued");
    f.clock.set(NOW - 1);
    assert_eq!(f.tokens.verify(&token), Err(TokenRejected::NotYetValid));
    f.clock.set(NOW);
    assert!(f.tokens.verify(&token).is_ok());
}

#[test]
fn session_ended() {
    let f = fixture();
    let token = f
        .tokens
        .issue(&signed_in(), SessionMethod::Password)
        .expect("issued");
    assert!(f.tokens.verify(&token).is_ok());
    f.auth.end_session(UserId(7), VERIFIER).unwrap();
    assert_eq!(f.tokens.verify(&token), Err(TokenRejected::SessionEnded));
}

/// A session the users API cannot check is not active.
#[test]
fn session_check_failing_is_ended() {
    struct Failing;
    impl Authentication for Failing {
        fn sign_on(&self, _: &Credentials) -> Result<SignedIn, AuthFailure> {
            unimplemented!()
        }
        fn application_password_session(
            &self,
            _: UserId,
            _: &str,
        ) -> Result<SignedIn, AuthFailure> {
            unimplemented!()
        }
        fn session_active(&self, _: UserId, _: &str) -> Result<bool, UserError> {
            Err(UserError::Database("gone".into()))
        }
        fn end_session(&self, _: UserId, _: &str) -> Result<(), UserError> {
            Ok(())
        }
        fn log_out(&self, _: UserId) -> Result<Vec<String>, UserError> {
            Ok(Vec::new())
        }
        fn validate_logged_in(&self, _: &str) -> Option<UserId> {
            None
        }
        fn logged_in_cookie_name(&self) -> String {
            String::new()
        }
    }
    let tokens =
        JwtSessionTokens::new(SECRET, ISSUER.to_owned(), Rc::new(Failing), Rc::new(|| NOW));
    let token = tokens
        .issue(&signed_in(), SessionMethod::Password)
        .expect("issued");
    assert_eq!(tokens.verify(&token), Err(TokenRejected::SessionEnded));
}

#[test]
fn oversized_is_malformed() {
    let f = fixture();
    let mut claims = issued_claims();
    claims["pad"] = "x".repeat(MAX_TOKEN_LEN).into();
    let token = sign(HEADER, &claims, SECRET);
    assert!(token.len() > MAX_TOKEN_LEN);
    assert_eq!(f.tokens.verify(&token), Err(TokenRejected::Malformed));
    assert_eq!(f.auth.asked.get(), 0);
}

#[test]
fn malformed_tokens() {
    let f = fixture();
    let good = f
        .tokens
        .issue(&signed_in(), SessionMethod::Password)
        .expect("issued");
    let parts: Vec<&str> = good.split('.').collect();
    use TokenRejected::{Malformed, Signature};
    for (bad, expected) in [
        (String::new(), Malformed),
        ("abc".to_owned(), Malformed),
        (format!("{}.{}", parts[0], parts[1]), Malformed),
        (format!("{good}.x"), Malformed),
        (format!("{}..{}", parts[0], parts[2]), Malformed),
        // An empty signature is three parts whose signature never matches.
        (format!("{}.{}.", parts[0], parts[1]), Signature),
        (
            format!("{}=.{}.{}", parts[0], parts[1], parts[2]),
            Malformed,
        ),
        (
            format!("{}.{}=.{}", parts[0], parts[1], parts[2]),
            Malformed,
        ),
        (
            format!("{}.{}.+{}", parts[0], parts[1], &parts[2][1..]),
            Malformed,
        ),
        (
            format!("{}.{}.{} ", parts[0], parts[1], parts[2]),
            Malformed,
        ),
    ] {
        assert_eq!(f.tokens.verify(&bad), Err(expected), "{bad:?}");
    }
    // Claims of the wrong shape, correctly signed, are still refused.
    for (name, value) in [
        ("sub", serde_json::json!(7)),
        ("sub", serde_json::json!("0")),
        ("sub", serde_json::json!("x7")),
        ("exp", serde_json::json!("soon")),
        ("amr", serde_json::json!(["pwd", "app"])),
        ("amr", serde_json::json!(["app"])),
        ("sid", serde_json::Value::Null),
    ] {
        let mut claims = issued_claims();
        claims[name] = value.clone();
        assert_eq!(
            f.tokens.verify(&sign(HEADER, &claims, SECRET)),
            Err(TokenRejected::Malformed),
            "{name}: {value}"
        );
    }
    let mut claims = issued_claims();
    claims.as_object_mut().unwrap().remove("exp");
    assert_eq!(
        f.tokens.verify(&sign(HEADER, &claims, SECRET)),
        Err(TokenRejected::Malformed)
    );
    assert_eq!(f.auth.asked.get(), 0);
}

#[test]
fn other_secret_rejected() {
    let f = fixture();
    let other = fixture_with(b"another site's salt", ISSUER);
    let token = other
        .tokens
        .issue(&signed_in(), SessionMethod::Password)
        .expect("issued");
    assert_eq!(f.tokens.verify(&token), Err(TokenRejected::Signature));
    // Signed with the raw secret rather than the derived key.
    let mut mac = <Hmac<Sha256> as KeyInit>::new_from_slice(SECRET).unwrap();
    let signing = format!(
        "{}.{}",
        b64(HEADER.as_bytes()),
        b64(issued_claims().to_string().as_bytes())
    );
    mac.update(signing.as_bytes());
    let raw = format!("{signing}.{}", b64(&mac.finalize().into_bytes()));
    assert_eq!(f.tokens.verify(&raw), Err(TokenRejected::Signature));
}

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use serde::{Deserialize, Serialize};
use speedyspec_jws::{ASSERTION_CONTEXT, FRONT_PROOF_CONTEXT, Hs256, JwsRejected, SESSION_CONTEXT};

const SECRET: &[u8] = b"a-site-secret";
const MAX: usize = 4096;

#[derive(Debug, PartialEq, Serialize, Deserialize)]
struct Claims {
    sub: String,
    n: i64,
}

fn claims() -> Claims {
    Claims {
        sub: "42".into(),
        n: 7,
    }
}

fn b64(s: &str) -> String {
    URL_SAFE_NO_PAD.encode(s.as_bytes())
}

/// A token over `header` with the same payload and a signature taken from a valid token's tail: only the header
/// differs, so any rejection other than `Algorithm` would mean the header was not checked first.
fn with_header(header: &str, good: &str) -> String {
    let mut parts = good.split('.');
    let _ = parts.next();
    format!(
        "{}.{}.{}",
        b64(header),
        parts.next().unwrap(),
        parts.next().unwrap()
    )
}

#[test]
fn round_trips() {
    let jws = Hs256::derive(SECRET, SESSION_CONTEXT);
    let token = jws.sign(&claims());
    assert_eq!(jws.verify::<Claims>(&token, MAX), Ok(claims()));
}

#[test]
fn header_is_exactly_the_fixed_one() {
    let token = Hs256::derive(SECRET, SESSION_CONTEXT).sign(&claims());
    let header = token.split('.').next().unwrap();
    assert_eq!(
        URL_SAFE_NO_PAD.decode(header).unwrap(),
        br#"{"alg":"HS256","typ":"JWT"}"#
    );
}

#[test]
fn context_constants_are_the_documented_values() {
    assert_eq!(SESSION_CONTEXT, "ss-admin-api session v1");
    assert_eq!(ASSERTION_CONTEXT, "ss-admin-api assertion v1");
    assert_eq!(FRONT_PROOF_CONTEXT, "ss-front proof v1");
}

#[test]
fn a_token_signed_under_one_context_fails_under_another() {
    let token = Hs256::derive(SECRET, SESSION_CONTEXT).sign(&claims());
    let other = Hs256::derive(SECRET, ASSERTION_CONTEXT);
    assert_eq!(
        other.verify::<Claims>(&token, MAX),
        Err(JwsRejected::Signature)
    );
}

#[test]
fn a_token_signed_under_another_secret_fails() {
    let token = Hs256::derive(b"one", SESSION_CONTEXT).sign(&claims());
    assert_eq!(
        Hs256::derive(b"two", SESSION_CONTEXT).verify::<Claims>(&token, MAX),
        Err(JwsRejected::Signature)
    );
}

#[test]
fn any_other_header_is_refused_before_the_signature() {
    let jws = Hs256::derive(SECRET, SESSION_CONTEXT);
    let good = jws.sign(&claims());
    for header in [
        r#"{"alg":"none","typ":"JWT"}"#,
        r#"{"alg":"HS512","typ":"JWT"}"#,
        r#"{"alg":"HS256", "typ":"JWT"}"#,
        r#"{"alg":"HS256","typ":"JWT","kid":"1"}"#,
    ] {
        assert_eq!(
            jws.verify::<Claims>(&with_header(header, &good), MAX),
            Err(JwsRejected::Algorithm),
            "{header}"
        );
    }
}

#[test]
fn a_token_over_the_cap_is_malformed() {
    let jws = Hs256::derive(SECRET, SESSION_CONTEXT);
    let token = jws.sign(&claims());
    assert_eq!(jws.verify::<Claims>(&token, token.len()), Ok(claims()));
    assert_eq!(
        jws.verify::<Claims>(&token, token.len() - 1),
        Err(JwsRejected::Malformed)
    );
}

#[test]
fn a_flipped_signature_bit_fails() {
    let jws = Hs256::derive(SECRET, SESSION_CONTEXT);
    let token = jws.sign(&claims());
    let (rest, signature) = token.rsplit_once('.').unwrap();
    let mut bytes = URL_SAFE_NO_PAD.decode(signature).unwrap();
    bytes[0] ^= 1;
    let tampered = format!("{rest}.{}", URL_SAFE_NO_PAD.encode(bytes));
    assert_eq!(
        jws.verify::<Claims>(&tampered, MAX),
        Err(JwsRejected::Signature)
    );
}

#[test]
fn a_changed_payload_fails_the_signature() {
    let jws = Hs256::derive(SECRET, SESSION_CONTEXT);
    let token = jws.sign(&claims());
    let mut parts = token.split('.');
    let (header, _, signature) = (parts.next().unwrap(), parts.next(), parts.next().unwrap());
    let forged = format!("{header}.{}.{signature}", b64(r#"{"sub":"1","n":7}"#));
    assert_eq!(
        jws.verify::<Claims>(&forged, MAX),
        Err(JwsRejected::Signature)
    );
}

#[test]
fn the_wrong_number_of_parts_or_bad_base64_is_malformed() {
    let jws = Hs256::derive(SECRET, SESSION_CONTEXT);
    let token = jws.sign(&claims());
    for bad in [
        "",
        "a",
        "a.b",
        "a.b.c.d",
        "..",
        &format!("{token}.x"),
        &format!("{token}="),
    ] {
        assert_eq!(
            jws.verify::<Claims>(bad, MAX),
            Err(JwsRejected::Malformed),
            "{bad:?}"
        );
    }
}

#[test]
fn an_empty_signature_never_verifies() {
    let jws = Hs256::derive(SECRET, SESSION_CONTEXT);
    let token = jws.sign(&claims());
    let (rest, _) = token.rsplit_once('.').unwrap();
    assert_eq!(
        jws.verify::<Claims>(&format!("{rest}."), MAX),
        Err(JwsRejected::Signature)
    );
}

#[test]
fn a_validly_signed_payload_that_is_not_the_claims_is_malformed() {
    let jws = Hs256::derive(SECRET, SESSION_CONTEXT);
    let token = jws.sign(&serde_json::json!({"sub": 1}));
    assert_eq!(
        jws.verify::<Claims>(&token, MAX),
        Err(JwsRejected::Malformed)
    );
}

#[test]
fn debug_never_shows_the_key() {
    let jws = Hs256::derive(SECRET, SESSION_CONTEXT);
    assert_eq!(format!("{jws:?}"), "Hs256(***)");
}

#[test]
fn each_installation_has_its_own_assertion_secret() {
    use speedyspec_jws::member_assertion_secret;
    let a = member_assertion_secret(SECRET, "00000000-0000-4000-8000-000000000001");
    let b = member_assertion_secret(SECRET, "00000000-0000-4000-8000-000000000002");
    assert_ne!(*a, *b);
    assert_eq!(
        *a,
        *member_assertion_secret(SECRET, "00000000-0000-4000-8000-000000000001")
    );
    assert_ne!(
        *a,
        *member_assertion_secret(b"another-secret", "00000000-0000-4000-8000-000000000001")
    );
    // An assertion signed for installation A does not verify under B's secret, nor under the root secret.
    let token = Hs256::derive(a.as_slice(), ASSERTION_CONTEXT).sign(&claims());
    assert!(
        Hs256::derive(b.as_slice(), ASSERTION_CONTEXT)
            .verify::<Claims>(&token, MAX)
            .is_err()
    );
    assert!(
        Hs256::derive(SECRET, ASSERTION_CONTEXT)
            .verify::<Claims>(&token, MAX)
            .is_err()
    );
    // The secret is not the root secret or a derived key of another purpose.
    assert_ne!(a.as_slice(), SECRET);
}

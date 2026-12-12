mod common;
use common::*;
use speedyspec_admin_members::HmacAssertionSigner;
use speedyspec_admin_members_contracts::*;

const KEY: &[u8] = &[7u8; 32];
const OTHER: &[u8] = &[8u8; 32];

fn claims(audience: InstallationId, hub: InstallationId) -> AssertionClaims {
    AssertionClaims {
        hub,
        audience,
        hub_user: 7,
        member: MemberId::new(10).unwrap(),
        blog: None,
        local_user: Some(3),
        link: None,
        role: EffectiveRole::SuperAdmin,
        access: AssertedAccess::ReadWrite,
        grant_revision: 1,
        admin_base: None,
        issued: 1_000,
        expires: 1_030,
        id: "abc".into(),
    }
}

fn ids() -> (InstallationId, InstallationId) {
    (
        InstallationId::parse(HUB).unwrap(),
        InstallationId::parse(MEMBER_INSTALLATION).unwrap(),
    )
}

#[test]
fn sign_then_verify() {
    let (hub, m) = ids();
    let s = HmacAssertionSigner::new(KEY, hub);
    let c = claims(m, hub);
    let token = s.sign(&c).unwrap();
    assert_eq!(s.verify(&token, &m, 1_010).unwrap(), c);
}

#[test]
fn wrong_audience() {
    // Each audience has its own key (P34), so an assertion read as another audience's does not even verify.
    let (hub, m) = ids();
    let s = HmacAssertionSigner::new(KEY, hub);
    let token = s.sign(&claims(m, hub)).unwrap();
    assert_eq!(
        s.verify(&token, &hub, 1_010),
        Err(AssertionRejected::Signature)
    );
}

#[test]
fn expiry_with_leeway() {
    let (hub, m) = ids();
    let s = HmacAssertionSigner::new(KEY, hub);
    let token = s.sign(&claims(m, hub)).unwrap();
    assert!(s.verify(&token, &m, 1_034).is_ok());
    assert_eq!(s.verify(&token, &m, 1_036), Err(AssertionRejected::Expired));
}

#[test]
fn not_yet_valid_with_leeway() {
    let (hub, m) = ids();
    let s = HmacAssertionSigner::new(KEY, hub);
    let token = s.sign(&claims(m, hub)).unwrap();
    assert!(s.verify(&token, &m, 995).is_ok());
    assert_eq!(
        s.verify(&token, &m, 994),
        Err(AssertionRejected::NotYetValid)
    );
}

#[test]
fn another_front_key_is_a_signature_failure() {
    let (hub, m) = ids();
    let token = HmacAssertionSigner::new(OTHER, hub)
        .sign(&claims(m, hub))
        .unwrap();
    let s = HmacAssertionSigner::new(KEY, hub);
    assert_eq!(
        s.verify(&token, &m, 1_010),
        Err(AssertionRejected::Signature)
    );
}

#[test]
fn another_issuer_is_a_signature_failure() {
    let (hub, m) = ids();
    let token = HmacAssertionSigner::new(KEY, hub)
        .sign(&claims(m, m))
        .unwrap();
    let s = HmacAssertionSigner::new(KEY, hub);
    assert_eq!(
        s.verify(&token, &m, 1_010),
        Err(AssertionRejected::Signature)
    );
}

#[test]
fn garbage_and_oversize_are_malformed() {
    let (hub, m) = ids();
    let s = HmacAssertionSigner::new(KEY, hub);
    assert_eq!(
        s.verify("nope", &m, 1_010),
        Err(AssertionRejected::Malformed)
    );
    let long = "a".repeat(5000);
    assert_eq!(
        s.verify(&long, &m, 1_010),
        Err(AssertionRejected::Malformed)
    );
}

#[test]
#[should_panic]
fn an_empty_front_key_is_refused() {
    let (hub, _) = ids();
    let _ = HmacAssertionSigner::new(b"", hub);
}

#[test]
#[should_panic]
fn a_31_byte_front_key_is_refused() {
    let (hub, _) = ids();
    let _ = HmacAssertionSigner::new(&[1u8; 31], hub);
}

#[test]
fn a_lifetime_beyond_the_ttl_or_backwards_is_malformed() {
    let (hub, m) = ids();
    let s = HmacAssertionSigner::new(KEY, hub);
    let mut c = claims(m, hub);
    c.expires = c.issued + 31;
    let token = s.sign(&c).unwrap();
    assert_eq!(
        s.verify(&token, &m, 1_010),
        Err(AssertionRejected::Malformed)
    );
    c.expires = c.issued - 1;
    let token = s.sign(&c).unwrap();
    assert_eq!(
        s.verify(&token, &m, 1_000),
        Err(AssertionRejected::Malformed)
    );
}

const OTHER_INSTALLATION: &str = "00000000-0000-4000-8000-0000000000cc";

#[test]
fn an_assertion_for_one_installation_does_not_verify_for_another() {
    let (hub, a) = ids();
    let b = InstallationId::parse(OTHER_INSTALLATION).unwrap();
    let s = HmacAssertionSigner::new(KEY, hub);
    let token = s.sign(&claims(a, hub)).unwrap();
    // Each installation's assertions are signed under its own key, not the front key's assertion key.
    assert!(
        speedyspec_jws::Hs256::derive(KEY, speedyspec_jws::ASSERTION_CONTEXT)
            .verify::<serde_json::Value>(&token, 4096)
            .is_err()
    );
    // B's own signer, holding only B's secret, refuses it, even when asked as A.
    let secret_b = speedyspec_jws::member_assertion_secret(KEY, &b.as_str());
    let member_b = HmacAssertionSigner::member(secret_b.as_slice(), b, hub);
    assert_eq!(
        member_b.verify(&token, &b, 1_000),
        Err(AssertionRejected::Signature)
    );
    assert_eq!(
        member_b.verify(&token, &a, 1_000),
        Err(AssertionRejected::Signature)
    );
    // A's own signer accepts it.
    let secret_a = speedyspec_jws::member_assertion_secret(KEY, &a.as_str());
    let member_a = HmacAssertionSigner::member(secret_a.as_slice(), a, hub);
    assert_eq!(member_a.verify(&token, &a, 1_000).unwrap().audience, a);
    // A member's signer signs for itself alone.
    assert!(member_a.sign(&claims(b, hub)).is_err());
    assert!(member_a.sign(&claims(a, hub)).is_ok());
}

fn scopes(routes: usize) -> Vec<speedyspec_wp_tokens_contracts::TokenScope> {
    use speedyspec_wp_tokens_contracts::{BlogScope, TokenAccess, TokenScope};
    vec![
        TokenScope::new(
            (0..routes)
                .map(|n| format!("ss-admin-api/route-{n}"))
                .collect(),
            TokenAccess::Read,
            BlogScope::All,
        )
        .unwrap(),
    ]
}

#[test]
fn an_assertion_carries_a_tokens_scopes_and_only_the_scoped_verifier_returns_them() {
    use speedyspec_admin_members::ScopedAssertionSigner;
    let (hub, m) = ids();
    let s = HmacAssertionSigner::new(KEY, hub);
    let secret = speedyspec_jws::member_assertion_secret(KEY, &m.as_str());
    let member = HmacAssertionSigner::member(secret.as_slice(), m, hub);
    let c = claims(m, hub);
    let token = s.sign_scoped(&c, Some(&scopes(2))).unwrap();
    let verified = member.verify_scoped(&token, &m, 1_010).unwrap();
    assert_eq!(verified.claims, c);
    assert_eq!(verified.scopes, Some(scopes(2)));
    // A verifier that cannot return the scopes refuses the assertion rather than serve it without them.
    assert_eq!(
        member.verify(&token, &m, 1_010),
        Err(AssertionRejected::Malformed)
    );
    // Without scopes, both read it, and it is what `sign` makes.
    let plain = s.sign_scoped(&c, None).unwrap();
    assert_eq!(plain, s.sign(&c).unwrap());
    assert_eq!(member.verify(&plain, &m, 1_010).unwrap(), c);
    assert_eq!(
        member.verify_scoped(&plain, &m, 1_010).unwrap().scopes,
        None
    );
    // An empty list is still a token's: it allows nothing, and is not dropped.
    let none_allowed = s.sign_scoped(&c, Some(&[])).unwrap();
    assert_eq!(
        member
            .verify_scoped(&none_allowed, &m, 1_010)
            .unwrap()
            .scopes,
        Some(Vec::new())
    );
}

#[test]
fn an_assertion_too_long_to_carry_is_not_signed() {
    use speedyspec_admin_members::ScopedAssertionSigner;
    let (hub, m) = ids();
    let s = HmacAssertionSigner::new(KEY, hub);
    assert!(
        s.sign_scoped(&claims(m, hub), Some(&scopes(1_000)))
            .is_err()
    );
}

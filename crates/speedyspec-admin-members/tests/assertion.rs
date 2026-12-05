mod common;
use common::*;
use speedyspec_admin_members::HmacAssertionSigner;
use speedyspec_admin_members_contracts::*;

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
    let s = HmacAssertionSigner::new(b"front key", hub);
    let c = claims(m, hub);
    let token = s.sign(&c).unwrap();
    assert_eq!(s.verify(&token, &m, 1_010).unwrap(), c);
}

#[test]
fn wrong_audience() {
    let (hub, m) = ids();
    let s = HmacAssertionSigner::new(b"front key", hub);
    let token = s.sign(&claims(m, hub)).unwrap();
    assert_eq!(
        s.verify(&token, &hub, 1_010),
        Err(AssertionRejected::Audience)
    );
}

#[test]
fn expiry_with_leeway() {
    let (hub, m) = ids();
    let s = HmacAssertionSigner::new(b"front key", hub);
    let token = s.sign(&claims(m, hub)).unwrap();
    assert!(s.verify(&token, &m, 1_034).is_ok());
    assert_eq!(s.verify(&token, &m, 1_036), Err(AssertionRejected::Expired));
}

#[test]
fn not_yet_valid_with_leeway() {
    let (hub, m) = ids();
    let s = HmacAssertionSigner::new(b"front key", hub);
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
    let token = HmacAssertionSigner::new(b"other key", hub)
        .sign(&claims(m, hub))
        .unwrap();
    let s = HmacAssertionSigner::new(b"front key", hub);
    assert_eq!(
        s.verify(&token, &m, 1_010),
        Err(AssertionRejected::Signature)
    );
}

#[test]
fn another_issuer_is_a_signature_failure() {
    let (hub, m) = ids();
    let token = HmacAssertionSigner::new(b"front key", hub)
        .sign(&claims(m, m))
        .unwrap();
    let s = HmacAssertionSigner::new(b"front key", hub);
    assert_eq!(
        s.verify(&token, &m, 1_010),
        Err(AssertionRejected::Signature)
    );
}

#[test]
fn garbage_and_oversize_are_malformed() {
    let (hub, m) = ids();
    let s = HmacAssertionSigner::new(b"front key", hub);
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

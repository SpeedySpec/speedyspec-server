mod common;
use common::*;
use speedyspec_admin_members::Admission;
use speedyspec_admin_members_contracts::{Access, AssertedAccess, EffectiveRole, InstallationId};

fn code(e: speedyspec_admin_contracts::AdminError) -> (String, u16) {
    err(e)
}

fn world_with(connection: speedyspec_admin_members_contracts::Connection) -> World {
    let w = World::new();
    w.registry.0.borrow_mut().push(member(10, connection));
    w.grants.0.borrow_mut().push(grant(7, 10));
    w
}

#[test]
fn no_viewer_is_401() {
    let w = world_with(db(Access::ReadWrite));
    let e = w
        .service(true)
        .admit(None, 10, None, false, None)
        .unwrap_err();
    assert_eq!(code(e), ("rest_not_logged_in".into(), 401));
}

#[test]
fn unknown_id_is_404() {
    let w = world_with(db(Access::ReadWrite));
    let e = w
        .service(true)
        .admit(Some(&viewer(7, false)), 99, None, false, None)
        .unwrap_err();
    assert_eq!(code(e), ("ss_admin_member_not_found".into(), 404));
}

#[test]
fn hub_blog_needs_membership_unless_super_admin() {
    let w = world_with(db(Access::ReadWrite));
    let s = w.service(true);
    let ok = s
        .admit(Some(&viewer(7, false)), 1, None, true, None)
        .unwrap();
    assert_eq!(ok, Admission::HubBlog { blog: 1 });
    let e = s
        .admit(Some(&viewer(7, false)), 2, None, false, None)
        .unwrap_err();
    assert_eq!(code(e), ("ss_admin_site_forbidden".into(), 403));
    let ok = s
        .admit(Some(&viewer(8, true)), 2, None, false, None)
        .unwrap();
    assert_eq!(ok, Admission::HubBlog { blog: 2 });
}

#[test]
fn hub_blog_without_sites_area_is_501() {
    let w = world_with(db(Access::ReadWrite));
    let e = w
        .service(false)
        .admit(Some(&viewer(7, false)), 1, None, false, None)
        .unwrap_err();
    assert!(
        matches!(e, speedyspec_admin_contracts::AdminError::Unavailable { ref area } if area == "sites")
    );
}

#[test]
fn blog_on_single_site_member_is_404() {
    let w = world_with(db(Access::ReadWrite));
    let e = w
        .service(true)
        .admit(Some(&viewer(7, false)), 10, Some(2), false, None)
        .unwrap_err();
    assert_eq!(code(e), ("ss_admin_member_not_found".into(), 404));
}

#[test]
fn blog_on_a_network_member_is_asserted() {
    let w = world_with(db(Access::ReadWrite));
    w.registry.0.borrow_mut()[0].network = Some(network());
    let a = w
        .service(true)
        .admit(Some(&viewer(7, false)), 10, Some(2), false, None)
        .unwrap();
    let Admission::Database { assertion, .. } = a else {
        panic!()
    };
    assert_eq!(assertion.blog, Some(2));
}

#[test]
fn write_on_read_only_member_is_refused_before_anything_else() {
    let w = world_with(db(Access::ReadOnly));
    let e = w
        .service(true)
        .admit(Some(&viewer(7, false)), 10, None, true, None)
        .unwrap_err();
    assert_eq!(code(e), ("ss_admin_read_only".into(), 403));
    assert_eq!(w.signer.0.get(), 0);
}

#[test]
fn write_with_read_only_grant_is_refused_on_both_connections() {
    for c in [db(Access::ReadWrite), token()] {
        let w = world_with(c);
        w.grants.0.borrow_mut()[0].read_only = true;
        let e = w
            .service(true)
            .admit(Some(&viewer(7, false)), 10, None, true, None)
            .unwrap_err();
        assert_eq!(code(e), ("ss_admin_read_only".into(), 403));
    }
}

#[test]
fn viewer_without_grant_is_forbidden() {
    let w = world_with(db(Access::ReadWrite));
    let e = w
        .service(true)
        .admit(Some(&viewer(8, false)), 10, None, false, None)
        .unwrap_err();
    assert_eq!(code(e), ("ss_admin_member_forbidden".into(), 403));
}

#[test]
fn linked_user_gets_local_user_and_no_link_request() {
    let w = world_with(db(Access::ReadWrite));
    w.links.0.borrow_mut().insert((7, 10), 42);
    let a = w
        .service(true)
        .admit(
            Some(&viewer(7, false)),
            10,
            None,
            true,
            Some("https://hub.example/admin"),
        )
        .unwrap();
    let Admission::Database { assertion, member } = a else {
        panic!()
    };
    assert_eq!(assertion.local_user, Some(42));
    assert!(assertion.link.is_none());
    assert_eq!(assertion.audience, member.installation);
    assert_eq!(assertion.hub, InstallationId::parse(HUB).unwrap());
    assert_eq!(
        assertion.admin_base.as_deref(),
        Some("https://hub.example/admin")
    );
    assert_eq!(assertion.expires - assertion.issued, 30);
    assert_eq!(assertion.issued, 1_000);
    assert_eq!(assertion.role, EffectiveRole::Role("administrator".into()));
    assert_eq!(assertion.access, AssertedAccess::ReadWrite);
    assert_eq!(assertion.grant_revision, 3);
    assert_eq!(assertion.id.len(), 22);
}

#[test]
fn unlinked_user_gets_a_link_request_with_existing_login() {
    let w = world_with(db(Access::ReadWrite));
    w.grants.0.borrow_mut()[0].local_login = Some("old".into());
    let a = w
        .service(true)
        .admit(Some(&viewer(7, false)), 10, None, false, None)
        .unwrap();
    let Admission::Database { assertion, .. } = a else {
        panic!()
    };
    assert_eq!(assertion.local_user, None);
    let link = assertion.link.unwrap();
    assert_eq!(link.existing.as_deref(), Some("old"));
    assert_eq!(link.login, "ada");
}

#[test]
fn token_ids_differ_between_admissions() {
    let w = world_with(db(Access::ReadWrite));
    let s = w.service(true);
    let id = |a: Admission| match a {
        Admission::Database { assertion, .. } => assertion.id,
        _ => panic!(),
    };
    let one = id(s
        .admit(Some(&viewer(7, false)), 10, None, false, None)
        .unwrap());
    let two = id(s
        .admit(Some(&viewer(7, false)), 10, None, false, None)
        .unwrap());
    assert_ne!(one, two);
}

#[test]
fn read_only_member_without_local_user_is_refused() {
    let w = world_with(db(Access::ReadOnly));
    let e = w
        .service(true)
        .admit(Some(&viewer(7, false)), 10, None, false, None)
        .unwrap_err();
    assert_eq!(code(e), ("ss_admin_no_local_user".into(), 403));
    // A super admin too: a link is still needed.
    let w = world_with(db(Access::ReadOnly));
    let e = w
        .service(true)
        .admit(Some(&viewer(8, true)), 10, None, false, None)
        .unwrap_err();
    assert_eq!(code(e), ("ss_admin_no_local_user".into(), 403));
    // A link or an explicit local login satisfies it.
    w.links.0.borrow_mut().insert((8, 10), 5);
    assert!(
        w.service(true)
            .admit(Some(&viewer(8, true)), 10, None, false, None)
            .is_ok()
    );
    w.grants.0.borrow_mut()[0].local_login = Some("old".into());
    assert!(
        w.service(true)
            .admit(Some(&viewer(7, false)), 10, None, false, None)
            .is_ok()
    );
}

#[test]
fn token_member_admission() {
    let w = world_with(token());
    let a = w
        .service(true)
        .admit(Some(&viewer(7, false)), 10, None, true, None)
        .unwrap();
    assert!(matches!(
        a,
        Admission::Token {
            read_only: false,
            ..
        }
    ));
    w.grants.0.borrow_mut()[0].read_only = true;
    let a = w
        .service(true)
        .admit(Some(&viewer(7, false)), 10, None, false, None)
        .unwrap();
    assert!(matches!(
        a,
        Admission::Token {
            read_only: true,
            ..
        }
    ));
}

#[test]
fn sign_goes_through_the_signer() {
    let w = world_with(db(Access::ReadWrite));
    let s = w.service(true);
    let Admission::Database { assertion, .. } = s
        .admit(Some(&viewer(7, false)), 10, None, false, None)
        .unwrap()
    else {
        panic!()
    };
    assert_eq!(w.signer.0.get(), 0);
    assert_eq!(s.sign(&assertion, None).unwrap(), "signed");
    assert_eq!(w.signer.0.get(), 1);
}

#[test]
fn a_user_id_beyond_i64_is_not_on_any_blog() {
    let w = world_with(db(Access::ReadWrite));
    let e = w
        .service(true)
        .admit(Some(&viewer(u64::MAX, false)), 1, None, false, None)
        .unwrap_err();
    assert_eq!(code(e), ("ss_admin_site_forbidden".into(), 403));
}

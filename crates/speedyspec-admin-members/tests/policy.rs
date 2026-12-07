mod common;
use common::*;
use speedyspec_admin_members::effective;
use speedyspec_admin_members_contracts::{Access, AssertedAccess, EffectiveRole};

fn role(s: &str) -> EffectiveRole {
    EffectiveRole::Role(s.into())
}

#[test]
fn database_read_write_super_admin() {
    let m = member(10, db(Access::ReadWrite));
    let got = effective(&viewer(1, true), &m, None).unwrap();
    assert_eq!(got, (EffectiveRole::SuperAdmin, AssertedAccess::ReadWrite));
}

#[test]
fn database_read_write_grant_defaults_to_administrator() {
    let m = member(10, db(Access::ReadWrite));
    let g = grant(1, 10);
    let got = effective(&viewer(1, false), &m, Some(&g)).unwrap();
    assert_eq!(got, (role("administrator"), AssertedAccess::ReadWrite));
}

#[test]
fn database_grant_role_is_used_and_read_only_grant_restricts() {
    let m = member(10, db(Access::ReadWrite));
    let mut g = grant(1, 10);
    g.role = Some("editor".into());
    g.read_only = true;
    let got = effective(&viewer(1, false), &m, Some(&g)).unwrap();
    assert_eq!(got, (role("editor"), AssertedAccess::ReadOnly));
}

#[test]
fn database_read_only_super_admin_and_grant() {
    let m = member(10, db(Access::ReadOnly));
    assert_eq!(
        effective(&viewer(1, true), &m, None).unwrap(),
        (EffectiveRole::SuperAdmin, AssertedAccess::ReadOnly)
    );
    let g = grant(1, 10);
    assert_eq!(
        effective(&viewer(1, false), &m, Some(&g)).unwrap(),
        (role("administrator"), AssertedAccess::ReadOnly)
    );
}

#[test]
fn token_member_rows() {
    let m = member(10, token());
    assert_eq!(
        effective(&viewer(1, true), &m, None).unwrap(),
        (role("token"), AssertedAccess::ReadWrite)
    );
    let mut g = grant(1, 10);
    assert_eq!(
        effective(&viewer(1, false), &m, Some(&g)).unwrap(),
        (role("token"), AssertedAccess::ReadWrite)
    );
    g.read_only = true;
    assert_eq!(
        effective(&viewer(1, false), &m, Some(&g)).unwrap(),
        (role("token"), AssertedAccess::ReadOnly)
    );
}

#[test]
fn no_grant_and_not_super_admin_is_forbidden() {
    for connection in [db(Access::ReadWrite), token()] {
        let m = member(10, connection);
        let e = effective(&viewer(1, false), &m, None).unwrap_err();
        assert_eq!(err(e), ("ss_admin_member_forbidden".to_string(), 403));
    }
}

//! The member side of a connected installation: the hub user's local user found by its link mark, else linked to a
//! named login or created (never by matching e-mail, never taking over a local user of the same login), and the
//! role the hub grants now applied once per (grant revision, role), never from an older assertion (P37); super admin
//! on a network revoked only where the hub granted it (P39).

mod common;

use std::cell::RefCell;
use std::rc::Rc;

use common::*;
use speedyspec_admin_members::{
    AppliedGrant, GRANT_APPLIED_META, GRANTED_SUPER_ADMIN_META, LINK_META, LocalUsers,
    MemberSignIn, NewLocalUser, WordPressMemberRoles, link_mark, sign_in,
};
use speedyspec_admin_members_contracts::*;

/// One local user of the fake member.
#[derive(Clone, Debug)]
struct Local {
    id: i64,
    login: String,
    email: String,
    role: Option<String>,
    meta: Vec<(String, String)>,
}

/// The member's users in memory, recording every write.
#[derive(Default)]
struct FakeUsers {
    users: RefCell<Vec<Local>>,
    roles: Vec<&'static str>,
    network: bool,
    super_admins: RefCell<Vec<i64>>,
    /// `set_role` calls, in order.
    role_writes: RefCell<Vec<(i64, String)>>,
    /// Every write, for the read-only checks.
    writes: RefCell<u32>,
    /// Users the network refuses to revoke (its admin e-mail, `$super_admins` in code).
    fixed_super_admins: Vec<i64>,
    /// The network's super admins are fixed in code: `grant_super_admin` refuses everyone.
    super_admins_in_code: bool,
}

impl FakeUsers {
    fn new() -> Self {
        FakeUsers {
            roles: vec!["administrator", "editor", "author", "subscriber"],
            ..FakeUsers::default()
        }
    }

    fn with(self, id: i64, login: &str, email: &str) -> Self {
        self.users.borrow_mut().push(Local {
            id,
            login: login.into(),
            email: email.into(),
            role: Some("subscriber".into()),
            meta: Vec::new(),
        });
        self
    }

    fn user(&self, id: i64) -> Local {
        self.users
            .borrow()
            .iter()
            .find(|u| u.id == id)
            .cloned()
            .expect("the user exists")
    }

    fn by(&self, login: &str) -> Option<Local> {
        self.users
            .borrow()
            .iter()
            .find(|u| u.login == login)
            .cloned()
    }

    fn write(&self) {
        *self.writes.borrow_mut() += 1;
    }
}

impl LocalUsers for FakeUsers {
    fn by_login(&self, login: &str) -> Result<Option<i64>, MembersError> {
        Ok(self.by(login).map(|u| u.id))
    }

    fn with_meta(&self, key: &str, value: &str) -> Result<Option<i64>, MembersError> {
        Ok(self
            .users
            .borrow()
            .iter()
            .find(|u| u.meta.iter().any(|(k, v)| k == key && v == value))
            .map(|u| u.id))
    }

    fn meta(&self, user: i64, key: &str) -> Result<Option<String>, MembersError> {
        Ok(self
            .user(user)
            .meta
            .iter()
            .find(|(k, _)| k == key)
            .map(|(_, v)| v.clone()))
    }

    fn set_meta(&self, user: i64, key: &str, value: &str) -> Result<(), MembersError> {
        self.write();
        let mut users = self.users.borrow_mut();
        let local = users.iter_mut().find(|u| u.id == user).unwrap();
        local.meta.retain(|(k, _)| k != key);
        local.meta.push((key.into(), value.into()));
        Ok(())
    }

    fn delete_meta(&self, user: i64, key: &str) -> Result<(), MembersError> {
        self.write();
        let mut users = self.users.borrow_mut();
        let local = users.iter_mut().find(|u| u.id == user).unwrap();
        local.meta.retain(|(k, _)| k != key);
        Ok(())
    }

    fn create(&self, user: &NewLocalUser) -> Result<i64, MembersError> {
        self.write();
        let id = self.users.borrow().iter().map(|u| u.id).max().unwrap_or(0) + 1;
        self.users.borrow_mut().push(Local {
            id,
            login: user.login.clone(),
            email: user.email.clone(),
            role: Some("subscriber".into()),
            meta: Vec::new(),
        });
        Ok(id)
    }

    fn role_exists(&self, role: &str) -> Result<bool, MembersError> {
        Ok(self.roles.contains(&role))
    }

    fn set_role(&self, user: i64, role: &str) -> Result<(), MembersError> {
        self.write();
        self.role_writes.borrow_mut().push((user, role.into()));
        let mut users = self.users.borrow_mut();
        users.iter_mut().find(|u| u.id == user).unwrap().role = Some(role.into());
        Ok(())
    }

    fn is_network(&self) -> Result<bool, MembersError> {
        Ok(self.network)
    }

    fn is_super_admin(&self, user: i64) -> Result<bool, MembersError> {
        Ok(self.super_admins.borrow().contains(&user))
    }

    fn grant_super_admin(&self, user: i64) -> Result<bool, MembersError> {
        if self.super_admins_in_code {
            return Ok(false);
        }
        self.write();
        self.super_admins.borrow_mut().push(user);
        Ok(true)
    }

    fn revoke_super_admin(&self, user: i64) -> Result<bool, MembersError> {
        if self.fixed_super_admins.contains(&user) {
            return Ok(false);
        }
        self.write();
        self.super_admins.borrow_mut().retain(|u| *u != user);
        Ok(true)
    }
}

fn hub() -> InstallationId {
    InstallationId::parse(HUB).unwrap()
}

fn request(login: &str, existing: Option<&str>) -> LinkRequest {
    LinkRequest {
        login: login.into(),
        email: format!("{login}@hub.example"),
        display_name: "Alice".into(),
        existing: existing.map(Into::into),
    }
}

/// An assertion for hub user 7, unlinked unless `local_user`, with `role` at revision `revision`.
fn claims(
    local_user: Option<i64>,
    link: Option<LinkRequest>,
    role: EffectiveRole,
) -> AssertionClaims {
    AssertionClaims {
        hub: hub(),
        audience: InstallationId::parse(MEMBER_INSTALLATION).unwrap(),
        hub_user: 7,
        member: MemberId::new(12).unwrap(),
        blog: None,
        local_user,
        link,
        role,
        access: AssertedAccess::ReadWrite,
        grant_revision: 1,
        admin_base: None,
        issued: 100,
        expires: 130,
        id: "j".into(),
    }
}

fn roles(users: &Rc<FakeUsers>, read_only: bool) -> WordPressMemberRoles {
    WordPressMemberRoles::new(users.clone(), read_only)
}

fn local_user_error(e: MembersError) -> (String, String) {
    match e {
        MembersError::LocalUser { code, message } => (code, message),
        other => panic!("not a local user error: {other:?}"),
    }
}

#[test]
fn the_link_mark_names_the_hub_and_its_user() {
    assert_eq!(link_mark(&hub(), 7), format!("{HUB}:7"));
    assert_eq!(LINK_META, "speedyspec_hub_link");
    assert_eq!(GRANT_APPLIED_META, "speedyspec_hub_grant_applied");
    assert_eq!(
        GRANTED_SUPER_ADMIN_META,
        "speedyspec_hub_granted_super_admin"
    );
}

#[test]
fn a_first_sign_in_creates_the_local_user_with_the_granted_role() {
    let users = Rc::new(FakeUsers::new());
    let roles = roles(&users, false);
    let c = claims(
        None,
        Some(request("alice", None)),
        EffectiveRole::Role("administrator".into()),
    );
    let signed = sign_in(&roles, &c, false).unwrap();
    let alice = users.by("alice").expect("alice was created");
    assert_eq!(
        signed,
        MemberSignIn {
            user: alice.id,
            record_link: true
        }
    );
    assert_eq!(alice.email, "alice@hub.example");
    assert_eq!(alice.role.as_deref(), Some("administrator"));
    assert!(
        alice
            .meta
            .contains(&(LINK_META.into(), link_mark(&hub(), 7)))
    );
    let applied = users.meta(alice.id, GRANT_APPLIED_META).unwrap().unwrap();
    assert_eq!(
        AppliedGrant::from_json(&applied),
        Some(AppliedGrant {
            grant_revision: 1,
            role: "administrator".into(),
            issued: 100,
        }),
        "{applied}"
    );
    // The link is found again by its mark: the next request creates nothing and reports nothing.
    let again = claims(
        Some(alice.id),
        None,
        EffectiveRole::Role("administrator".into()),
    );
    assert_eq!(
        sign_in(&roles, &again, false).unwrap(),
        MemberSignIn {
            user: alice.id,
            record_link: false
        }
    );
    assert_eq!(users.users.borrow().len(), 1);
}

#[test]
fn a_local_user_of_the_same_login_is_never_taken_over() {
    let users = Rc::new(FakeUsers::new().with(1, "alice", "alice@hub.example").with(
        2,
        "alice-2",
        "x@m.example",
    ));
    let roles = roles(&users, false);
    let c = claims(
        None,
        Some(request("alice", None)),
        EffectiveRole::Role("editor".into()),
    );
    let signed = sign_in(&roles, &c, false).unwrap();
    let created = users.by("alice-3").expect("the first free suffix");
    assert_eq!(signed.user, created.id);
    // Neither existing user was touched.
    for id in [1, 2] {
        let user = users.user(id);
        assert!(user.meta.is_empty(), "{user:?}");
        assert_eq!(user.role.as_deref(), Some("subscriber"));
    }
}

#[test]
fn a_local_user_is_never_found_by_its_email() {
    let users = Rc::new(FakeUsers::new().with(1, "someone", "alice@hub.example"));
    let roles = roles(&users, false);
    let c = claims(
        None,
        Some(request("alice", None)),
        EffectiveRole::Role("editor".into()),
    );
    let signed = sign_in(&roles, &c, false).unwrap();
    assert_ne!(signed.user, 1);
    assert_eq!(users.by("alice").unwrap().id, signed.user);
    assert!(users.user(1).meta.is_empty());
}

#[test]
fn a_named_local_user_is_linked() {
    let users = Rc::new(FakeUsers::new().with(4, "bob", "bob@m.example"));
    let roles = roles(&users, false);
    let c = claims(
        None,
        Some(request("alice", Some("bob"))),
        EffectiveRole::Role("author".into()),
    );
    let signed = sign_in(&roles, &c, false).unwrap();
    assert_eq!(
        signed,
        MemberSignIn {
            user: 4,
            record_link: true
        }
    );
    let bob = users.user(4);
    assert!(bob.meta.contains(&(LINK_META.into(), link_mark(&hub(), 7))));
    assert_eq!(bob.role.as_deref(), Some("author"));
    assert!(users.by("alice").is_none(), "nothing was created");
}

#[test]
fn a_named_local_user_that_does_not_exist_is_403() {
    let users = Rc::new(FakeUsers::new());
    let roles = roles(&users, false);
    let c = claims(
        None,
        Some(request("alice", Some("bob"))),
        EffectiveRole::Role("author".into()),
    );
    let (code, message) = local_user_error(sign_in(&roles, &c, false).unwrap_err());
    assert_eq!(code, "ss_admin_no_local_user");
    assert!(message.contains("bob"), "{message}");
    assert!(users.users.borrow().is_empty());
}

#[test]
fn a_named_local_user_linked_to_another_hub_user_is_not_taken_over() {
    let users = Rc::new(FakeUsers::new().with(4, "bob", "bob@m.example"));
    users.set_meta(4, LINK_META, &link_mark(&hub(), 8)).unwrap();
    let roles = roles(&users, false);
    let c = claims(
        None,
        Some(request("alice", Some("bob"))),
        EffectiveRole::Role("author".into()),
    );
    let (code, _) = local_user_error(sign_in(&roles, &c, false).unwrap_err());
    assert_eq!(code, "ss_admin_no_local_user");
    assert!(
        users
            .user(4)
            .meta
            .contains(&(LINK_META.into(), link_mark(&hub(), 8)))
    );
}

#[test]
fn a_grant_revision_applies_its_role_once() {
    let users = Rc::new(FakeUsers::new());
    let roles = roles(&users, false);
    let first = claims(
        None,
        Some(request("alice", None)),
        EffectiveRole::Role("editor".into()),
    );
    let user = sign_in(&roles, &first, false).unwrap().user;
    assert_eq!(users.user(user).role.as_deref(), Some("editor"));
    let mut bumped = claims(Some(user), None, EffectiveRole::Role("author".into()));
    bumped.grant_revision = 2;
    sign_in(&roles, &bumped, false).unwrap();
    sign_in(&roles, &bumped, false).unwrap();
    assert_eq!(users.user(user).role.as_deref(), Some("author"));
    assert_eq!(
        *users.role_writes.borrow(),
        vec![(user, "editor".to_string()), (user, "author".to_string())],
        "the role changed once per revision"
    );
}

#[test]
fn a_super_admin_on_a_single_site_is_an_administrator() {
    let users = Rc::new(FakeUsers::new());
    let roles = roles(&users, false);
    let c = claims(
        None,
        Some(request("alice", None)),
        EffectiveRole::SuperAdmin,
    );
    let user = sign_in(&roles, &c, false).unwrap().user;
    assert_eq!(users.user(user).role.as_deref(), Some("administrator"));
    assert!(users.super_admins.borrow().is_empty());
}

#[test]
fn a_super_admin_on_a_network_is_granted_super_admin_and_a_role_revokes_it() {
    let users = Rc::new(FakeUsers {
        network: true,
        ..FakeUsers::new()
    });
    let roles = roles(&users, false);
    let c = claims(
        None,
        Some(request("alice", None)),
        EffectiveRole::SuperAdmin,
    );
    let user = sign_in(&roles, &c, false).unwrap().user;
    assert_eq!(*users.super_admins.borrow(), vec![user]);
    let mut demoted = claims(Some(user), None, EffectiveRole::Role("editor".into()));
    demoted.grant_revision = 2;
    sign_in(&roles, &demoted, false).unwrap();
    assert!(
        users.super_admins.borrow().is_empty(),
        "the hub granted it, so the role revokes it"
    );
    assert_eq!(users.user(user).role.as_deref(), Some("editor"));
    assert_eq!(users.meta(user, GRANTED_SUPER_ADMIN_META).unwrap(), None);
}

#[test]
fn a_role_the_member_does_not_define_is_403_naming_it() {
    let users = Rc::new(FakeUsers::new());
    let roles = roles(&users, false);
    let c = claims(
        None,
        Some(request("alice", None)),
        EffectiveRole::Role("shop_manager".into()),
    );
    let (code, message) = local_user_error(sign_in(&roles, &c, false).unwrap_err());
    assert_eq!(code, "ss_admin_no_local_user");
    assert!(message.contains("shop_manager"), "{message}");
    // Nothing was recorded as applied, so the next request tries again.
    let user = users.by("alice").unwrap();
    assert!(!user.meta.iter().any(|(k, _)| k == GRANT_APPLIED_META));
}

#[test]
fn a_read_only_member_creates_nothing_and_applies_no_role() {
    let users = Rc::new(FakeUsers::new().with(4, "bob", "bob@m.example"));
    let roles = roles(&users, true);
    // No link and no named user: 403.
    let c = claims(
        None,
        Some(request("alice", None)),
        EffectiveRole::Role("editor".into()),
    );
    let (code, _) = local_user_error(sign_in(&roles, &c, true).unwrap_err());
    assert_eq!(code, "ss_admin_no_local_user");
    // A named user is used as it is: no link mark, no role, nothing written, and no link for the hub to record (the
    // member could not find it again, so the hub keeps naming the login).
    let c = claims(
        None,
        Some(request("alice", Some("bob"))),
        EffectiveRole::Role("editor".into()),
    );
    assert_eq!(
        sign_in(&roles, &c, true).unwrap(),
        MemberSignIn {
            user: 4,
            record_link: false
        }
    );
    assert_eq!(*users.writes.borrow(), 0);
    assert_eq!(users.user(4).role.as_deref(), Some("subscriber"));
}

#[test]
fn an_unlinked_assertion_without_a_link_request_is_403() {
    let users = Rc::new(FakeUsers::new());
    let roles = roles(&users, false);
    let c = claims(Some(5), None, EffectiveRole::Role("editor".into()));
    let (code, _) = local_user_error(sign_in(&roles, &c, false).unwrap_err());
    assert_eq!(code, "ss_admin_no_local_user");
    assert!(users.users.borrow().is_empty());
}

#[test]
fn new_local_user_debug_shows_only_the_login() {
    let user = NewLocalUser {
        login: "alice".into(),
        email: "alice@hub.example".into(),
        display_name: "Alice Secret".into(),
    };
    let debug = format!("{user:?}");
    assert!(
        debug.contains("alice") && !debug.contains("hub.example") && !debug.contains("Secret"),
        "{debug}"
    );
}

/// The role `user` has after `role` at `revision`, issued at `issued`.
fn assert_at(
    roles: &WordPressMemberRoles,
    user: i64,
    role: EffectiveRole,
    revision: u64,
    issued: i64,
) {
    let mut c = claims(Some(user), None, role);
    c.grant_revision = revision;
    c.issued = issued;
    c.expires = issued + 30;
    sign_in(roles, &c, false).unwrap();
}

#[test]
fn a_hub_super_admin_demoted_at_the_same_revision_is_demoted_once() {
    // A single site: administrator, then editor, though the grant revision never moved.
    let users = Rc::new(FakeUsers::new());
    let roles = roles(&users, false);
    let c = claims(
        None,
        Some(request("alice", None)),
        EffectiveRole::SuperAdmin,
    );
    let user = sign_in(&roles, &c, false).unwrap().user;
    assert_eq!(users.user(user).role.as_deref(), Some("administrator"));
    for issued in [101, 102] {
        assert_at(
            &roles,
            user,
            EffectiveRole::Role("editor".into()),
            1,
            issued,
        );
    }
    assert_eq!(users.user(user).role.as_deref(), Some("editor"));
    assert_eq!(
        *users.role_writes.borrow(),
        vec![
            (user, "administrator".to_string()),
            (user, "editor".to_string())
        ],
        "re-applied once"
    );

    // A network: super admin, then editor at the same revision.
    let users = Rc::new(FakeUsers {
        network: true,
        ..FakeUsers::new()
    });
    let network = WordPressMemberRoles::new(users.clone(), false);
    let user = sign_in(&network, &c, false).unwrap().user;
    assert_eq!(*users.super_admins.borrow(), vec![user]);
    assert_at(&network, user, EffectiveRole::Role("editor".into()), 1, 101);
    assert!(users.super_admins.borrow().is_empty());
    assert_eq!(users.user(user).role.as_deref(), Some("editor"));
}

#[test]
fn a_grant_given_again_at_revision_1_with_another_role_is_applied() {
    let users = Rc::new(FakeUsers::new());
    let roles = roles(&users, false);
    let c = claims(
        None,
        Some(request("alice", None)),
        EffectiveRole::Role("administrator".into()),
    );
    let user = sign_in(&roles, &c, false).unwrap().user;
    // The grant was deleted and given again: its revision starts at 1 again.
    assert_at(
        &roles,
        user,
        EffectiveRole::Role("subscriber".into()),
        1,
        200,
    );
    assert_eq!(users.user(user).role.as_deref(), Some("subscriber"));
}

#[test]
fn an_older_assertion_in_flight_never_puts_back_the_role_a_newer_one_replaced() {
    let users = Rc::new(FakeUsers::new());
    let roles = roles(&users, false);
    let c = claims(
        None,
        Some(request("alice", None)),
        EffectiveRole::Role("editor".into()),
    );
    let user = sign_in(&roles, &c, false).unwrap().user;
    // Revision 2 (author), issued at 110, lands first; revision 1's editor assertion, issued at 105, after it.
    assert_at(&roles, user, EffectiveRole::Role("author".into()), 2, 110);
    assert_at(&roles, user, EffectiveRole::Role("editor".into()), 1, 105);
    assert_eq!(users.user(user).role.as_deref(), Some("author"));
    assert_eq!(
        users.role_writes.borrow().len(),
        2,
        "{:?}",
        users.role_writes.borrow()
    );
}

#[test]
fn a_local_super_admin_the_hub_never_granted_keeps_it_under_a_role() {
    let users = Rc::new(
        FakeUsers {
            network: true,
            ..FakeUsers::new()
        }
        .with(4, "bob", "bob@m.example"),
    );
    users.super_admins.borrow_mut().push(4);
    let roles = roles(&users, false);
    let c = claims(
        None,
        Some(request("alice", Some("bob"))),
        EffectiveRole::Role("editor".into()),
    );
    assert_eq!(sign_in(&roles, &c, false).unwrap().user, 4);
    assert_eq!(users.user(4).role.as_deref(), Some("editor"));
    assert_eq!(*users.super_admins.borrow(), vec![4], "never revoked");
    // Granted super admin by the hub while already one: still not the hub's to revoke.
    assert_at(&roles, 4, EffectiveRole::SuperAdmin, 2, 101);
    assert_at(&roles, 4, EffectiveRole::Role("author".into()), 3, 102);
    assert_eq!(*users.super_admins.borrow(), vec![4]);
    assert_eq!(users.meta(4, GRANTED_SUPER_ADMIN_META).unwrap(), None);
}

#[test]
fn a_super_admin_the_network_will_not_revoke_still_gets_the_role() {
    let users = Rc::new(FakeUsers {
        network: true,
        fixed_super_admins: vec![1],
        ..FakeUsers::new()
    });
    let roles = roles(&users, false);
    let c = claims(
        None,
        Some(request("alice", None)),
        EffectiveRole::SuperAdmin,
    );
    let user = sign_in(&roles, &c, false).unwrap().user;
    assert_eq!(user, 1);
    // The network's admin e-mail user: revoke_super_admin refuses. The role applies, and no 403.
    assert_at(&roles, user, EffectiveRole::Role("editor".into()), 2, 101);
    assert_eq!(users.user(user).role.as_deref(), Some("editor"));
    // Applied: the next request writes nothing more.
    let before = *users.writes.borrow();
    assert_at(&roles, user, EffectiveRole::Role("editor".into()), 2, 102);
    assert_eq!(*users.writes.borrow(), before);
}

#[test]
fn the_applied_grant_marker_round_trips_and_refuses_anything_else() {
    let applied = AppliedGrant::new(&EffectiveRole::SuperAdmin, 3, 1_700_000_000);
    assert_eq!(applied.role, "super_admin");
    assert_eq!(AppliedGrant::from_json(&applied.to_json()), Some(applied));
    for bad in [
        "",
        "3",
        "{\"grv\":-1,\"role\":\"x\",\"iat\":1}",
        "{\"grv\":1,\"iat\":1}",
    ] {
        assert_eq!(AppliedGrant::from_json(bad), None, "{bad}");
    }
}

#[test]
fn a_super_admin_the_network_will_not_grant_is_an_administrator() {
    let users = Rc::new(FakeUsers {
        network: true,
        super_admins_in_code: true,
        ..FakeUsers::new()
    });
    let roles = roles(&users, false);
    let c = claims(
        None,
        Some(request("alice", None)),
        EffectiveRole::SuperAdmin,
    );
    let user = sign_in(&roles, &c, false).unwrap().user;
    assert_eq!(users.user(user).role.as_deref(), Some("administrator"));
    assert!(users.super_admins.borrow().is_empty());
    assert_eq!(
        users.meta(user, GRANTED_SUPER_ADMIN_META).unwrap(),
        None,
        "the hub granted nothing"
    );
    // Recorded as applied: the next request writes nothing more.
    let before = *users.writes.borrow();
    assert_at(&roles, user, EffectiveRole::SuperAdmin, 1, 101);
    assert_eq!(*users.writes.borrow(), before);
}

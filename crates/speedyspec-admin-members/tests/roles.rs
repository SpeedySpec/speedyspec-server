//! The member side of a connected installation: the hub user's local user found by its link mark, else linked to a
//! named login or created (never by matching e-mail, never taking over a local user of the same login), and the
//! grant's role applied once per grant revision.

mod common;

use std::cell::RefCell;
use std::rc::Rc;

use common::*;
use speedyspec_admin_members::{
    GRANT_REVISION_META, LINK_META, LocalUsers, MemberSignIn, NewLocalUser, WordPressMemberRoles,
    link_mark, sign_in,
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

    fn grant_super_admin(&self, user: i64) -> Result<(), MembersError> {
        self.write();
        self.super_admins.borrow_mut().push(user);
        Ok(())
    }

    fn revoke_super_admin(&self, user: i64) -> Result<(), MembersError> {
        self.write();
        self.super_admins.borrow_mut().retain(|u| *u != user);
        Ok(())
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
        issued: 0,
        expires: 30,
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
    assert_eq!(GRANT_REVISION_META, "speedyspec_hub_grant_revision");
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
    assert!(
        alice
            .meta
            .contains(&(GRANT_REVISION_META.into(), "1".into()))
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
    assert!(users.super_admins.borrow().is_empty(), "\"that role only\"");
    assert_eq!(users.user(user).role.as_deref(), Some("editor"));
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
    // The revision was not recorded, so the next request tries again.
    let user = users.by("alice").unwrap();
    assert!(!user.meta.iter().any(|(k, _)| k == GRANT_REVISION_META));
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

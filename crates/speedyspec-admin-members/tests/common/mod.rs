#![allow(dead_code)]

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;

use speedyspec_admin_contracts::AdminError;
use speedyspec_admin_members::{AdmitService, ScopedAssertionSigner, ScopedClaims, Viewer};
use speedyspec_admin_members_contracts::*;
use speedyspec_wp_sites_contracts::{MySites, UserSite};
use speedyspec_wp_tokens_contracts::TokenScope;
use speedyspec_wp_users_contracts::UserId;

pub const HUB: &str = "11111111-1111-4111-8111-111111111111";
pub const MEMBER_INSTALLATION: &str = "22222222-2222-4222-8222-222222222222";

pub fn viewer(user: u64, super_admin: bool) -> Viewer {
    Viewer {
        user,
        super_admin,
        login: "ada".into(),
        email: "ada@example.com".into(),
        display_name: "Ada".into(),
    }
}

pub fn db(access: Access) -> Connection {
    Connection::Database(DatabaseConnection {
        host: "db".into(),
        database: "wp".into(),
        user: "u".into(),
        table_prefix: "wp_".into(),
        charset: None,
        collate: None,
        access,
    })
}

pub fn token() -> Connection {
    Connection::Token(TokenConnection {
        admin_api: "https://m.example".into(),
        rest_root: "/wp-json/".into(),
    })
}

pub fn member(id: u64, connection: Connection) -> Member {
    Member {
        id: MemberId::new(id).unwrap(),
        installation: InstallationId::parse(MEMBER_INSTALLATION).unwrap(),
        name: "m".into(),
        home: "https://m.example".into(),
        site_url: "https://m.example".into(),
        network: None,
        connection,
        revision: 1,
    }
}

pub fn network() -> NetworkFacts {
    NetworkFacts {
        subdomain_install: false,
        domain: "m.example".into(),
        path: "/".into(),
        site_id: 1,
        blog_id: 1,
    }
}

pub fn grant(user: u64, member: u64) -> Grant {
    Grant {
        user,
        member: MemberId::new(member).unwrap(),
        role: None,
        local_login: None,
        read_only: false,
        revision: 3,
    }
}

pub fn err(e: AdminError) -> (String, u16) {
    match e {
        AdminError::Handler { code, status, .. } => (code, status),
        other => panic!("not a handler error: {other:?}"),
    }
}

#[derive(Default)]
pub struct Registry(pub RefCell<Vec<Member>>);
impl MemberRegistry for Registry {
    fn list(&self) -> Result<Vec<Member>, MembersError> {
        Ok(self.0.borrow().clone())
    }
    fn get(&self, id: MemberId) -> Result<Option<Member>, MembersError> {
        Ok(self.0.borrow().iter().find(|m| m.id == id).cloned())
    }
    fn add(&self, _: &NewMember) -> Result<MemberId, MembersError> {
        unimplemented!()
    }
    fn update(&self, _: &Member) -> Result<Member, MembersError> {
        unimplemented!()
    }
    fn remove(&self, _: MemberId) -> Result<bool, MembersError> {
        unimplemented!()
    }
    fn is_member(&self, id: u64) -> Result<bool, MembersError> {
        Ok(self.0.borrow().iter().any(|m| m.id.get() == id))
    }
}

#[derive(Default)]
pub struct Grants(pub RefCell<Vec<Grant>>);
impl MemberGrants for Grants {
    fn for_user(&self, _: u64) -> Result<Vec<Grant>, MembersError> {
        unimplemented!()
    }
    fn for_member(&self, _: MemberId) -> Result<Vec<Grant>, MembersError> {
        unimplemented!()
    }
    fn get(&self, user: u64, member: MemberId) -> Result<Option<Grant>, MembersError> {
        Ok(self
            .0
            .borrow()
            .iter()
            .find(|g| g.user == user && g.member == member)
            .cloned())
    }
    fn put(&self, _: &Grant) -> Result<Grant, MembersError> {
        unimplemented!()
    }
    fn remove(&self, _: u64, _: MemberId) -> Result<bool, MembersError> {
        unimplemented!()
    }
}

#[derive(Default)]
pub struct Links(pub RefCell<HashMap<(u64, u64), i64>>);
impl MemberLinks for Links {
    fn get(&self, user: u64, member: MemberId) -> Result<Option<i64>, MembersError> {
        Ok(self.0.borrow().get(&(user, member.get())).copied())
    }
    fn put(&self, _: &Link) -> Result<(), MembersError> {
        unimplemented!()
    }
    fn remove_member(&self, _: MemberId) -> Result<(), MembersError> {
        unimplemented!()
    }
    fn remove_user(&self, _: u64) -> Result<(), MembersError> {
        unimplemented!()
    }
}

/// Counts what it signs, and keeps the scopes of the last.
#[derive(Default)]
pub struct CountingSigner(pub Cell<u32>, pub RefCell<Option<Vec<TokenScope>>>);
impl AssertionSigner for CountingSigner {
    fn sign(&self, claims: &AssertionClaims) -> Result<String, MembersError> {
        self.sign_scoped(claims, None)
    }
    fn verify(
        &self,
        _: &str,
        _: &InstallationId,
        _: i64,
    ) -> Result<AssertionClaims, AssertionRejected> {
        unimplemented!()
    }
}

impl ScopedAssertionSigner for CountingSigner {
    fn sign_scoped(
        &self,
        _: &AssertionClaims,
        scopes: Option<&[TokenScope]>,
    ) -> Result<String, MembersError> {
        self.0.set(self.0.get() + 1);
        *self.1.borrow_mut() = scopes.map(<[TokenScope]>::to_vec);
        Ok("signed".into())
    }
    fn verify_scoped(
        &self,
        _: &str,
        _: &InstallationId,
        _: i64,
    ) -> Result<ScopedClaims, AssertionRejected> {
        unimplemented!()
    }
}

/// Hub blogs 1 and 2; user 7 is on blog 1 only.
pub struct Sites;
impl MySites for Sites {
    fn blogs_of_user(&self, user: UserId) -> Vec<UserSite> {
        if user.0 == 7 {
            vec![UserSite {
                id: 1,
                name: "one".into(),
            }]
        } else {
            vec![]
        }
    }
    fn site(&self, id: u64) -> Option<UserSite> {
        (id == 1 || id == 2).then(|| UserSite {
            id,
            name: format!("b{id}"),
        })
    }
    fn home_url(&self, _: u64) -> String {
        unimplemented!()
    }
    fn rest_url(&self, _: u64) -> String {
        unimplemented!()
    }
    fn switch_to(&self, _: u64) {}
    fn restore(&self) {}
}

pub struct World {
    pub registry: Rc<Registry>,
    pub grants: Rc<Grants>,
    pub links: Rc<Links>,
    pub signer: Rc<CountingSigner>,
}

impl World {
    pub fn new() -> Self {
        Self {
            registry: Rc::default(),
            grants: Rc::default(),
            links: Rc::default(),
            signer: Rc::default(),
        }
    }

    pub fn service(&self, sites: bool) -> AdmitService {
        AdmitService::new(
            self.registry.clone(),
            self.grants.clone(),
            self.links.clone(),
            self.signer.clone(),
            sites.then(|| Rc::new(Sites) as Rc<dyn MySites>),
            InstallationId::parse(HUB).unwrap(),
            Rc::new(|| 1_000),
        )
    }
}

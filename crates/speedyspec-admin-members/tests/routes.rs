//! The super admin's management routes, through the registrar and the in-memory route registry.

use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, HashMap};
use std::rc::Rc;

use speedyspec_admin::{MemoryPageRegistry, MemoryRouteRegistry};
use speedyspec_admin_contracts::{
    AdminCall, AdminError, AdminReply, AdminRoute, RouteHandler, RouteName, RouteRegistry,
};
use speedyspec_admin_members::{MembersPorts, MembersStore, registrar};
use speedyspec_admin_members_contracts::*;
use speedyspec_operation_contracts::Value;
use speedyspec_php_serialize::PhpValue;
use speedyspec_rest_contracts::RestMethod;
use speedyspec_secrets_contracts::{Secret, Zeroizing};
use speedyspec_wp_users_contracts::{UserError, UserLookup};

const INSTALLATION: &str = "22222222-2222-4222-8222-222222222222";
const SECRET: &str = "s3cr3t-pa55w0rd-do-not-leak";
const ADMIN: u64 = 1;
const EDITOR: u64 = 2;

#[derive(Default)]
struct Registry {
    rows: RefCell<Vec<Member>>,
    next: Cell<u64>,
}
impl MemberRegistry for Registry {
    fn list(&self) -> Result<Vec<Member>, MembersError> {
        Ok(self.rows.borrow().clone())
    }
    fn get(&self, id: MemberId) -> Result<Option<Member>, MembersError> {
        Ok(self.rows.borrow().iter().find(|m| m.id == id).cloned())
    }
    fn add(&self, m: &NewMember) -> Result<MemberId, MembersError> {
        self.next.set(self.next.get() + 1);
        let id = MemberId::new(self.next.get()).unwrap();
        self.rows.borrow_mut().push(Member {
            id,
            installation: m.installation,
            name: m.name.clone(),
            home: m.home.clone(),
            site_url: m.site_url.clone(),
            network: m.network.clone(),
            connection: m.connection.clone(),
            revision: 1,
        });
        Ok(id)
    }
    fn update(&self, m: &Member) -> Result<Member, MembersError> {
        let mut rows = self.rows.borrow_mut();
        let row = rows
            .iter_mut()
            .find(|r| r.id == m.id)
            .ok_or(MembersError::NotFound)?;
        if row.revision != m.revision {
            return Err(MembersError::Conflict);
        }
        *row = Member {
            revision: m.revision + 1,
            ..m.clone()
        };
        Ok(row.clone())
    }
    fn remove(&self, id: MemberId) -> Result<bool, MembersError> {
        let mut rows = self.rows.borrow_mut();
        let before = rows.len();
        rows.retain(|m| m.id != id);
        Ok(rows.len() != before)
    }
    fn is_member(&self, id: u64) -> Result<bool, MembersError> {
        Ok(self.rows.borrow().iter().any(|m| m.id.get() == id))
    }
}

#[derive(Default)]
struct Grants(RefCell<Vec<Grant>>);
impl MemberGrants for Grants {
    fn for_user(&self, user: u64) -> Result<Vec<Grant>, MembersError> {
        Ok(self
            .0
            .borrow()
            .iter()
            .filter(|g| g.user == user)
            .cloned()
            .collect())
    }
    fn for_member(&self, member: MemberId) -> Result<Vec<Grant>, MembersError> {
        Ok(self
            .0
            .borrow()
            .iter()
            .filter(|g| g.member == member)
            .cloned()
            .collect())
    }
    fn get(&self, user: u64, member: MemberId) -> Result<Option<Grant>, MembersError> {
        Ok(self
            .0
            .borrow()
            .iter()
            .find(|g| g.user == user && g.member == member)
            .cloned())
    }
    fn put(&self, grant: &Grant) -> Result<Grant, MembersError> {
        let mut all = self.0.borrow_mut();
        let stored = Grant {
            revision: grant.revision + 1,
            ..grant.clone()
        };
        all.retain(|g| !(g.user == grant.user && g.member == grant.member));
        all.push(stored.clone());
        Ok(stored)
    }
    fn remove(&self, user: u64, member: MemberId) -> Result<bool, MembersError> {
        let mut all = self.0.borrow_mut();
        let before = all.len();
        all.retain(|g| !(g.user == user && g.member == member));
        Ok(all.len() != before)
    }
}

#[derive(Default)]
struct Links(RefCell<Vec<u64>>);
impl MemberLinks for Links {
    fn get(&self, _: u64, _: MemberId) -> Result<Option<i64>, MembersError> {
        Ok(None)
    }
    fn put(&self, _: &Link) -> Result<(), MembersError> {
        Ok(())
    }
    fn remove_member(&self, member: MemberId) -> Result<(), MembersError> {
        self.0.borrow_mut().push(member.get());
        Ok(())
    }
    fn remove_user(&self, _: u64) -> Result<(), MembersError> {
        Ok(())
    }
}

#[derive(Default)]
struct Secrets {
    held: RefCell<HashMap<String, Vec<u8>>>,
    fail_put: Cell<bool>,
}
impl ConnectionSecrets for Secrets {
    fn put(&self, s: &SecretRef, value: &[u8], _: u64) -> Result<(), MembersError> {
        if self.fail_put.get() {
            return Err(MembersError::Secrets("the secret store failed"));
        }
        self.held
            .borrow_mut()
            .insert(s.name().to_string(), value.to_vec());
        Ok(())
    }
    fn reveal(&self, s: &SecretRef) -> Result<Option<Secret>, MembersError> {
        Ok(self
            .held
            .borrow()
            .get(&s.name().to_string())
            .map(|v| Secret::new(Zeroizing::new(v.clone()), "0123456789abcdef".into())))
    }
    fn delete(&self, s: &SecretRef, _: u64) -> Result<bool, MembersError> {
        Ok(self
            .held
            .borrow_mut()
            .remove(&s.name().to_string())
            .is_some())
    }
}

/// Hub users 1 to 9 exist.
struct Users;
impl UserLookup for Users {
    fn user_login(&self, user: &PhpValue) -> Result<Option<Vec<u8>>, UserError> {
        Ok(match user {
            PhpValue::Int(n) if (1..=9).contains(n) => Some(b"u".to_vec()),
            _ => None,
        })
    }
    fn has_cap(&self, _: &PhpValue, _: &[u8]) -> Result<bool, UserError> {
        Ok(false)
    }
    fn user_can(&self, _: &PhpValue, _: &[u8]) -> Result<bool, UserError> {
        Ok(false)
    }
}

struct World {
    routes: Vec<AdminRoute>,
    registry: Rc<Registry>,
    grants: Rc<Grants>,
    links: Rc<Links>,
    secrets: Rc<Secrets>,
}

fn world() -> World {
    let registry = Rc::new(Registry::default());
    let grants = Rc::new(Grants::default());
    let links = Rc::new(Links::default());
    let secrets = Rc::new(Secrets::default());
    let ports = MembersPorts {
        store: Some(MembersStore {
            registry: registry.clone(),
            grants: grants.clone(),
            links: links.clone(),
            secrets: secrets.clone(),
        }),
        is_super_admin: Rc::new(|user| user == ADMIN),
        users: Some(Rc::new(Users)),
    };
    let pages = MemoryPageRegistry::new();
    let routes = MemoryRouteRegistry::new();
    registrar(ports)(&pages, &routes);
    World {
        routes: routes.routes(),
        registry,
        grants,
        links,
        secrets,
    }
}

impl World {
    fn route(&self, name: &str) -> &AdminRoute {
        self.routes
            .iter()
            .find(|r| r.name.as_str() == name)
            .unwrap_or_else(|| panic!("no route {name}"))
    }

    fn call(
        &self,
        name: &str,
        user: u64,
        params: &[(&str, &str)],
        body: Value,
    ) -> Result<AdminReply, AdminError> {
        let route = self.route(name);
        let RouteHandler::Plain(handler) = &route.handler else {
            panic!("{name} is not plain");
        };
        handler.handle(&AdminCall {
            route: RouteName::new(name).unwrap(),
            method: route.methods[0],
            path_params: params
                .iter()
                .map(|(k, v)| (k.to_string(), Value::from(*v)))
                .collect::<BTreeMap<_, _>>(),
            query: BTreeMap::new(),
            body,
            user: Some(user),
            headers: BTreeMap::new(),
            raw_body: Vec::new(),
        })
    }
}

fn status(e: AdminError) -> (String, u16) {
    match e {
        AdminError::Handler { code, status, .. } => (code, status),
        other => panic!("not a handler error: {other:?}"),
    }
}

fn db_body() -> Value {
    Value::map([
        ("installation", Value::from(INSTALLATION)),
        ("name", Value::from("Shop")),
        ("home", Value::from("https://shop.example")),
        ("siteUrl", Value::from("https://shop.example")),
        (
            "connection",
            Value::map([
                ("host", Value::from("db.internal")),
                ("database", Value::from("shop")),
                ("user", Value::from("hub")),
                ("tablePrefix", Value::from("wp_")),
            ]),
        ),
        ("secret", Value::from(SECRET)),
    ])
}

fn token_body(admin_api: &str) -> Value {
    let mut body = db_body();
    let Value::Map(map) = &mut body else {
        unreachable!()
    };
    map.insert(
        "connection".into(),
        Value::map([
            ("adminApi", Value::from(admin_api)),
            ("restRoot", Value::from("/wp-json/")),
        ]),
    );
    body
}

fn with(mut body: Value, key: &str, value: Value) -> Value {
    let Value::Map(map) = &mut body else {
        unreachable!()
    };
    map.insert(key.into(), value);
    body
}

fn create(w: &World) -> Value {
    let reply = w
        .call("ss-admin-api/members-create", ADMIN, &[], db_body())
        .unwrap();
    assert_eq!(reply.status, 201);
    reply.body
}

#[test]
fn the_routes_match_the_table() {
    let w = world();
    let table = [
        ("members", "/members", RestMethod::Get),
        ("members-create", "/members", RestMethod::Post),
        (
            "member",
            "/members/(?P<member>[1-9][0-9]*)",
            RestMethod::Get,
        ),
        (
            "member-update",
            "/members/(?P<member>[1-9][0-9]*)",
            RestMethod::Put,
        ),
        (
            "member-delete",
            "/members/(?P<member>[1-9][0-9]*)",
            RestMethod::Delete,
        ),
        (
            "member-grants",
            "/members/(?P<member>[1-9][0-9]*)/grants",
            RestMethod::Get,
        ),
        (
            "member-grant-update",
            "/members/(?P<member>[1-9][0-9]*)/grants/(?P<user>[1-9][0-9]*)",
            RestMethod::Put,
        ),
        (
            "member-grant-delete",
            "/members/(?P<member>[1-9][0-9]*)/grants/(?P<user>[1-9][0-9]*)",
            RestMethod::Delete,
        ),
    ];
    assert_eq!(w.routes.len(), table.len());
    for (name, route, method) in table {
        let r = w.route(&format!("ss-admin-api/{name}"));
        assert_eq!(r.route, route, "{name}");
        assert_eq!(r.methods, vec![method], "{name}");
        assert!(matches!(r.handler, RouteHandler::Plain(_)), "{name}");
    }
}

#[test]
fn a_user_who_is_not_a_super_admin_gets_403_on_every_route() {
    let w = world();
    for r in &w.routes {
        let name = r.name.as_str().to_string();
        let e = w
            .call(&name, EDITOR, &[("member", "1"), ("user", "3")], db_body())
            .unwrap_err();
        assert_eq!(status(e), ("rest_forbidden".into(), 403), "{name}");
    }
    assert!(w.registry.rows.borrow().is_empty());
}

#[test]
fn creating_a_member_answers_the_view_and_never_the_secret() {
    let w = world();
    let created = create(&w);
    let listed = w
        .call("ss-admin-api/members", ADMIN, &[], Value::Null)
        .unwrap()
        .body;
    let shown = w
        .call(
            "ss-admin-api/member",
            ADMIN,
            &[("member", "1")],
            Value::Null,
        )
        .unwrap()
        .body;
    for body in [&created, &shown] {
        assert_eq!(body.get("id"), Some(&Value::Int(1)));
        assert_eq!(body.get("installation"), Some(&Value::from(INSTALLATION)));
        assert_eq!(body.get("kind"), Some(&Value::from("installation")));
        assert_eq!(body.get("access"), Some(&Value::from("read-write")));
        assert_eq!(body.get("secretSet"), Some(&Value::Bool(true)));
        assert_eq!(body.get("revision"), Some(&Value::Int(1)));
        let c = body.get("connection").unwrap();
        assert_eq!(c.get("host"), Some(&Value::from("db.internal")));
        assert_eq!(c.get("tablePrefix"), Some(&Value::from("wp_")));
    }
    for body in [&created, &shown, &listed] {
        let json = serde_json::to_string(&json(body)).unwrap();
        assert!(!json.contains(SECRET), "the secret leaked: {json}");
    }
    let Value::List(items) = listed else {
        panic!("a list")
    };
    assert_eq!(items.len(), 1);
    assert_eq!(w.secrets.held.borrow().len(), 1);
}

#[test]
fn a_failed_secret_write_removes_the_row() {
    let w = world();
    w.secrets.fail_put.set(true);
    let e = w
        .call("ss-admin-api/members-create", ADMIN, &[], db_body())
        .unwrap_err();
    assert_eq!(status(e), ("ss_admin_members_failed".into(), 500));
    assert!(w.registry.rows.borrow().is_empty());
}

#[test]
fn a_token_member_needs_a_bare_https_origin() {
    let w = world();
    for bad in [
        "http://m.example",
        "https://m.example/wp",
        "https://u:p@m.example",
        "https://m.example?x=1",
        "https://m.example#f",
        "m.example",
        "https://",
    ] {
        let e = w
            .call("ss-admin-api/members-create", ADMIN, &[], token_body(bad))
            .unwrap_err();
        assert_eq!(status(e), ("rest_invalid_param".into(), 400), "{bad}");
    }
    for good in [
        "https://m.example",
        "https://m.example/",
        "https://m.example:8443",
    ] {
        let reply = w
            .call("ss-admin-api/members-create", ADMIN, &[], token_body(good))
            .unwrap();
        assert_eq!(
            reply.body.get("kind"),
            Some(&Value::from("token")),
            "{good}"
        );
        assert_eq!(reply.body.get("access"), Some(&Value::from("token")));
        assert_eq!(
            reply.body.get("connection").unwrap().get("restRoot"),
            Some(&Value::from("/wp-json/"))
        );
        w.registry.rows.borrow_mut().clear();
    }
    let body = with(
        token_body("https://m.example"),
        "connection",
        Value::map([
            ("adminApi", Value::from("https://m.example")),
            ("restRoot", Value::from("wp-json")),
        ]),
    );
    let e = w
        .call("ss-admin-api/members-create", ADMIN, &[], body)
        .unwrap_err();
    assert_eq!(status(e), ("rest_invalid_param".into(), 400));
}

#[test]
fn bad_installation_ids_and_secrets_are_400() {
    let w = world();
    for bad in ["not-a-uuid", "22222222-2222-4222-8222-22222222222A"] {
        let body = with(db_body(), "installation", Value::from(bad));
        let e = w
            .call("ss-admin-api/members-create", ADMIN, &[], body)
            .unwrap_err();
        assert_eq!(status(e), ("rest_invalid_param".into(), 400), "{bad}");
    }
    for bad in [Value::from(""), Value::Int(5), Value::Null] {
        let body = with(db_body(), "secret", bad);
        let e = w
            .call("ss-admin-api/members-create", ADMIN, &[], body)
            .unwrap_err();
        assert_eq!(status(e), ("rest_invalid_param".into(), 400));
    }
    assert!(w.registry.rows.borrow().is_empty());
}

#[test]
fn updating_with_a_stale_revision_is_409() {
    let w = world();
    create(&w);
    let body = Value::map([("name", Value::from("Shop 2")), ("revision", Value::Int(1))]);
    let ok = w
        .call(
            "ss-admin-api/member-update",
            ADMIN,
            &[("member", "1")],
            body.clone(),
        )
        .unwrap();
    assert_eq!(ok.body.get("name"), Some(&Value::from("Shop 2")));
    assert_eq!(ok.body.get("revision"), Some(&Value::Int(2)));
    let e = w
        .call(
            "ss-admin-api/member-update",
            ADMIN,
            &[("member", "1")],
            body,
        )
        .unwrap_err();
    assert_eq!(status(e), ("ss_admin_conflict".into(), 409));
}

#[test]
fn deleting_a_member_removes_grants_links_and_secrets() {
    let w = world();
    create(&w);
    let grant = Value::map([("readOnly", Value::Bool(true))]);
    w.call(
        "ss-admin-api/member-grant-update",
        ADMIN,
        &[("member", "1"), ("user", "3")],
        grant,
    )
    .unwrap();
    w.call(
        "ss-admin-api/member-delete",
        ADMIN,
        &[("member", "1")],
        Value::Null,
    )
    .unwrap();
    let e = w
        .call(
            "ss-admin-api/member",
            ADMIN,
            &[("member", "1")],
            Value::Null,
        )
        .unwrap_err();
    assert_eq!(status(e), ("ss_admin_member_not_found".into(), 404));
    assert!(w.secrets.held.borrow().is_empty());
    assert!(w.grants.0.borrow().is_empty());
    assert_eq!(*w.links.0.borrow(), vec![1]);
}

#[test]
fn granting_is_to_hub_users_that_exist() {
    let w = world();
    create(&w);
    let params = [("member", "1"), ("user", "50")];
    let e = w
        .call(
            "ss-admin-api/member-grant-update",
            ADMIN,
            &params,
            Value::map::<&str>([]),
        )
        .unwrap_err();
    assert_eq!(status(e), ("ss_admin_invalid_user".into(), 400));
    assert!(w.grants.0.borrow().is_empty());

    let params = [("member", "1"), ("user", "3")];
    let body = Value::map([
        ("role", Value::from("editor")),
        ("localLogin", Value::from("ada")),
    ]);
    let put = w
        .call("ss-admin-api/member-grant-update", ADMIN, &params, body)
        .unwrap();
    assert_eq!(put.body.get("user"), Some(&Value::Int(3)));
    assert_eq!(put.body.get("member"), Some(&Value::Int(1)));
    assert_eq!(put.body.get("role"), Some(&Value::from("editor")));
    assert_eq!(put.body.get("localLogin"), Some(&Value::from("ada")));
    assert_eq!(put.body.get("readOnly"), Some(&Value::Bool(false)));
    assert_eq!(put.body.get("revision"), Some(&Value::Int(1)));

    // An absent field keeps its value; null clears it.
    let again = w
        .call(
            "ss-admin-api/member-grant-update",
            ADMIN,
            &params,
            Value::map([("readOnly", Value::Bool(true)), ("role", Value::Null)]),
        )
        .unwrap();
    assert_eq!(again.body.get("role"), Some(&Value::Null));
    assert_eq!(again.body.get("localLogin"), Some(&Value::from("ada")));
    assert_eq!(again.body.get("readOnly"), Some(&Value::Bool(true)));
    assert_eq!(again.body.get("revision"), Some(&Value::Int(2)));

    let listed = w
        .call(
            "ss-admin-api/member-grants",
            ADMIN,
            &[("member", "1")],
            Value::Null,
        )
        .unwrap();
    let Value::List(items) = listed.body else {
        panic!("a list")
    };
    assert_eq!(items.len(), 1);

    w.call(
        "ss-admin-api/member-grant-delete",
        ADMIN,
        &params,
        Value::Null,
    )
    .unwrap();
    let e = w
        .call(
            "ss-admin-api/member-grant-delete",
            ADMIN,
            &params,
            Value::Null,
        )
        .unwrap_err();
    assert_eq!(status(e), ("ss_admin_grant_not_found".into(), 404));
}

#[test]
fn grants_of_a_missing_member_are_404() {
    let w = world();
    let e = w
        .call(
            "ss-admin-api/member-grants",
            ADMIN,
            &[("member", "9")],
            Value::Null,
        )
        .unwrap_err();
    assert_eq!(status(e), ("ss_admin_member_not_found".into(), 404));
}

fn unbound(user_lookup: bool) -> World {
    let ports = MembersPorts {
        store: None,
        is_super_admin: Rc::new(|_| true),
        users: user_lookup.then(|| Rc::new(Users) as Rc<dyn UserLookup>),
    };
    let pages = MemoryPageRegistry::new();
    let routes = MemoryRouteRegistry::new();
    registrar(ports)(&pages, &routes);
    World {
        routes: routes.routes(),
        registry: Rc::new(Registry::default()),
        grants: Rc::new(Grants::default()),
        links: Rc::new(Links::default()),
        secrets: Rc::new(Secrets::default()),
    }
}

#[test]
fn with_no_store_every_route_answers_501_for_members() {
    let w = unbound(true);
    assert_eq!(w.routes.len(), 8);
    for r in &w.routes {
        let name = r.name.as_str().to_string();
        let reply = w
            .call(&name, ADMIN, &[("member", "1"), ("user", "3")], db_body())
            .unwrap();
        assert_eq!(reply.status, 501, "{name}");
        assert_eq!(
            reply.body.get("data").unwrap().get("area"),
            Some(&Value::from("members")),
            "{name}"
        );
    }
}

#[test]
fn no_users_port_makes_granting_unavailable_for_users() {
    let w = world_without_users();
    let reply = w
        .call(
            "ss-admin-api/member-grant-update",
            ADMIN,
            &[("member", "1"), ("user", "3")],
            Value::map::<&str>([]),
        )
        .unwrap();
    assert_eq!(reply.status, 501);
    assert_eq!(
        reply.body.get("data").unwrap().get("area"),
        Some(&Value::from("users"))
    );
}

fn world_without_users() -> World {
    let registry = Rc::new(Registry::default());
    let grants = Rc::new(Grants::default());
    let links = Rc::new(Links::default());
    let secrets = Rc::new(Secrets::default());
    let ports = MembersPorts {
        store: Some(MembersStore {
            registry: registry.clone(),
            grants: grants.clone(),
            links: links.clone(),
            secrets: secrets.clone(),
        }),
        is_super_admin: Rc::new(|_| true),
        users: None,
    };
    let pages = MemoryPageRegistry::new();
    let routes = MemoryRouteRegistry::new();
    registrar(ports)(&pages, &routes);
    let w = World {
        routes: routes.routes(),
        registry,
        grants,
        links,
        secrets,
    };
    create(&w);
    w
}

#[test]
fn a_token_member_cannot_be_given_an_access() {
    let w = world();
    w.call(
        "ss-admin-api/members-create",
        ADMIN,
        &[],
        token_body("https://m.example"),
    )
    .unwrap();
    let body = Value::map([
        ("revision", Value::Int(1)),
        ("access", Value::from("read-only")),
    ]);
    let e = w
        .call(
            "ss-admin-api/member-update",
            ADMIN,
            &[("member", "1")],
            body,
        )
        .unwrap_err();
    assert_eq!(status(e), ("rest_invalid_param".into(), 400));
}

/// A secret store whose delete fails, to prove a failed DELETE leaves the member in place.
struct FailingDelete(Secrets);
impl ConnectionSecrets for FailingDelete {
    fn put(&self, s: &SecretRef, v: &[u8], a: u64) -> Result<(), MembersError> {
        self.0.put(s, v, a)
    }
    fn reveal(&self, s: &SecretRef) -> Result<Option<Secret>, MembersError> {
        self.0.reveal(s)
    }
    fn delete(&self, _: &SecretRef, _: u64) -> Result<bool, MembersError> {
        Err(MembersError::Secrets("the secret store failed"))
    }
}

#[test]
fn a_failed_delete_keeps_the_member_grants_and_can_be_retried() {
    let registry = Rc::new(Registry::default());
    let grants = Rc::new(Grants::default());
    let ports = MembersPorts {
        store: Some(MembersStore {
            registry: registry.clone(),
            grants: grants.clone(),
            links: Rc::new(Links::default()),
            secrets: Rc::new(FailingDelete(Secrets::default())),
        }),
        is_super_admin: Rc::new(|_| true),
        users: Some(Rc::new(Users)),
    };
    let pages = MemoryPageRegistry::new();
    let routes = MemoryRouteRegistry::new();
    registrar(ports)(&pages, &routes);
    let w = World {
        routes: routes.routes(),
        registry: registry.clone(),
        grants: grants.clone(),
        links: Rc::new(Links::default()),
        secrets: Rc::new(Secrets::default()),
    };
    create(&w);
    w.call(
        "ss-admin-api/member-grant-update",
        ADMIN,
        &[("member", "1"), ("user", "3")],
        Value::map::<&str>([]),
    )
    .unwrap();
    let e = w
        .call(
            "ss-admin-api/member-delete",
            ADMIN,
            &[("member", "1")],
            Value::Null,
        )
        .unwrap_err();
    assert_eq!(status(e), ("ss_admin_members_failed".into(), 500));
    assert_eq!(registry.rows.borrow().len(), 1);
    assert_eq!(grants.0.borrow().len(), 1);
}

fn json(value: &Value) -> serde_json::Value {
    match value {
        Value::Null => serde_json::Value::Null,
        Value::Bool(b) => (*b).into(),
        Value::Int(n) => (*n).into(),
        Value::String(s) => s.clone().into(),
        Value::List(items) => items.iter().map(json).collect(),
        Value::Map(map) => map.iter().map(|(k, v)| (k.clone(), json(v))).collect(),
        other => panic!("unexpected {other:?}"),
    }
}

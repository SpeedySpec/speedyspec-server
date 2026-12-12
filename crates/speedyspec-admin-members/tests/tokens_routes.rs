//! Token members through the front's admit route, and the `tokens` routes every installation serves.
//!
//! The admit route forwards a token member's call to its admin API in the same request (a recording remote stands in
//! for it) and marks the answer `X-SS-Admit: {"kind":"token","site":…}`, so the front passes it to the client. On a
//! request an API token authenticated, the admit route holds it to the token's scopes, with the site as the blog
//! and the route it will be served by, and carries the scopes that reach a database member in its assertion. The
//! `tokens` routes issue, list and revoke the caller's API tokens over the `ApiTokens` port (an in-memory one here).

mod common;

use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap};
use std::rc::Rc;

use common::{MEMBER_INSTALLATION, World, db, grant, member, token, viewer};
use speedyspec_admin::{MemoryPageRegistry, MemoryRouteRegistry};
use speedyspec_admin_contracts::{
    AdminCall, AdminError, AdminReply, AdminRoute, RouteHandler, RouteName, RouteRegistry,
};
use speedyspec_admin_members::{
    ADMIT_ROUTE, ForwardedCall, FrontPorts, FrontRequest, MembersStore, RemoteAdminApi,
    RemoteReply, TokensPorts, front_registrar, tokens_registrar,
};
use speedyspec_admin_members_contracts::*;
use speedyspec_front_wire::{ProofClaims, Purpose};
use speedyspec_operation_contracts::Value;
use speedyspec_rest_contracts::RestMethod;
use speedyspec_secrets_contracts::{Secret, Zeroizing};
use speedyspec_wp_tokens_contracts::{
    ApiToken, ApiTokens, BlogScope, IssuedToken, TokenAccess, TokenError, TokenId, TokenRejected,
    TokenScope, TokenSecret, VerifiedToken,
};
use speedyspec_wp_users_contracts::UserId;

const MEMBER_TOKEN: &str = "sst_the-hubs-token-for-the-member-0123456789";
const SITE: u64 = 12;
const USER: u64 = 5;
const MEMBER_ROOT: &str = "/wp-json/ss-admin-api/v1/sites/12/";

fn routes_of(registrar: speedyspec_admin_contracts::Registrar) -> Vec<AdminRoute> {
    let pages = MemoryPageRegistry::new();
    let routes = MemoryRouteRegistry::new();
    registrar(&pages, &routes);
    routes.routes()
}

fn route<'a>(routes: &'a [AdminRoute], name: &str) -> &'a AdminRoute {
    routes
        .iter()
        .find(|r| r.name.as_str() == name)
        .unwrap_or_else(|| panic!("no route {name}"))
}

fn handle(route: &AdminRoute, call: &AdminCall) -> Result<AdminReply, AdminError> {
    let RouteHandler::Plain(handler) = &route.handler else {
        panic!("{} is not plain", route.name.as_str());
    };
    handler.handle(call)
}

fn json(value: &Value) -> serde_json::Value {
    match value {
        Value::Null => serde_json::Value::Null,
        Value::Bool(b) => (*b).into(),
        Value::Int(n) => (*n).into(),
        Value::Float(f) => (*f).into(),
        Value::String(s) => s.clone().into(),
        Value::List(items) => items.iter().map(json).collect(),
        Value::Map(map) => map.iter().map(|(k, v)| (k.clone(), json(v))).collect(),
        other => panic!("unexpected value {other:?}"),
    }
}

fn header<'a>(reply: &'a AdminReply, name: &str) -> Vec<&'a str> {
    reply
        .headers
        .iter()
        .filter(|(n, _)| n.eq_ignore_ascii_case(name))
        .map(|(_, v)| v.as_str())
        .collect()
}

fn code(e: AdminError) -> (String, u16) {
    match e {
        AdminError::Handler { code, status, .. } => (code, status),
        other => panic!("not a handler error: {other:?}"),
    }
}

// ---- token members through the admit route ----

/// The front's request, as a front that proved it for the admit route of [`SITE`] would leave it.
struct Front {
    query: String,
    blog: Option<u64>,
}

impl FrontRequest for Front {
    fn proof(&self) -> Option<ProofClaims> {
        Some(ProofClaims {
            iat: 1_000,
            jti: "abc".into(),
            purpose: Purpose::Admit,
            site: SITE,
            user: None,
        })
    }
    fn admitting(&self) -> bool {
        true
    }
    fn member_blog(&self) -> Option<u64> {
        self.blog
    }
    fn admin_base(&self) -> Option<String> {
        Some("https://admin.example/wp-admin/".into())
    }
    fn member_root(&self) -> Option<String> {
        Some(MEMBER_ROOT.into())
    }
    fn query(&self) -> String {
        self.query.clone()
    }
    fn seal(&self, _: &[u8], _: &[u8]) -> Option<String> {
        None
    }
}

#[derive(Default)]
struct Secrets(RefCell<HashMap<String, Vec<u8>>>);

impl ConnectionSecrets for Secrets {
    fn put(&self, s: &SecretRef, value: &[u8], _: u64) -> Result<(), MembersError> {
        self.0
            .borrow_mut()
            .insert(s.name().to_string(), value.to_vec());
        Ok(())
    }
    fn reveal(&self, s: &SecretRef) -> Result<Option<Secret>, MembersError> {
        Ok(self
            .0
            .borrow()
            .get(&s.name().to_string())
            .map(|v| Secret::new(Zeroizing::new(v.clone()), "0123456789abcdef".into())))
    }
    fn delete(&self, s: &SecretRef, _: u64) -> Result<bool, MembersError> {
        Ok(self.0.borrow_mut().remove(&s.name().to_string()).is_some())
    }
}

/// A remote that records every call and answers the same.
struct Remote {
    seen: RefCell<Vec<(ForwardedCall, Vec<u8>)>>,
}

impl RemoteAdminApi for Remote {
    fn call(
        &self,
        _: &TokenConnection,
        token: &Secret,
        call: &ForwardedCall,
    ) -> Result<RemoteReply, MembersError> {
        self.seen
            .borrow_mut()
            .push((call.clone(), token.reveal().to_vec()));
        Ok(RemoteReply {
            status: 200,
            headers: vec![
                ("Content-Type".into(), "application/json".into()),
                ("X-WP-Total".into(), "1".into()),
                ("Set-Cookie".into(), "remote=1".into()),
            ],
            body: br#"{"title":"Member blog","timezone":"UTC"}"#.to_vec(),
        })
    }
}

struct Hub {
    routes: Vec<AdminRoute>,
    remote: Rc<Remote>,
    world: World,
}

/// A hub whose member [`SITE`] is a token member, granted to [`USER`] (read-only when `read_only`).
fn hub(read_only: bool, query: &str) -> Hub {
    hub_with(Setup {
        read_only,
        query,
        ..Setup::default()
    })
}

/// How [`hub_with`] sets the hub up.
struct Setup<'a> {
    /// The member's connection.
    connection: Connection,
    read_only: bool,
    query: &'a str,
    /// The blog of a connected network the front routed.
    blog: Option<u64>,
    /// The scopes of the API token that authenticated the request.
    scopes: Option<Vec<TokenScope>>,
}

impl Default for Setup<'_> {
    fn default() -> Self {
        Setup {
            connection: token(),
            read_only: false,
            query: "",
            blog: None,
            scopes: None,
        }
    }
}

/// The hub's own routes the admit route can name: `settings/general` (read and update) and `users` (list).
fn hub_route_name(method: RestMethod, path: &str) -> Option<String> {
    let name = match (method, path) {
        (RestMethod::Get, "/ss-admin-api/v1/settings/general") => "ss-admin-api/settings-general",
        (RestMethod::Post, "/ss-admin-api/v1/settings/general") => "ss-admin-api/settings-update",
        (RestMethod::Get, "/ss-admin-api/v1/users") => "ss-admin-api/users-list",
        _ => return None,
    };
    Some(name.to_owned())
}

/// A hub whose member [`SITE`] connects as `setup` says, granted to [`USER`].
fn hub_with(setup: Setup<'_>) -> Hub {
    let Setup {
        connection,
        read_only,
        query,
        blog,
        scopes,
    } = setup;
    let world = World::new();
    let mut site = member(SITE, connection);
    if blog.is_some() {
        site.network = Some(common::network());
    }
    world.registry.0.borrow_mut().push(site);
    world.grants.0.borrow_mut().push(Grant {
        read_only,
        ..grant(USER, SITE)
    });
    let secrets = Rc::new(Secrets::default());
    secrets
        .put(
            &SecretRef::token(&InstallationId::parse(MEMBER_INSTALLATION).unwrap()),
            MEMBER_TOKEN.as_bytes(),
            1,
        )
        .unwrap();
    let remote = Rc::new(Remote {
        seen: RefCell::new(Vec::new()),
    });
    let ports = FrontPorts {
        front: Some(Rc::new(Front {
            query: query.into(),
            blog,
        })),
        store: Some(MembersStore {
            registry: world.registry.clone(),
            grants: world.grants.clone(),
            links: world.links.clone(),
            secrets,
        }),
        admit: Some(world.service(false)),
        viewer: Rc::new(|user| Some(viewer(user, false))),
        rest_origin: Rc::new(|| Some("https://hub.example".into())),
        remote: remote.clone(),
        token_scopes: Rc::new(move || scopes.clone()),
        route_name: Rc::new(hub_route_name),
    };
    Hub {
        routes: routes_of(front_registrar(ports)),
        remote,
        world,
    }
}

fn admit_call(method: RestMethod, rest: &str, body: &[u8]) -> AdminCall {
    let headers = [
        ("content_type", "application/json"),
        ("accept", "application/json"),
        ("cookie", "wordpress_logged_in_x=hub-session"),
        ("authorization", "Bearer hub-bearer"),
        ("x_wp_nonce", "hub-nonce"),
    ];
    AdminCall {
        route: RouteName::new(ADMIT_ROUTE).unwrap(),
        method,
        path_params: BTreeMap::from([
            ("site".to_string(), Value::from(SITE.to_string())),
            ("rest".to_string(), Value::from(rest)),
        ]),
        query: BTreeMap::new(),
        body: Value::Null,
        user: Some(USER),
        headers: headers
            .iter()
            .map(|(k, v)| (k.to_string(), vec![v.to_string()]))
            .collect(),
        raw_body: body.to_vec(),
    }
}

#[test]
fn a_token_members_call_reaches_the_remote_once_rewritten_and_answers_with_its_body() {
    let hub = hub(false, "context=edit");
    let reply = handle(
        route(&hub.routes, ADMIT_ROUTE),
        &admit_call(RestMethod::Get, "settings/general", b""),
    )
    .unwrap();
    assert_eq!(reply.status, 200);
    assert_eq!(
        json(&reply.body),
        serde_json::json!({ "title": "Member blog", "timezone": "UTC" })
    );
    // The front passes the answer through: the decision says so.
    assert_eq!(
        header(&reply, "X-SS-Admit"),
        [r#"{"kind":"token","site":12}"#]
    );
    assert_eq!(header(&reply, "X-WP-Total"), ["1"]);
    assert!(header(&reply, "Set-Cookie").is_empty());

    let seen = hub.remote.seen.borrow();
    assert_eq!(seen.len(), 1, "the remote was called once");
    let (call, token) = &seen[0];
    assert_eq!(call.method, "GET");
    assert_eq!(call.path, "settings/general");
    assert_eq!(call.query, "context=edit");
    assert_eq!(token, MEMBER_TOKEN.as_bytes());
    let mut names: Vec<&str> = call.headers.iter().map(|(n, _)| n.as_str()).collect();
    names.sort_unstable();
    assert_eq!(names, ["Accept", "Content-Type", "X-SS-Admin-Base"]);
    assert!(
        call.headers.contains(&(
            "X-SS-Admin-Base".into(),
            "https://admin.example/wp-admin/sites/12/".into()
        )),
        "{:?}",
        call.headers
    );
    // The token never comes back.
    assert!(!format!("{reply:?}").contains(MEMBER_TOKEN));
}

#[test]
fn a_query_routes_rest_route_stays_at_the_hub() {
    let hub = hub(
        false,
        "rest_route=%2Fss-admin-api%2Fv1%2Fsites%2F12%2Fsettings%2Fgeneral&context=edit",
    );
    let reply = handle(
        route(&hub.routes, ADMIT_ROUTE),
        &admit_call(RestMethod::Get, "settings/general", b""),
    )
    .unwrap();
    assert_eq!(reply.status, 200);
    let seen = hub.remote.seen.borrow();
    assert_eq!(seen.len(), 1);
    assert_eq!(seen[0].0.query, "context=edit");
}

#[test]
fn a_write_goes_with_its_body() {
    let hub = hub(false, "");
    let reply = handle(
        route(&hub.routes, ADMIT_ROUTE),
        &admit_call(RestMethod::Post, "settings/general", br#"{"title":"New"}"#),
    )
    .unwrap();
    assert_eq!(reply.status, 200);
    let seen = hub.remote.seen.borrow();
    assert_eq!(seen[0].0.method, "POST");
    assert_eq!(seen[0].0.body, br#"{"title":"New"}"#);
}

#[test]
fn a_read_only_grant_refuses_a_write_and_the_remote_is_never_called() {
    let hub = hub(true, "");
    let e = handle(
        route(&hub.routes, ADMIT_ROUTE),
        &admit_call(RestMethod::Post, "settings/general", br#"{"title":"New"}"#),
    )
    .unwrap_err();
    assert_eq!(code(e), ("ss_admin_read_only".into(), 403));
    assert!(hub.remote.seen.borrow().is_empty(), "the remote was called");
    // A read still goes.
    let reply = handle(
        route(&hub.routes, ADMIT_ROUTE),
        &admit_call(RestMethod::Get, "settings/general", b""),
    )
    .unwrap();
    assert_eq!(reply.status, 200);
    assert_eq!(hub.remote.seen.borrow().len(), 1);
}

// ---- an API token's scopes across the member boundary ----

fn scope(routes: &[&str], access: TokenAccess, blogs: BlogScope) -> TokenScope {
    TokenScope::new(
        routes.iter().map(|r| (*r).to_owned()).collect(),
        access,
        blogs,
    )
    .unwrap()
}

fn admit(hub: &Hub, method: RestMethod, rest: &str) -> Result<AdminReply, AdminError> {
    handle(
        route(&hub.routes, ADMIT_ROUTE),
        &admit_call(method, rest, b""),
    )
}

/// The review's case: a token scoped to blogs 1 and 5 reached member 12 on every route. Its scopes name the site.
#[test]
fn a_token_reaches_a_member_only_when_its_scopes_name_the_site() {
    for connection in [token(), db(Access::ReadWrite)] {
        let elsewhere = hub_with(Setup {
            connection: connection.clone(),
            scopes: Some(vec![scope(
                &["ss-admin-api/*"],
                TokenAccess::Write,
                BlogScope::Only(vec![1, 5]),
            )]),
            ..Setup::default()
        });
        for rest in ["settings/general", "plugins/anything"] {
            let e = admit(&elsewhere, RestMethod::Get, rest).unwrap_err();
            assert_eq!(code(e), ("ss_admin_token_scope".into(), 403), "{rest}");
        }
        assert!(elsewhere.remote.seen.borrow().is_empty());
        assert_eq!(elsewhere.world.signer.0.get(), 0, "nothing was signed");

        // Listed by `sites` (its blogs name 12), so callable.
        let here = hub_with(Setup {
            connection,
            scopes: Some(vec![scope(
                &["ss-admin-api/settings-*"],
                TokenAccess::Read,
                BlogScope::Only(vec![12]),
            )]),
            ..Setup::default()
        });
        let reply = admit(&here, RestMethod::Get, "settings/general").unwrap();
        assert!(matches!(reply.status, 200 | 204), "{reply:?}");
        // Not a route or an access its scopes lack.
        for (method, rest) in [
            (RestMethod::Get, "users"),
            (RestMethod::Post, "settings/general"),
        ] {
            let e = admit(&here, method, rest).unwrap_err();
            assert_eq!(code(e), ("ss_admin_token_scope".into(), 403), "{rest}");
        }
    }
}

#[test]
fn a_database_members_assertion_carries_the_scopes_that_reach_it() {
    let scopes = vec![
        scope(
            &["ss-admin-api/settings-*"],
            TokenAccess::Write,
            BlogScope::Only(vec![12]),
        ),
        scope(
            &["ss-admin-api/users-*"],
            TokenAccess::Read,
            BlogScope::Only(vec![3]),
        ),
        scope(&["ss-admin-api/router"], TokenAccess::Read, BlogScope::All),
    ];
    let hub = hub_with(Setup {
        connection: db(Access::ReadWrite),
        scopes: Some(scopes),
        ..Setup::default()
    });
    // A route the hub does not know is the member's to hold to the scopes.
    for rest in ["settings/general", "plugins/anything"] {
        let reply = admit(&hub, RestMethod::Get, rest).unwrap();
        assert_eq!(reply.status, 204, "{rest}");
        assert_eq!(
            hub.world.signer.1.borrow().as_deref(),
            Some(
                &[
                    scope(
                        &["ss-admin-api/settings-*"],
                        TokenAccess::Write,
                        BlogScope::All
                    ),
                    scope(&["ss-admin-api/router"], TokenAccess::Read, BlogScope::All),
                ][..]
            ),
            "{rest}"
        );
    }
    // Without a token, the assertion carries none.
    let hub = hub_with(Setup {
        connection: db(Access::ReadWrite),
        ..Setup::default()
    });
    assert_eq!(admit(&hub, RestMethod::Get, "users").unwrap().status, 204);
    assert_eq!(hub.world.signer.0.get(), 1);
    assert_eq!(*hub.world.signer.1.borrow(), None);
}

#[test]
fn a_token_member_is_reached_by_a_token_only_on_a_route_the_hub_knows() {
    let hub = hub_with(Setup {
        scopes: Some(vec![scope(&["*"], TokenAccess::Write, BlogScope::All)]),
        ..Setup::default()
    });
    let e = admit(&hub, RestMethod::Get, "plugins/anything").unwrap_err();
    assert_eq!(code(e), ("ss_admin_token_scope".into(), 403));
    assert!(hub.remote.seen.borrow().is_empty());
    assert_eq!(
        admit(&hub, RestMethod::Get, "settings/general")
            .unwrap()
            .status,
        200
    );
    // Without a token the remote's own routes decide.
    let hub = hub_with(Setup::default());
    assert_eq!(
        admit(&hub, RestMethod::Get, "plugins/anything")
            .unwrap()
            .status,
        200
    );
}

/// A token network's blog through the hub's `adminRoot`: `sites/12/sites/5/…` is held to the scopes with the member
/// as the blog, and the route after the network blog's part.
#[test]
fn a_token_networks_blog_is_held_to_the_route_after_its_blog() {
    let hub = hub_with(Setup {
        blog: Some(5),
        scopes: Some(vec![scope(
            &["ss-admin-api/settings-*"],
            TokenAccess::Read,
            BlogScope::Only(vec![12]),
        )]),
        ..Setup::default()
    });
    let reply = admit(&hub, RestMethod::Get, "sites/5/settings/general").unwrap();
    assert_eq!(reply.status, 200);
    assert_eq!(
        hub.remote.seen.borrow()[0].0.path,
        "sites/5/settings/general"
    );
    let e = admit(&hub, RestMethod::Get, "sites/5/users").unwrap_err();
    assert_eq!(code(e), ("ss_admin_token_scope".into(), 403));
}

// ---- the tokens routes ----

const OWNER: u64 = 7;
const OTHER: u64 = 8;
const SUPER: u64 = 1;
const TOKEN_ID: &str = "0b8f2f0e-6c1d-4b1e-9a51-6f7e8d9c0a1b";

/// An in-memory `ApiTokens`: every secret it issues is `sst_secret-{n}`.
#[derive(Default)]
struct Tokens {
    held: RefCell<Vec<ApiToken>>,
    revoked: RefCell<Vec<String>>,
}

impl ApiTokens for Tokens {
    fn issue(
        &self,
        user: UserId,
        name: &str,
        scopes: &[TokenScope],
        expires: Option<i64>,
    ) -> Result<IssuedToken, TokenError> {
        let n = self.held.borrow().len();
        let token = ApiToken {
            id: TokenId::new(if n == 0 {
                TOKEN_ID.to_string()
            } else {
                format!("{n:08}-0000-4000-8000-000000000000")
            }),
            user,
            name: name.into(),
            scopes: scopes.to_vec(),
            created: 1_000,
            expires,
            last_used: None,
        };
        self.held.borrow_mut().push(token.clone());
        Ok(IssuedToken {
            secret: TokenSecret::new(format!("sst_secret-{n}")),
            token,
        })
    }
    fn verify(&self, _: &str) -> Result<VerifiedToken, TokenRejected> {
        unimplemented!()
    }
    fn revoke(&self, id: &TokenId) -> Result<bool, TokenError> {
        let before = self.held.borrow().len();
        self.held.borrow_mut().retain(|t| &t.id != id);
        self.revoked.borrow_mut().push(id.as_str().to_string());
        Ok(self.held.borrow().len() < before)
    }
    fn list(&self, user: UserId) -> Result<Vec<ApiToken>, TokenError> {
        Ok(self
            .held
            .borrow()
            .iter()
            .filter(|t| t.user == user)
            .cloned()
            .collect())
    }
}

/// The installation's clock, Unix seconds.
const NOW: i64 = 1_500_000_000;

struct Installation {
    routes: Vec<AdminRoute>,
    tokens: Rc<Tokens>,
}

fn installation(bound: bool, token_request: bool) -> Installation {
    let tokens = Rc::new(Tokens::default());
    let ports = TokensPorts {
        tokens: bound.then(|| tokens.clone() as Rc<dyn ApiTokens>),
        is_super_admin: Rc::new(|user| user == SUPER),
        token_request: Rc::new(move || token_request),
        now: Rc::new(|| NOW),
    };
    Installation {
        routes: routes_of(tokens_registrar(ports)),
        tokens,
    }
}

impl Installation {
    fn call(
        &self,
        name: &str,
        user: u64,
        params: &[(&str, &str)],
        body: Value,
    ) -> Result<AdminReply, AdminError> {
        let route = route(&self.routes, name);
        handle(
            route,
            &AdminCall {
                route: RouteName::new(name).unwrap(),
                method: route.methods[0],
                path_params: params
                    .iter()
                    .map(|(k, v)| (k.to_string(), Value::from(*v)))
                    .collect(),
                query: BTreeMap::new(),
                body,
                user: Some(user),
                headers: BTreeMap::new(),
                raw_body: Vec::new(),
            },
        )
    }

    fn create(&self, user: u64) -> AdminReply {
        self.call("ss-admin-api/tokens-create", user, &[], new_token())
            .unwrap()
    }
}

fn new_token() -> Value {
    Value::map([
        ("name", Value::from("Hub")),
        (
            "scopes",
            Value::List(vec![Value::map([
                (
                    "routes",
                    Value::List(vec![Value::from("ss-admin-api/settings-*")]),
                ),
                ("access", Value::from("read")),
                ("blogs", Value::List(vec![Value::Int(2)])),
            ])]),
        ),
        ("expires", Value::Int(2_000_000_000)),
    ])
}

#[test]
fn the_tokens_routes_match_the_table() {
    let i = installation(true, false);
    let table = [
        ("ss-admin-api/tokens", "/tokens", RestMethod::Get),
        ("ss-admin-api/tokens-create", "/tokens", RestMethod::Post),
        (
            "ss-admin-api/token-delete",
            "/tokens/(?P<id>[0-9a-f-]{36})",
            RestMethod::Delete,
        ),
    ];
    assert_eq!(i.routes.len(), table.len());
    for (name, pattern, method) in table {
        let r = route(&i.routes, name);
        assert_eq!(r.route, pattern);
        assert_eq!(r.methods, [method]);
    }
}

#[test]
fn creating_a_token_answers_its_secret_once_and_listing_never_shows_it() {
    let i = installation(true, false);
    let reply = i.create(OWNER);
    assert_eq!(reply.status, 201);
    let body = json(&reply.body);
    assert_eq!(body["token"], "sst_secret-0");
    assert_eq!(body["id"], TOKEN_ID);
    assert_eq!(body["name"], "Hub");
    assert_eq!(
        body["scopes"],
        serde_json::json!([{ "routes": ["ss-admin-api/settings-*"], "access": "read", "blogs": [2] }])
    );
    assert_eq!(body["expires"], 2_000_000_000);
    assert_eq!(body["created"], 1_000);
    assert_eq!(body["lastUsed"], serde_json::Value::Null);
    // The port issued it for the caller.
    assert_eq!(i.tokens.held.borrow()[0].user, UserId(OWNER as i64));

    let listed = i
        .call("ss-admin-api/tokens", OWNER, &[], Value::Null)
        .unwrap();
    assert_eq!(listed.status, 200);
    let listed = json(&listed.body);
    assert_eq!(listed.as_array().unwrap().len(), 1);
    assert_eq!(listed[0]["id"], TOKEN_ID);
    assert!(listed[0].get("token").is_none());
    assert!(!listed.to_string().contains("sst_secret-0"));
    // Another user's list is their own.
    let others = i
        .call("ss-admin-api/tokens", OTHER, &[], Value::Null)
        .unwrap();
    assert_eq!(json(&others.body), serde_json::json!([]));
}

#[test]
fn a_token_needs_a_name_and_well_formed_scopes() {
    let i = installation(true, false);
    let without = |key: &str| {
        let Value::Map(mut map) = new_token() else {
            unreachable!()
        };
        map.shift_remove(key);
        Value::Map(map)
    };
    for body in [
        without("name"),
        without("scopes"),
        Value::map([
            ("name", Value::from("Hub")),
            ("scopes", Value::List(Vec::new())),
        ]),
        Value::map([
            ("name", Value::from("Hub")),
            (
                "scopes",
                Value::List(vec![Value::map([
                    ("routes", Value::List(vec![Value::from("ss-admin-api/*/x")])),
                    ("access", Value::from("read")),
                    ("blogs", Value::from("all")),
                ])]),
            ),
        ]),
        Value::map([
            ("name", Value::from("Hub")),
            (
                "scopes",
                Value::List(vec![Value::map([
                    ("routes", Value::List(vec![Value::from("ss-admin-api/*")])),
                    ("access", Value::from("admin")),
                    ("blogs", Value::from("all")),
                ])]),
            ),
        ]),
    ] {
        let e = i
            .call("ss-admin-api/tokens-create", OWNER, &[], body)
            .unwrap_err();
        assert_eq!(code(e).1, 400);
    }
    assert!(i.tokens.held.borrow().is_empty());
    // `expires` may be left out, and `blogs: "all"` reaches every blog.
    let reply = i
        .call(
            "ss-admin-api/tokens-create",
            OWNER,
            &[],
            Value::map([
                ("name", Value::from("Hub")),
                (
                    "scopes",
                    Value::List(vec![Value::map([
                        ("routes", Value::List(vec![Value::from("ss-admin-api/*")])),
                        ("access", Value::from("write")),
                        ("blogs", Value::from("all")),
                    ])]),
                ),
            ]),
        )
        .unwrap();
    assert_eq!(reply.status, 201);
    assert_eq!(json(&reply.body)["expires"], serde_json::Value::Null);
    assert_eq!(json(&reply.body)["scopes"][0]["blogs"], "all");
}

#[test]
fn a_token_cannot_expire_now_or_in_the_past() {
    let i = installation(true, false);
    let expiring = |expires: i64| {
        let Value::Map(mut map) = new_token() else {
            unreachable!()
        };
        map.insert("expires".into(), Value::Int(expires));
        Value::Map(map)
    };
    for expires in [1, NOW - 1, NOW] {
        let e = i
            .call("ss-admin-api/tokens-create", OWNER, &[], expiring(expires))
            .unwrap_err();
        assert_eq!(code(e), ("rest_invalid_param".to_owned(), 400), "{expires}");
    }
    assert!(i.tokens.held.borrow().is_empty(), "nothing was issued");
    let reply = i
        .call("ss-admin-api/tokens-create", OWNER, &[], expiring(NOW + 1))
        .unwrap();
    assert_eq!(reply.status, 201);
}

#[test]
fn the_owner_or_a_super_admin_revokes_a_token_and_nobody_else() {
    let i = installation(true, false);
    i.create(OWNER);
    let e = i
        .call(
            "ss-admin-api/token-delete",
            OTHER,
            &[("id", TOKEN_ID)],
            Value::Null,
        )
        .unwrap_err();
    assert_eq!(code(e), ("rest_forbidden".into(), 403));
    assert!(i.tokens.revoked.borrow().is_empty(), "revoked for another");

    let reply = i
        .call(
            "ss-admin-api/token-delete",
            OWNER,
            &[("id", TOKEN_ID)],
            Value::Null,
        )
        .unwrap();
    assert_eq!(
        json(&reply.body),
        serde_json::json!({ "deleted": true, "id": TOKEN_ID })
    );

    i.create(OWNER);
    let reply = i
        .call(
            "ss-admin-api/token-delete",
            SUPER,
            &[("id", TOKEN_ID)],
            Value::Null,
        )
        .unwrap();
    assert_eq!(reply.status, 200);
    // Gone: a super admin gets 404.
    let e = i
        .call(
            "ss-admin-api/token-delete",
            SUPER,
            &[("id", TOKEN_ID)],
            Value::Null,
        )
        .unwrap_err();
    assert_eq!(code(e), ("ss_admin_token_not_found".into(), 404));
}

#[test]
fn without_api_tokens_every_route_answers_501_for_tokens() {
    let i = installation(false, false);
    for (name, params) in [
        ("ss-admin-api/tokens", vec![]),
        ("ss-admin-api/tokens-create", vec![]),
        ("ss-admin-api/token-delete", vec![("id", TOKEN_ID)]),
    ] {
        let reply = i.call(name, OWNER, &params, new_token()).unwrap();
        assert_eq!(reply.status, 501, "{name}");
        let body = json(&reply.body);
        assert_eq!(body["code"], "ss_admin_unavailable");
        assert_eq!(body["data"]["area"], "tokens");
    }
}

#[test]
fn signed_out_callers_and_token_requests_manage_no_tokens() {
    let i = installation(true, false);
    let e = i
        .call("ss-admin-api/tokens", 0, &[], Value::Null)
        .unwrap_err();
    assert_eq!(code(e), ("rest_not_logged_in".into(), 401));
    // A token cannot mint a wider one.
    let i = installation(true, true);
    for (name, params) in [
        ("ss-admin-api/tokens", vec![]),
        ("ss-admin-api/tokens-create", vec![]),
        ("ss-admin-api/token-delete", vec![("id", TOKEN_ID)]),
    ] {
        let e = i.call(name, OWNER, &params, new_token()).unwrap_err();
        assert_eq!(code(e), ("ss_admin_token_scope".into(), 403), "{name}");
    }
    assert!(i.tokens.held.borrow().is_empty());
}

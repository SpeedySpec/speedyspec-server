//! The hub worker's side of the front's admit: `sites/{site}/…` admits only a request carrying the front's proof,
//! `members/{member}/launch` reveals a connection only to it, and a worker no front started answers 404 with
//! `members` unavailable (R8).
//!
//! Requests are HTTP requests decoded as the REST transport decodes them (so `X-HTTP-Method-Override` and the route's
//! case-insensitive match are WordPress's), answered by the admin API's native routes. The repositories run over a
//! `NativeWpdb` on in-memory SQLite. PHP boots once per process, so this file has its own `main()`
//! (`harness = false`).

use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap};
use std::path::Path;
use std::process::ExitCode;
use std::rc::Rc;
use std::time::{SystemTime, UNIX_EPOCH};

use speedyspec_admin_members::HmacAssertionSigner;
use speedyspec_admin_members_contracts::{
    Access, AssertedAccess, AssertionClaims, AssertionSigner, CONNECTION_SECRETS, Connection,
    ConnectionSecrets, DatabaseConnection, InstallationId, Link, MEMBER_LINKS, MEMBER_REGISTRY,
    MemberId, MemberLinks, MemberRegistry, NewMember, SecretRef,
};
use speedyspec_admin_members_sql::BlogSequence;
use speedyspec_admin_php::{AdminArea, MembersDatabase, MembersServices, SecretsApiSource};
use speedyspec_admin_rest::AdminRestRoutes;
use speedyspec_container::Container;
use speedyspec_data::EngineConfig;
use speedyspec_data_query::EngineRegistry;
use speedyspec_data_sqlite::SqliteEngineFactory;
use speedyspec_hooks::Value;
use speedyspec_hooks_memory::MemoryHooks;
use speedyspec_http::{Message, Method, ServerRequestFactory, StreamFactory};
use speedyspec_http_message::MessageFactory;
use speedyspec_jws::{FRONT_PROOF_CONTEXT, Hs256};
use speedyspec_operation_contracts::{Caller, Identity};
use speedyspec_php::{BootOptions, NativeArea, Php};
use speedyspec_rest::NativeRoutes;
use speedyspec_rest_contracts::RestResponse;
use speedyspec_secrets::{
    CurrentScope, LocalKeyring, MasterKeySource, MemorySecretStorage, SecretsApi, SystemClock,
};
use speedyspec_secrets_contracts::SecretsError;
use speedyspec_secrets_sodium::SodiumCipher;
use speedyspec_wp_db::{MemoryWpdbHost, MemoryWpdbState, NativeWpdb, WpDbConfig, WpDbParts};
use speedyspec_wp_db_contracts::WpValue;
use speedyspec_wp_hooks::{IgnoreDeprecations, WpHookApi};
use speedyspec_wp_hooks_memory::MemoryHookStore;
use speedyspec_wp_hooks_php::WpHooksArea;
use speedyspec_wp_options_contracts::{NetworkOptions, OptionsError};
use speedyspec_wp_sites_contracts::{MySites, UserSite, keys::MY_SITES};
use speedyspec_wp_users_contracts::UserId;

const HUB: &str = "00000000-0000-4000-8000-0000000000aa";
/// The front key this worker was given.
const FRONT_KEY: [u8; 32] = [0x5a; 32];
/// Another key: a forged proof.
const OTHER_KEY: [u8; 32] = [0x6b; 32];
/// A test master key (32 bytes, base64).
const SECRETS_KEY: &str = "AAECAwQFBgcICQoLDA0ODxAREhMUFRYXGBkaGxwdHh8=";
const PASSWORD: &str = "member-db-password-1";
/// The hub's own blog.
const HUB_BLOG: u64 = 1;

/// The hub's one blog, which every user is on.
struct HubSites;

impl MySites for HubSites {
    fn blogs_of_user(&self, _: UserId) -> Vec<UserSite> {
        self.site(HUB_BLOG).into_iter().collect()
    }

    fn site(&self, id: u64) -> Option<UserSite> {
        (id == HUB_BLOG).then(|| UserSite {
            id,
            name: "Hub".into(),
        })
    }

    fn home_url(&self, _: u64) -> String {
        "https://hub.test/".into()
    }

    fn rest_url(&self, _: u64) -> String {
        "https://hub.test/wp-json/".into()
    }

    fn switch_to(&self, _: u64) {}

    fn restore(&self) {}
}

fn env(pairs: &[(&str, &str)]) -> Vec<(String, String)> {
    pairs
        .iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect()
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs() as i64
}

fn proof(key: &[u8], iat: i64) -> String {
    Hs256::derive(key, FRONT_PROOF_CONTEXT).sign(&serde_json::json!({ "iat": iat, "jti": "t" }))
}

/// Network 1, blog 1, a single site.
struct SingleSite;

impl CurrentScope for SingleSite {
    fn current(&self) -> Result<(u64, u64), SecretsError> {
        Ok((1, 1))
    }

    fn is_multisite(&self) -> Result<bool, SecretsError> {
        Ok(false)
    }
}

/// Network options as a map.
#[derive(Default)]
struct MapOptions(RefCell<HashMap<String, WpValue>>);

impl NetworkOptions for MapOptions {
    fn get_network_option(
        &self,
        _: Option<u64>,
        name: &str,
        default: Option<WpValue>,
    ) -> Result<WpValue, OptionsError> {
        Ok(self
            .0
            .borrow()
            .get(name)
            .cloned()
            .unwrap_or_else(|| default.unwrap_or(WpValue::Bool(false))))
    }

    fn add_network_option(
        &self,
        id: Option<u64>,
        name: &str,
        value: WpValue,
    ) -> Result<bool, OptionsError> {
        if self.0.borrow().contains_key(name) {
            return Ok(false);
        }
        self.update_network_option(id, name, value)
    }

    fn update_network_option(
        &self,
        _: Option<u64>,
        name: &str,
        value: WpValue,
    ) -> Result<bool, OptionsError> {
        self.0.borrow_mut().insert(name.to_string(), value);
        Ok(true)
    }

    fn delete_network_option(&self, _: Option<u64>, name: &str) -> Result<bool, OptionsError> {
        Ok(self.0.borrow_mut().remove(name).is_some())
    }
}

fn hooks() -> Rc<WpHookApi> {
    Rc::new(WpHookApi::new(
        Rc::new(MemoryHookStore::new()),
        Rc::new(IgnoreDeprecations),
    ))
}

fn wpdb() -> Rc<NativeWpdb> {
    let registry = EngineRegistry::new();
    registry.register_factory(Rc::new(SqliteEngineFactory));
    registry
        .configure(EngineConfig {
            name: "default".into(),
            url: "sqlite://:memory:".into(),
            options: BTreeMap::from([("database".into(), "speedyspec_test".into())]),
        })
        .unwrap();
    let db = Rc::new(NativeWpdb::new(WpDbParts {
        store: registry.sql("default").unwrap(),
        hooks: hooks(),
        state: Rc::new(MemoryWpdbState::new()),
        host: Rc::new(MemoryWpdbHost::new()),
        config: WpDbConfig {
            user: String::new(),
            password: String::new(),
            name: "speedyspec_test".into(),
            host: "localhost".into(),
            charset: Some("utf8mb4".into()),
            collate: None,
            table_prefix: "wp_".into(),
        },
    }));
    db.db_connect(true).unwrap();
    db.set_prefix("wp_", true).unwrap();
    db
}

fn secrets() -> SecretsApiSource {
    let storage = Rc::new(MemorySecretStorage::new());
    let cipher = Rc::new(SodiumCipher::new());
    let keys = MasterKeySource::new(cipher.clone())
        .resolve(
            &|name: &str| (name == "SPEEDYSPEC_SECRETS_KEY").then(|| SECRETS_KEY.to_owned()),
            Path::new(""),
        )
        .unwrap();
    let keyring = Rc::new(LocalKeyring::new(keys, cipher.clone(), cipher.clone()));
    let hooks = hooks();
    Rc::new(move || {
        Ok(SecretsApi::new(
            storage.clone(),
            keyring.clone(),
            cipher.clone(),
            hooks.clone(),
            Rc::new(SystemClock),
        ))
    })
}

fn services() -> MembersServices {
    MembersServices {
        database: Some(MembersDatabase {
            wpdb: wpdb(),
            network_options: Rc::new(MapOptions::default()),
            engine: BlogSequence::Sqlite,
        }),
        secrets: secrets(),
        scope: Rc::new(SingleSite),
    }
}

struct Nobody;

impl Identity for Nobody {
    fn can(&self, _: Option<u64>, _: &str, _: &[speedyspec_operation_contracts::Value]) -> bool {
        false
    }
}

/// The hub's worker: its area, and the members the cases use.
struct Hub {
    container: Rc<Container>,
    area: AdminArea,
    /// A read-write member.
    read_write: (MemberId, InstallationId),
    /// A read-only member user 1 is linked on.
    read_only: (MemberId, InstallationId),
}

fn member(n: u8, access: Access) -> NewMember {
    NewMember {
        installation: InstallationId::parse(&format!("00000000-0000-4000-8000-0000000000{n:02x}"))
            .unwrap(),
        name: format!("Member {n}"),
        home: format!("https://m{n}.example.test"),
        site_url: format!("https://m{n}.example.test"),
        network: None,
        connection: Connection::Database(DatabaseConnection {
            host: "db.internal".into(),
            database: format!("m{n}"),
            user: "hub".into(),
            table_prefix: "wp_".into(),
            charset: None,
            collate: None,
            access,
        }),
    }
}

/// A request to the hub: its params (`$_SERVER`), headers and user.
struct Request<'a> {
    method: Method,
    path: &'a str,
    headers: &'a [(&'a str, &'a str)],
    params: Vec<(&'static str, String)>,
    user: Option<u64>,
}

impl<'a> Request<'a> {
    fn new(method: Method, path: &'a str) -> Self {
        Request {
            method,
            path,
            headers: &[],
            params: Vec::new(),
            user: None,
        }
    }

    /// The front's admit params, with a proof under `key` issued at `iat`.
    fn admitting(mut self, key: &[u8], iat: i64) -> Self {
        self.params.push(("SPEEDYSPEC_ADMIT", "1".into()));
        self.proven(key, iat)
    }

    fn proven(mut self, key: &[u8], iat: i64) -> Self {
        self.params
            .push(("SPEEDYSPEC_FRONT_PROOF", proof(key, iat)));
        self
    }

    fn signed_in(mut self, user: u64) -> Self {
        self.user = Some(user);
        self
    }
}

/// The params the front sets, all of them unset first.
const FRONT_PARAMS: [&str; 3] = [
    "SPEEDYSPEC_ADMIT",
    "SPEEDYSPEC_FRONT_PROOF",
    "SPEEDYSPEC_MEMBER_BLOG",
];

fn run(php: &Php, code: &str) -> Result<Value, String> {
    php.eval("case", code).map_err(|e| e.to_string())
}

/// `request` answered by `area`'s admin routes in a fresh PHP request.
fn send(php: &Php, area: &AdminArea, request: &Request<'_>) -> Result<RestResponse, String> {
    send_with(php, area, request, None)
}

/// [`send`], with a JSON body when `json` is given.
fn send_with(
    php: &Php,
    area: &AdminArea,
    request: &Request<'_>,
    json: Option<&str>,
) -> Result<RestResponse, String> {
    php.restart_request().map_err(|e| e.to_string())?;
    run(
        php,
        "if (!function_exists('is_super_admin')) { function is_super_admin($u) { return 1 === (int) $u; } }
         if (!function_exists('get_userdata')) { function get_userdata($id) {
             if (!in_array((int) $id, array(1, 2), true)) { return false; }
             $u = new stdClass; $u->user_login = 'user' . $id; $u->user_email = 'user' . $id . '@hub.test';
             $u->display_name = 'User ' . $id; return $u; } }",
    )?;
    for name in FRONT_PARAMS {
        run(php, &format!("unset($_SERVER['{name}']);"))?;
    }
    for (name, value) in &request.params {
        run(php, &format!("$_SERVER['{name}'] = '{value}';"))?;
    }
    NativeArea::request_start(area);
    let mut http = MessageFactory
        .create_server_request(
            request.method.clone(),
            &format!("http://hub.test{}", request.path),
            vec![],
        )
        .map_err(|e| format!("{e:?}"))?;
    for (name, value) in request.headers {
        http = http
            .with_header(name, vec![(*value).to_string()])
            .map_err(|e| format!("{e:?}"))?;
    }
    if json.is_some() {
        http = http
            .with_header("Content-Type", vec!["application/json".into()])
            .map_err(|e| format!("{e:?}"))?;
    }
    http = http.with_body(MessageFactory.create_stream(json.unwrap_or("").as_bytes()));
    let rest = speedyspec_rest::decode::rest_request(&http).ok_or("not a REST request")?;
    let caller = Caller::new(request.user, "rest", Rc::new(Nobody));
    let answer =
        AdminRestRoutes::new(area.routes(), true).answer(&Rc::new(RefCell::new(rest)), &caller);
    area.request_end();
    answer.ok_or_else(|| "no admin route answered".to_string())
}

fn check(ok: bool, why: impl FnOnce() -> String) -> Result<(), String> {
    if ok { Ok(()) } else { Err(why()) }
}

fn code(response: &RestResponse) -> String {
    match response.data.get("code") {
        Some(speedyspec_operation_contracts::Value::String(code)) => code.clone(),
        other => format!("{other:?}"),
    }
}

/// `response` is WordPress's 404 `rest_no_route`, saying nothing of members.
fn no_route(response: &RestResponse) -> Result<(), String> {
    check(
        response.status == 404
            && code(response) == "rest_no_route"
            && response.data.get("unavailable").is_none()
            && !response.headers.contains_key("X-SS-Admit"),
        || format!("not a plain rest_no_route: {response:?}"),
    )
}

/// The `X-SS-Admit` decision of a 204.
fn decision(response: &RestResponse) -> Result<serde_json::Value, String> {
    check(response.status == 204, || {
        format!("not admitted: {response:?}")
    })?;
    let header = response
        .headers
        .get("X-SS-Admit")
        .ok_or_else(|| format!("no X-SS-Admit: {response:?}"))?;
    serde_json::from_str(header).map_err(|e| format!("{e}: {header}"))
}

type Case = fn(&Php, &Hub) -> Result<(), String>;

const CASES: &[(&str, Case)] = &[
    ("no_proof_is_no_route_in_any_case", case_no_proof),
    ("an_old_or_foreign_proof_is_no_route", case_bad_proof),
    ("a_proof_without_the_admit_mark_is_no_route", case_unmarked),
    ("an_id_outside_the_member_rule_is_no_route", case_bad_id),
    ("a_proven_signed_out_request_is_401", case_signed_out),
    (
        "a_super_admin_on_a_read_write_member_gets_an_assertion",
        case_admitted,
    ),
    (
        "a_method_override_to_get_is_admitted_as_a_read",
        case_override,
    ),
    ("a_hub_blog_cannot_address_a_blog", case_hub_blog_with_blog),
    ("launch_answers_only_the_front", case_launch),
    ("link_records_only_for_the_front", case_link),
    (
        "no_front_key_is_no_route_and_members_unavailable",
        case_no_front,
    ),
];

fn site_path(site: u64, sites: &str) -> String {
    format!("/wp-json/ss-admin-api/v1/{sites}/{site}/posts")
}

fn case_no_proof(php: &Php, hub: &Hub) -> Result<(), String> {
    let site = hub.read_write.0.get();
    for sites in ["sites", "SITES", "Sites"] {
        let path = site_path(site, sites);
        let mut request = Request::new(Method::Get, &path).signed_in(1);
        request.params.push(("SPEEDYSPEC_ADMIT", "1".into()));
        no_route(&send(php, &hub.area, &request)?).map_err(|e| format!("{sites}: {e}"))?;
    }
    Ok(())
}

fn case_bad_proof(php: &Php, hub: &Hub) -> Result<(), String> {
    let site = hub.read_write.0.get();
    for sites in ["sites", "SITES", "Sites"] {
        let path = site_path(site, sites);
        let forged = Request::new(Method::Get, &path)
            .signed_in(1)
            .admitting(&OTHER_KEY, now());
        no_route(&send(php, &hub.area, &forged)?).map_err(|e| format!("{sites} forged: {e}"))?;
        let old = Request::new(Method::Get, &path)
            .signed_in(1)
            .admitting(&FRONT_KEY, now() - 31);
        no_route(&send(php, &hub.area, &old)?).map_err(|e| format!("{sites} old: {e}"))?;
    }
    Ok(())
}

fn case_unmarked(php: &Php, hub: &Hub) -> Result<(), String> {
    let path = site_path(hub.read_write.0.get(), "sites");
    let request = Request::new(Method::Get, &path)
        .signed_in(1)
        .proven(&FRONT_KEY, now());
    no_route(&send(php, &hub.area, &request)?)
}

fn case_bad_id(php: &Php, hub: &Hub) -> Result<(), String> {
    // 21 digits: the route's pattern takes it, the member id rule does not.
    let path = "/wp-json/ss-admin-api/v1/sites/123456789012345678901/posts";
    let request = Request::new(Method::Get, path)
        .signed_in(1)
        .admitting(&FRONT_KEY, now());
    no_route(&send(php, &hub.area, &request)?)
}

fn case_signed_out(php: &Php, hub: &Hub) -> Result<(), String> {
    let path = site_path(hub.read_write.0.get(), "sites");
    let request = Request::new(Method::Get, &path).admitting(&FRONT_KEY, now());
    let response = send(php, &hub.area, &request)?;
    check(
        response.status == 401 && code(&response) == "rest_not_logged_in",
        || format!("{response:?}"),
    )
}

/// The claims of `token`, an assertion for `member` signed by the hub.
fn verify(member: &InstallationId, token: &str) -> Result<AssertionClaims, String> {
    HmacAssertionSigner::new(&FRONT_KEY, InstallationId::parse(HUB).unwrap())
        .verify(token, member, now())
        .map_err(|e| format!("the assertion does not verify: {e}"))
}

fn case_admitted(php: &Php, hub: &Hub) -> Result<(), String> {
    let (id, installation) = &hub.read_write;
    for sites in ["sites", "Sites"] {
        let path = site_path(id.get(), sites);
        let request = Request::new(Method::Post, &path)
            .signed_in(1)
            .admitting(&FRONT_KEY, now());
        let admit = decision(&send(php, &hub.area, &request)?)?;
        check(
            admit["kind"] == "database"
                && admit["installation"] == installation.as_str()
                && admit["revision"].as_u64().is_some(),
            || format!("{admit}"),
        )?;
        let claims = verify(installation, admit["assertion"].as_str().unwrap_or(""))?;
        check(
            claims.member == *id
                && claims.hub_user == 1
                && claims.access == AssertedAccess::ReadWrite,
            || format!("{claims:?}"),
        )?;
    }
    Ok(())
}

fn case_override(php: &Php, hub: &Hub) -> Result<(), String> {
    let (id, installation) = &hub.read_only;
    let path = site_path(id.get(), "sites");
    let mut overridden = Request::new(Method::Post, &path)
        .signed_in(1)
        .admitting(&FRONT_KEY, now());
    overridden.headers = &[("X-HTTP-Method-Override", "GET")];
    let admit = decision(&send(php, &hub.area, &overridden)?)?;
    let claims = verify(installation, admit["assertion"].as_str().unwrap_or(""))?;
    check(claims.access == AssertedAccess::ReadOnly, || {
        format!("{claims:?}")
    })?;
    // The same POST without the override is a write, which a read-only member refuses.
    let write = Request::new(Method::Post, &path)
        .signed_in(1)
        .admitting(&FRONT_KEY, now());
    let response = send(php, &hub.area, &write)?;
    check(
        response.status == 403 && code(&response) == "ss_admin_read_only",
        || format!("{response:?}"),
    )
}

fn case_hub_blog_with_blog(php: &Php, hub: &Hub) -> Result<(), String> {
    // Blog 1 is the hub's own (no member has id 1): admitted as a blog, which has no blogs of its own to address.
    let path = site_path(HUB_BLOG, "sites");
    let mut request = Request::new(Method::Get, &path)
        .signed_in(1)
        .admitting(&FRONT_KEY, now());
    let admit = decision(&send(php, &hub.area, &request)?)?;
    check(
        admit == serde_json::json!({"kind": "blog", "blog": HUB_BLOG}),
        || format!("{admit}"),
    )?;
    request.params.push(("SPEEDYSPEC_MEMBER_BLOG", "3".into()));
    let response = send(php, &hub.area, &request)?;
    check(
        response.status == 404 && code(&response) == "ss_admin_member_not_found",
        || format!("{response:?}"),
    )
}

fn case_launch(php: &Php, hub: &Hub) -> Result<(), String> {
    let (id, installation) = &hub.read_write;
    let path = format!("/wp-json/ss-admin-api/v1/members/{}/launch", id.get());
    for (request, what) in [
        (Request::new(Method::Get, &path), "no proof"),
        (
            Request::new(Method::Get, &path).proven(&OTHER_KEY, now()),
            "forged",
        ),
        (
            Request::new(Method::Get, &path).proven(&FRONT_KEY, now() - 31),
            "old",
        ),
        (
            Request::new(Method::Get, &path).signed_in(1),
            "a super admin",
        ),
    ] {
        let response = send(php, &hub.area, &request)?;
        no_route(&response).map_err(|e| format!("{what}: {e}"))?;
        check(!format!("{response:?}").contains(PASSWORD), || {
            format!("{what}: the password leaked")
        })?;
    }
    let response = send(
        php,
        &hub.area,
        &Request::new(Method::Get, &path).proven(&FRONT_KEY, now()),
    )?;
    let text = |key: &str| match response.data.get(key) {
        Some(speedyspec_operation_contracts::Value::String(s)) => s.clone(),
        other => format!("{other:?}"),
    };
    check(
        response.status == 200
            && text("password") == PASSWORD
            && text("installation") == installation.as_str()
            && !text("fingerprint").is_empty(),
        || {
            format!(
                "{} {:?}",
                response.status,
                response.data.get("installation")
            )
        },
    )
}

fn case_link(php: &Php, hub: &Hub) -> Result<(), String> {
    let (id, _) = &hub.read_write;
    let path = format!("/wp-json/ss-admin-api/v1/members/{}/links/2", id.get());
    let links: Rc<dyn MemberLinks> = hub.container.make_port(MEMBER_LINKS).unwrap();
    let put =
        |request: Request<'_>| send_with(php, &hub.area, &request, Some(r#"{"localUser":77}"#));
    no_route(&put(Request::new(Method::Put, &path).signed_in(1))?)?;
    check(links.get(2, *id).unwrap().is_none(), || {
        "linked without a proof".into()
    })?;
    let response = put(Request::new(Method::Put, &path).proven(&FRONT_KEY, now()))?;
    check(response.status == 204, || format!("{response:?}"))?;
    check(links.get(2, *id).unwrap() == Some(77), || {
        "the link was not recorded".into()
    })
}

fn case_no_front(php: &Php, hub: &Hub) -> Result<(), String> {
    let container = Rc::new(Container::new());
    let area = AdminArea::new(container, Rc::new(|_| Value::Null));
    area.serve_members(
        &env(&[
            ("SPEEDYSPEC_APP_ROLE", "admin-api"),
            ("SPEEDYSPEC_INSTALLATION_ID", HUB),
        ]),
        services(),
    )?;
    let path = site_path(hub.read_write.0.get(), "sites");
    // Even a proof that would verify under some key: this worker holds none.
    let request = Request::new(Method::Get, &path)
        .signed_in(1)
        .admitting(&FRONT_KEY, now());
    let response = send(php, &area, &request)?;
    let unavailable = format!("{:?}", response.data.get("unavailable"));
    check(
        response.status == 404
            && code(&response) == "rest_no_route"
            && unavailable.contains("members"),
        || format!("{response:?}"),
    )?;
    let launch = format!(
        "/wp-json/ss-admin-api/v1/members/{}/launch",
        hub.read_write.0.get()
    );
    let response = send(
        php,
        &area,
        &Request::new(Method::Get, &launch).proven(&FRONT_KEY, now()),
    )?;
    check(response.status == 404, || format!("{response:?}"))
}

/// A seeded member and its installation.
type Seeded = (MemberId, InstallationId);

/// The hub's members: a read-write one, and a read-only one user 1 is linked on.
fn seed(container: &Rc<Container>) -> Result<(Seeded, Seeded), String> {
    let registry: Rc<dyn MemberRegistry> = container.make_port(MEMBER_REGISTRY).unwrap();
    let secrets: Rc<dyn ConnectionSecrets> = container.make_port(CONNECTION_SECRETS).unwrap();
    let links: Rc<dyn MemberLinks> = container.make_port(MEMBER_LINKS).unwrap();
    let mut out = Vec::new();
    for (n, access) in [(1, Access::ReadWrite), (2, Access::ReadOnly)] {
        let new = member(n, access);
        let installation = new.installation;
        let id = registry.add(&new).map_err(|e| e.to_string())?;
        secrets
            .put(
                &SecretRef::db_password(&installation),
                PASSWORD.as_bytes(),
                1,
            )
            .map_err(|e| e.to_string())?;
        out.push((id, installation));
    }
    links
        .put(&Link {
            user: 1,
            member: out[1].0,
            local_user: 9,
        })
        .map_err(|e| e.to_string())?;
    Ok((out[0], out[1]))
}

fn main() -> ExitCode {
    let key = hex(&FRONT_KEY);
    let container = Rc::new(Container::new());
    let hooks = WpHooksArea::new(container.clone(), Rc::new(MemoryHookStore::new()));
    let area = AdminArea::new(container.clone(), Rc::new(|_| Value::Null));
    if let Err(err) = area.serve_members(
        &env(&[
            ("SPEEDYSPEC_APP_ROLE", "admin-api"),
            ("SPEEDYSPEC_INSTALLATION_ID", HUB),
            ("SPEEDYSPEC_FRONT_KEY", &key),
        ]),
        services(),
    ) {
        println!("FAILED: serve_members: {err}");
        return ExitCode::FAILURE;
    }
    let sites: Rc<dyn MySites> = Rc::new(HubSites);
    container.bind_port::<dyn MySites>(MY_SITES, move |_, _| Ok(sites.clone()));
    let areas: Vec<Rc<dyn NativeArea>> = vec![Rc::new(hooks), Rc::new(area.clone())];
    let php = match Php::boot(BootOptions {
        hooks: Rc::new(MemoryHooks::new()),
        preload: &[],
        areas,
    }) {
        Ok(php) => php,
        Err(err) => {
            println!("FAILED: boot: {err}");
            return ExitCode::FAILURE;
        }
    };
    let (read_write, read_only) = match seed(&container) {
        Ok(members) => members,
        Err(err) => {
            println!("FAILED: seed: {err}");
            return ExitCode::FAILURE;
        }
    };
    let hub = Hub {
        container,
        area,
        read_write,
        read_only,
    };
    let mut failed = 0;
    for (name, case) in CASES {
        match case(&php, &hub) {
            Ok(()) => println!("ok: {name}"),
            Err(why) => {
                failed += 1;
                println!("FAILED: {name}: {why}");
            }
        }
    }
    drop(php);
    if failed == 0 {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}

//! The hub worker's side of the front's admit: `sites/{site}/…` admits only a request carrying the front's proof,
//! `members/{member}/launch` reveals a connection only to it, and a worker no front started answers 404 with
//! `members` unavailable (R8). A request an API token authenticated is held to the token's scopes against the site
//! it goes to, and the assertion carries the scopes that reach the member.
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

use speedyspec_admin_members::{HmacAssertionSigner, ScopedAssertionSigner};
use speedyspec_admin_members_contracts::{
    Access, AssertedAccess, AssertionClaims, AssertionSigner, CONNECTION_SECRETS, Connection,
    ConnectionSecrets, DatabaseConnection, InstallationId, Link, MEMBER_LINKS, MEMBER_REGISTRY,
    MemberId, MemberLinks, MemberRegistry, NewMember, SecretRef,
};
use speedyspec_admin_members_sql::BlogSequence;
use speedyspec_admin_php::{AdminArea, MembersDatabase, MembersServices, request_token_scopes};
use speedyspec_admin_rest::AdminRestRoutes;
use speedyspec_container::{Container, Lifetime};
use speedyspec_data::EngineConfig;
use speedyspec_data_query::EngineRegistry;
use speedyspec_data_sqlite::SqliteEngineFactory;
use speedyspec_front_wire::{LinkBody, Purpose, launch_associated_data};
use speedyspec_hooks::Value;
use speedyspec_hooks_memory::MemoryHooks;
use speedyspec_http::{Message, Method, ServerRequestFactory, StreamFactory};
use speedyspec_http_message::MessageFactory;
use speedyspec_jws::{
    FRONT_PROOF_CONTEXT, Hs256, LAUNCH_SEAL_CONTEXT, Sealer, member_assertion_secret,
};
use speedyspec_operation_contracts::{Caller, Identity};
use speedyspec_php::{BootOptions, NativeArea, Php};
use speedyspec_php_front::{
    Admission, HubAnswer, mint_proof, read_admit_answer, read_launch_answer,
};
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
use speedyspec_wp_tokens_contracts::{
    API_TOKENS, ApiToken, ApiTokens, BlogScope, IssuedToken, TokenAccess, TokenError, TokenId,
    TokenRejected, TokenScope, VerifiedToken,
};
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

/// The hub's one blog, which every user is on. It records the blogs it is asked to enter and restore.
struct HubSites {
    log: Rc<RefCell<Vec<String>>>,
}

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

    fn switch_to(&self, id: u64) {
        self.log.borrow_mut().push(format!("switch_to({id})"));
    }

    fn restore(&self) {
        self.log.borrow_mut().push("restore()".into());
    }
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

/// A front proof under `key`, issued at `iat`, for `purpose` on `site` (and `user`, for a link).
fn proof(key: &[u8], iat: i64, purpose: &str, site: u64, user: Option<u64>) -> String {
    let mut claims =
        serde_json::json!({ "iat": iat, "jti": "t", "purpose": purpose, "site": site });
    if let Some(user) = user {
        claims["user"] = user.into();
    }
    Hs256::derive(key, FRONT_PROOF_CONTEXT).sign(&claims)
}

/// Network 1, blog 1, a single site.
type SecretsApiSource = Rc<dyn Fn() -> Result<SecretsApi, SecretsError>>;

/// The connection secrets over the Secrets API, in the network scope (the runtime binds its own adapter).
struct SecretsConnectionSecrets {
    api: SecretsApiSource,
    scope: Rc<dyn CurrentScope>,
}

impl SecretsConnectionSecrets {
    fn open(
        &self,
    ) -> Result<
        (SecretsApi, speedyspec_secrets_contracts::Scope),
        speedyspec_admin_members_contracts::MembersError,
    > {
        let api = (self.api)().map_err(secrets_error)?;
        let (network, _) = self.scope.current().map_err(secrets_error)?;
        Ok((
            api,
            speedyspec_secrets_contracts::Scope::Network { network },
        ))
    }
}

fn secrets_error(e: SecretsError) -> speedyspec_admin_members_contracts::MembersError {
    match e {
        SecretsError::Unavailable(_) => {
            speedyspec_admin_members_contracts::MembersError::Unavailable { area: "members" }
        }
        _ => speedyspec_admin_members_contracts::MembersError::Secrets(
            "the connection secret store failed",
        ),
    }
}

impl ConnectionSecrets for SecretsConnectionSecrets {
    fn put(
        &self,
        secret: &SecretRef,
        value: &[u8],
        actor: u64,
    ) -> Result<(), speedyspec_admin_members_contracts::MembersError> {
        let (api, scope) = self.open()?;
        api.set(&scope, secret.name(), value, actor)
            .map_err(secrets_error)
    }

    fn reveal(
        &self,
        secret: &SecretRef,
    ) -> Result<
        Option<speedyspec_secrets_contracts::Secret>,
        speedyspec_admin_members_contracts::MembersError,
    > {
        let (api, scope) = self.open()?;
        api.get(
            &scope,
            secret.name(),
            speedyspec_secrets_contracts::SecretVersion::Current,
        )
        .map_err(secrets_error)
    }

    fn delete(
        &self,
        secret: &SecretRef,
        actor: u64,
    ) -> Result<bool, speedyspec_admin_members_contracts::MembersError> {
        let (api, scope) = self.open()?;
        api.delete(&scope, secret.name(), actor)
            .map_err(secrets_error)
    }
}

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
        secrets: Rc::new(SecretsConnectionSecrets {
            api: secrets(),
            scope: Rc::new(SingleSite),
        }),
        multisite: Rc::new(|| SingleSite.is_multisite()),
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
    /// What the hub's `MySites` was asked to enter and restore.
    sites_log: Rc<RefCell<Vec<String>>>,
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

thread_local! {
    /// The hub's container, where a case binds the request's `ApiTokens`.
    static CONTAINER: RefCell<Option<Rc<Container>>> = const { RefCell::new(None) };
}

/// The hub's container (`area` is its area).
fn area_container(_area: &AdminArea) -> Rc<Container> {
    CONTAINER.with(|c| {
        c.borrow()
            .clone()
            .expect("the hub's container is set in main")
    })
}

/// The API token [`TokenOf`] verifies.
const API_TOKEN: &str = "sst_AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA";

/// Verifies [`API_TOKEN`] as user 1's, with its scopes.
struct TokenOf(Vec<TokenScope>);

impl ApiTokens for TokenOf {
    fn issue(
        &self,
        _: UserId,
        _: &str,
        _: &[TokenScope],
        _: Option<i64>,
    ) -> Result<IssuedToken, TokenError> {
        Err(TokenError::Storage("not in this test"))
    }
    fn verify(&self, secret: &str) -> Result<VerifiedToken, TokenRejected> {
        (secret == API_TOKEN)
            .then(|| VerifiedToken {
                id: TokenId::new("6f1c1d1e-0000-4000-8000-000000000001"),
                user: UserId(1),
                scopes: self.0.clone(),
            })
            .ok_or(TokenRejected::Unknown)
    }
    fn revoke(&self, _: &TokenId) -> Result<bool, TokenError> {
        Ok(false)
    }
    fn list(&self, _: UserId) -> Result<Vec<ApiToken>, TokenError> {
        Ok(Vec::new())
    }
}

/// A request to the hub: its params (`$_SERVER`), headers and user, and the scopes of the API token it carries.
struct Request<'a> {
    method: Method,
    path: &'a str,
    headers: &'a [(&'a str, &'a str)],
    params: Vec<(&'static str, String)>,
    user: Option<u64>,
    token: Option<Vec<TokenScope>>,
}

impl<'a> Request<'a> {
    fn new(method: Method, path: &'a str) -> Self {
        Request {
            method,
            path,
            headers: &[],
            params: Vec::new(),
            user: None,
            token: None,
        }
    }

    /// Authenticated by [`API_TOKEN`], whose scopes are `scopes` (user 1's).
    fn token(mut self, scopes: Vec<TokenScope>) -> Self {
        self.token = Some(scopes);
        self.user = Some(1);
        self
    }

    /// The front's admit params, with an admit proof for `site` under `key` issued at `iat`.
    fn admitting(mut self, key: &[u8], iat: i64, site: u64) -> Self {
        self.params.push(("SPEEDYSPEC_ADMIT", "1".into()));
        self.proven(key, iat, "admit", site, None)
    }

    /// A launch proof for `site` under `key` issued at `iat`.
    fn launching(self, key: &[u8], iat: i64, site: u64) -> Self {
        self.proven(key, iat, "launch", site, None)
    }

    /// A proof for `purpose` on `site` (and `user`) under `key` issued at `iat`.
    fn proven(mut self, key: &[u8], iat: i64, purpose: &str, site: u64, user: Option<u64>) -> Self {
        self.params.push((
            "SPEEDYSPEC_FRONT_PROOF",
            proof(key, iat, purpose, site, user),
        ));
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

/// [`send`], with `body` (its content type and text) when given.
fn send_with(
    php: &Php,
    area: &AdminArea,
    request: &Request<'_>,
    body: Option<(&str, &str)>,
) -> Result<RestResponse, String> {
    php.restart_request().map_err(|e| e.to_string())?;
    run(
        php,
        "if (!function_exists('is_super_admin')) { function is_super_admin($u) { return 1 === (int) $u; } }
         if (!function_exists('get_userdata')) { function get_userdata($id) {
             if (!in_array((int) $id, array(1, 2), true)) { return false; }
             $u = new stdClass; $u->user_login = 'user' . $id; $u->user_email = 'user' . $id . '@hub.test';
             $u->display_name = 'User ' . $id; return $u; } }
         if (!function_exists('rest_url')) { function rest_url($path = '') { return 'https://Hub.Example:8443/wp-json/' . ltrim($path, '/'); } }",
    )?;
    for name in FRONT_PARAMS {
        run(php, &format!("unset($_SERVER['{name}']);"))?;
    }
    for (name, value) in &request.params {
        run(php, &format!("$_SERVER['{name}'] = '{value}';"))?;
    }
    run(php, "unset($_SERVER['HTTP_AUTHORIZATION']);")?;
    if let Some(scopes) = &request.token {
        let tokens: Rc<dyn ApiTokens> = Rc::new(TokenOf(scopes.clone()));
        let container = area_container(area);
        let _scope = container.registering(Lifetime::Request);
        container.bind_port::<dyn ApiTokens>(API_TOKENS, move |_, _| Ok(tokens.clone()));
    }
    NativeArea::request_start(area);
    if request.token.is_some() {
        // WordPress settles the current user before the REST server dispatches: the bearer authenticator, for a
        // request whose REST route is the admin API's.
        let route = request
            .path
            .strip_prefix("/wp-json")
            .unwrap_or(request.path);
        run(
            php,
            &format!(
                "$_SERVER['HTTP_AUTHORIZATION'] = 'Bearer {API_TOKEN}';
                 $GLOBALS['wp'] = (object) [ 'query_vars' => [ 'rest_route' => '{route}' ] ];
                 if ( ! defined( 'REST_REQUEST' ) ) {{ define( 'REST_REQUEST', true ); }}
                 return apply_filters( 'determine_current_user', false );"
            ),
        )?;
    }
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
    if let Some((content_type, _)) = body {
        http = http
            .with_header("Content-Type", vec![content_type.to_string()])
            .map_err(|e| format!("{e:?}"))?;
    }
    http =
        http.with_body(MessageFactory.create_stream(body.map_or("", |(_, text)| text).as_bytes()));
    let rest = speedyspec_rest::decode::rest_request(&http).ok_or("not a REST request")?;
    let caller = Caller::new(request.user, "rest", Rc::new(Nobody));
    // As the runtime builds them: the request's token scopes, on the hub's blog 1.
    let answer = AdminRestRoutes::new(area.routes(), true)
        .with_token_scopes(Rc::new(request_token_scopes))
        .with_current_blog(Rc::new(|| HUB_BLOG))
        .answer(&Rc::new(RefCell::new(rest)), &caller);
    area.request_end();
    if request.token.is_some() {
        area_container(area).end_request();
    }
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

/// A hub request the front resent for hub blog `blog` (`SPEEDYSPEC_MEMBER_BLOG`, no admit mark unless `admitting`),
/// signed in as `user`: what `rest_pre_dispatch` answered (the refusal's code and status, or `null`), and what the
/// hub's `MySites` was asked while it ran and once it ended.
fn hub_blog(
    php: &Php,
    hub: &Hub,
    blog: &str,
    user: i64,
    admitting: bool,
) -> Result<(serde_json::Value, Vec<String>, Vec<String>), String> {
    php.restart_request().map_err(|e| e.to_string())?;
    run(
        php,
        &format!(
            "if (!class_exists('WP_Error')) {{ class WP_Error {{ public function __construct(public $code = '', public $message = '', public $data = '') {{}} }} }}
             if (!function_exists('is_super_admin')) {{ function is_super_admin($u) {{ return 1 === (int) $u; }} }}
             if (!function_exists('get_current_user_id')) {{ function get_current_user_id() {{ return $GLOBALS['hub_user']; }} }}
             $GLOBALS['hub_user'] = {user};"
        ),
    )?;
    for name in FRONT_PARAMS {
        run(php, &format!("unset($_SERVER['{name}']);"))?;
    }
    run(
        php,
        &format!("$_SERVER['SPEEDYSPEC_MEMBER_BLOG'] = '{blog}';"),
    )?;
    if admitting {
        run(php, "$_SERVER['SPEEDYSPEC_ADMIT'] = '1';")?;
    }
    hub.sites_log.borrow_mut().clear();
    NativeArea::request_start(&hub.area);
    let answered = run(
        php,
        "$r = apply_filters('rest_pre_dispatch', null, null, null);
         return json_encode($r instanceof WP_Error ? ['code' => $r->code, 'status' => $r->data['status'] ?? null] : $r);",
    );
    let during = hub.sites_log.borrow().clone();
    hub.area.request_end();
    let after = hub.sites_log.borrow().clone();
    let answered = match answered? {
        Value::Str(json) => serde_json::from_str(&json).map_err(|e| format!("{e}: {json}"))?,
        other => return Err(format!("{other:?}")),
    };
    Ok((answered, during, after))
}

fn case_hub_blog_entered(php: &Php, hub: &Hub) -> Result<(), String> {
    // User 2 is on the hub's blog 1: entered while the request runs, restored as it ends.
    let (answered, during, after) = hub_blog(php, hub, "1", 2, false)?;
    check(
        answered.is_null() && during == ["switch_to(1)"] && after == ["switch_to(1)", "restore()"],
        || format!("not entered and restored: {answered} {during:?} {after:?}"),
    )?;
    let forbidden = |answered: &serde_json::Value| {
        answered["code"] == "ss_admin_site_forbidden" && answered["status"] == 403
    };
    // A blog the hub does not have, for a user and for a super admin; a malformed id; nobody signed in.
    for (blog, user) in [("5", 2), ("5", 1), ("01", 2), ("1", 0)] {
        let (answered, _, after) = hub_blog(php, hub, blog, user, false)?;
        check(forbidden(&answered) && after.is_empty(), || {
            format!("blog {blog} for user {user}: {answered} {after:?}")
        })?;
    }
    // The admit request carries the blog for the admit route, and is never entered.
    let (answered, _, after) = hub_blog(php, hub, "1", 2, true)?;
    check(answered.is_null() && after.is_empty(), || {
        format!("the admit request entered the blog: {answered} {after:?}")
    })
}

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
    (
        "a_hub_blog_is_entered_for_its_user_and_restored",
        case_hub_blog_entered,
    ),
    ("launch_answers_only_the_front", case_launch),
    ("link_records_only_for_the_front", case_link),
    (
        "no_front_key_is_no_route_and_members_unavailable",
        case_no_front,
    ),
    (
        "the_admit_hop_cannot_reach_launch_through_a_body_rest_route",
        case_admit_hop_launch,
    ),
    (
        "the_admit_hop_cannot_reach_link_through_a_body_rest_route",
        case_admit_hop_link,
    ),
    (
        "a_proof_for_one_purpose_is_refused_for_another",
        case_purpose_bound,
    ),
    (
        "a_proof_for_one_site_is_refused_on_another",
        case_site_bound,
    ),
    (
        "the_fronts_code_and_the_hubs_read_each_other",
        case_round_trip,
    ),
    (
        "a_token_is_held_to_its_scopes_on_the_site_and_carried_to_the_member",
        case_token_scopes,
    ),
];

fn scope(routes: &[&str], access: TokenAccess, blogs: BlogScope) -> TokenScope {
    TokenScope::new(
        routes.iter().map(|r| (*r).to_owned()).collect(),
        access,
        blogs,
    )
    .unwrap()
}

/// I-1: a token's scopes name the site a `sites/{site}/…` request goes to, not the hub's current blog, and reach
/// the member's worker in the assertion, for every blog of the member.
fn case_token_scopes(php: &Php, hub: &Hub) -> Result<(), String> {
    let (id, installation) = &hub.read_write;
    let site = id.get();
    let posts = site_path(site, "sites");
    let members = format!("/wp-json/ss-admin-api/v1/sites/{site}/members");
    let refused = |response: &RestResponse, what: &str| {
        check(
            response.status == 403 && code(response) == "ss_admin_token_scope",
            || format!("{what}: {response:?}"),
        )
    };
    // Scoped to the hub's own blog 1 (its current blog on the admit hop): not the member.
    let hubs_only = vec![scope(
        &["ss-admin-api/*"],
        TokenAccess::Write,
        BlogScope::Only(vec![HUB_BLOG]),
    )];
    let request = Request::new(Method::Get, &posts)
        .token(hubs_only)
        .admitting(&FRONT_KEY, now(), site);
    refused(&send(php, &hub.area, &request)?, "a token scoped to blog 1")?;

    // Scoped to the member: its routes, read only.
    let member_posts = || {
        vec![scope(
            &["ss-admin-api/posts-*"],
            TokenAccess::Read,
            BlogScope::Only(vec![site]),
        )]
    };
    let request = Request::new(Method::Get, &posts)
        .token(member_posts())
        .admitting(&FRONT_KEY, now(), site);
    let admit = decision(&send(php, &hub.area, &request)?)?;
    let token = admit["assertion"].as_str().unwrap_or("");
    let hub_id = InstallationId::parse(HUB).unwrap();
    let own = member_assertion_secret(&FRONT_KEY, &installation.as_str());
    let carried = HmacAssertionSigner::member(own.as_slice(), *installation, hub_id)
        .verify_scoped(token, installation, now())
        .map_err(|e| format!("the member's own secret does not verify it: {e}"))?
        .scopes;
    check(
        carried
            == Some(vec![scope(
                &["ss-admin-api/posts-*"],
                TokenAccess::Read,
                BlogScope::All,
            )]),
        || format!("{carried:?}"),
    )?;
    // A write its read scope lacks, and a hub route (`members`) its routes do not name.
    let request = Request::new(Method::Post, &posts)
        .token(member_posts())
        .admitting(&FRONT_KEY, now(), site);
    refused(&send(php, &hub.area, &request)?, "a write")?;
    let request = Request::new(Method::Get, &members)
        .token(member_posts())
        .admitting(&FRONT_KEY, now(), site);
    refused(&send(php, &hub.area, &request)?, "another route")?;
    // The gate still holds every other route to the hub's current blog.
    let request =
        Request::new(Method::Get, "/wp-json/ss-admin-api/v1/members").token(member_posts());
    refused(&send(php, &hub.area, &request)?, "the hub's own route")?;
    // Without a token, nothing is carried.
    let request = Request::new(Method::Get, &posts)
        .signed_in(1)
        .admitting(&FRONT_KEY, now(), site);
    let admit = decision(&send(php, &hub.area, &request)?)?;
    let carried = HmacAssertionSigner::member(own.as_slice(), *installation, hub_id)
        .verify_scoped(
            admit["assertion"].as_str().unwrap_or(""),
            installation,
            now(),
        )
        .map_err(|e| e.to_string())?
        .scopes;
    check(carried.is_none(), || format!("{carried:?}"))
}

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
        let forged =
            Request::new(Method::Get, &path)
                .signed_in(1)
                .admitting(&OTHER_KEY, now(), site);
        no_route(&send(php, &hub.area, &forged)?).map_err(|e| format!("{sites} forged: {e}"))?;
        let old =
            Request::new(Method::Get, &path)
                .signed_in(1)
                .admitting(&FRONT_KEY, now() - 31, site);
        no_route(&send(php, &hub.area, &old)?).map_err(|e| format!("{sites} old: {e}"))?;
    }
    Ok(())
}

fn case_unmarked(php: &Php, hub: &Hub) -> Result<(), String> {
    let path = site_path(hub.read_write.0.get(), "sites");
    let request = Request::new(Method::Get, &path).signed_in(1).proven(
        &FRONT_KEY,
        now(),
        "admit",
        hub.read_write.0.get(),
        None,
    );
    no_route(&send(php, &hub.area, &request)?)
}

fn case_bad_id(php: &Php, hub: &Hub) -> Result<(), String> {
    // 21 digits: the route's pattern takes it, the member id rule does not.
    let path = "/wp-json/ss-admin-api/v1/sites/123456789012345678901/posts";
    let request = Request::new(Method::Get, path)
        .signed_in(1)
        .admitting(&FRONT_KEY, now(), 1);
    no_route(&send(php, &hub.area, &request)?)
}

fn case_signed_out(php: &Php, hub: &Hub) -> Result<(), String> {
    let path = site_path(hub.read_write.0.get(), "sites");
    let request =
        Request::new(Method::Get, &path).admitting(&FRONT_KEY, now(), hub.read_write.0.get());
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
        let request =
            Request::new(Method::Post, &path)
                .signed_in(1)
                .admitting(&FRONT_KEY, now(), id.get());
        let admit = decision(&send(php, &hub.area, &request)?)?;
        check(
            admit["kind"] == "database"
                && admit["installation"] == installation.as_str()
                && admit["revision"].as_u64().is_some(),
            || format!("{admit}"),
        )?;
        // P45: the hub's own REST origin (its rest_url(), from options), never the request's Host.
        check(
            admit["hub_rest_origin"] == "https://hub.example:8443",
            || format!("{admit}"),
        )?;
        let token = admit["assertion"].as_str().unwrap_or("");
        let claims = verify(installation, token)?;
        // P34: the member's worker, holding only its own secret, verifies it; another member's does not.
        let hub_id = InstallationId::parse(HUB).unwrap();
        let own = member_assertion_secret(&FRONT_KEY, &installation.as_str());
        HmacAssertionSigner::member(own.as_slice(), *installation, hub_id)
            .verify(token, installation, now())
            .map_err(|e| format!("the member's own secret does not verify it: {e}"))?;
        let other = hub.read_only.1;
        let foreign = member_assertion_secret(&FRONT_KEY, &other.as_str());
        check(
            HmacAssertionSigner::member(foreign.as_slice(), other, hub_id)
                .verify(token, &other, now())
                .is_err(),
            || "another member's secret verifies it".into(),
        )?;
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
    let mut overridden =
        Request::new(Method::Post, &path)
            .signed_in(1)
            .admitting(&FRONT_KEY, now(), id.get());
    overridden.headers = &[("X-HTTP-Method-Override", "GET")];
    let admit = decision(&send(php, &hub.area, &overridden)?)?;
    let claims = verify(installation, admit["assertion"].as_str().unwrap_or(""))?;
    check(claims.access == AssertedAccess::ReadOnly, || {
        format!("{claims:?}")
    })?;
    // The same POST without the override is a write, which a read-only member refuses.
    let write =
        Request::new(Method::Post, &path)
            .signed_in(1)
            .admitting(&FRONT_KEY, now(), id.get());
    let response = send(php, &hub.area, &write)?;
    check(
        response.status == 403 && code(&response) == "ss_admin_read_only",
        || format!("{response:?}"),
    )
}

fn case_hub_blog_with_blog(php: &Php, hub: &Hub) -> Result<(), String> {
    // Blog 1 is the hub's own (no member has id 1): admitted as a blog, which has no blogs of its own to address.
    let path = site_path(HUB_BLOG, "sites");
    let mut request =
        Request::new(Method::Get, &path)
            .signed_in(1)
            .admitting(&FRONT_KEY, now(), HUB_BLOG);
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
            Request::new(Method::Get, &path).launching(&OTHER_KEY, now(), id.get()),
            "forged",
        ),
        (
            Request::new(Method::Get, &path).launching(&FRONT_KEY, now() - 31, id.get()),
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
        &Request::new(Method::Get, &path).launching(&FRONT_KEY, now(), id.get()),
    )?;
    let text = |key: &str| match response.data.get(key) {
        Some(speedyspec_operation_contracts::Value::String(s)) => s.clone(),
        other => format!("{other:?}"),
    };
    check(
        response.status == 200
            && text("installation") == installation.as_str()
            && !text("fingerprint").is_empty()
            && response.data.get("password").is_none(),
        || {
            format!(
                "{} {:?}",
                response.status,
                response.data.get("installation")
            )
        },
    )?;
    // P32: the response as the hub's REST pipeline (and any plugin filtering it) sees it holds no plaintext password;
    // the front opens the sealed one under its key, for this site and this proof's jti alone.
    check(!format!("{response:?}").contains(PASSWORD), || {
        "the launch response holds the plaintext password".into()
    })?;
    let sealed = text("sealed_password");
    let opener = Sealer::derive(&FRONT_KEY, LAUNCH_SEAL_CONTEXT);
    let opened = opener
        .open(&sealed, &launch_associated_data(id.get(), "t"))
        .map_err(|e| format!("the sealed password does not open: {e:?}"))?;
    check(opened.as_slice() == PASSWORD.as_bytes(), || {
        "the sealed password is not the member's".into()
    })?;
    for (site, jti) in [(id.get() + 1, "t"), (id.get(), "u")] {
        check(
            opener
                .open(&sealed, &launch_associated_data(site, jti))
                .is_err(),
            || format!("the sealed password opens for site {site}, jti {jti}"),
        )?;
    }
    Ok(())
}

fn case_link(php: &Php, hub: &Hub) -> Result<(), String> {
    let (id, _) = &hub.read_write;
    let path = format!("/wp-json/ss-admin-api/v1/members/{}/links/2", id.get());
    let links: Rc<dyn MemberLinks> = hub.container.make_port(MEMBER_LINKS).unwrap();
    let put = |request: Request<'_>| {
        send_with(
            php,
            &hub.area,
            &request,
            Some(("application/json", r#"{"localUser":77}"#)),
        )
    };
    no_route(&put(Request::new(Method::Put, &path).signed_in(1))?)?;
    check(links.get(2, *id).unwrap().is_none(), || {
        "linked without a proof".into()
    })?;
    let response =
        put(Request::new(Method::Put, &path).proven(&FRONT_KEY, now(), "link", id.get(), Some(2)))?;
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
    let request = Request::new(Method::Get, &path).signed_in(1).admitting(
        &FRONT_KEY,
        now(),
        hub.read_write.0.get(),
    );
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
        &Request::new(Method::Get, &launch).launching(&FRONT_KEY, now(), hub.read_write.0.get()),
    )?;
    check(response.status == 404, || format!("{response:?}"))
}

fn launch_path(site: u64) -> String {
    format!("/wp-json/ss-admin-api/v1/members/{site}/launch")
}

/// `response` refused the request and carries no password.
fn refused_without_password(response: &RestResponse, what: &str) -> Result<(), String> {
    no_route(response).map_err(|e| format!("{what}: {e}"))?;
    check(!format!("{response:?}").contains(PASSWORD), || {
        format!("{what}: the password leaked")
    })
}

/// The attack: a client's `POST sites/{site}/x` carries `rest_route=…/members/{id}/launch` in its form body and an
/// override to GET. The front routes it by its path as an admit request (proof for admit on `site`, with
/// `SPEEDYSPEC_ADMIT`); WordPress's `WP::parse_request` takes the body's `rest_route` ahead of the path, and its
/// REST server applies the override. So the hub's matched route is launch, the method GET, with the admit hop's
/// params: modelled here by sending exactly that matched route and method with those params and that body.
fn case_admit_hop_launch(php: &Php, hub: &Hub) -> Result<(), String> {
    let routed = hub.read_write.0.get();
    for target in [hub.read_write.0.get(), hub.read_only.0.get()] {
        let form = format!("rest_route=/ss-admin-api/v1/members/{target}/launch");
        let launch = launch_path(target);
        let by_query = format!("{launch}?_method=GET");
        let header: &[(&str, &str)] = &[("X-HTTP-Method-Override", "GET")];
        for (path, headers, how) in [
            (&launch, header, "X-HTTP-Method-Override"),
            (&by_query, &[][..], "?_method"),
        ] {
            let mut request = Request::new(Method::Post, path).admitting(&FRONT_KEY, now(), routed);
            request.headers = headers;
            let response = send_with(
                php,
                &hub.area,
                &request,
                Some(("application/x-www-form-urlencoded", &form)),
            )?;
            refused_without_password(&response, &format!("member {target} by {how}"))?;
        }
    }
    Ok(())
}

/// The same attack aimed at link, with an override to PUT and a body whose `localUser` is an integer.
fn case_admit_hop_link(php: &Php, hub: &Hub) -> Result<(), String> {
    let (id, _) = &hub.read_write;
    let links: Rc<dyn MemberLinks> = hub.container.make_port(MEMBER_LINKS).unwrap();
    let link = format!("/wp-json/ss-admin-api/v1/members/{}/links/3", id.get());
    let by_query = format!("{link}?_method=PUT");
    let header: &[(&str, &str)] = &[("X-HTTP-Method-Override", "PUT")];
    for (path, headers, how) in [
        (&link, header, "X-HTTP-Method-Override"),
        (&by_query, &[][..], "?_method"),
    ] {
        let mut request = Request::new(Method::Post, path).admitting(&FRONT_KEY, now(), id.get());
        request.headers = headers;
        let response = send_with(
            php,
            &hub.area,
            &request,
            Some(("application/json", r#"{"localUser":66}"#)),
        )?;
        no_route(&response).map_err(|e| format!("{how}: {e}"))?;
        check(links.get(3, *id).unwrap().is_none(), || {
            format!("{how}: the admit hop recorded a link")
        })?;
    }
    Ok(())
}

fn case_purpose_bound(php: &Php, hub: &Hub) -> Result<(), String> {
    let site = hub.read_write.0.get();
    // A launch proof on the admit route, marked as admitting.
    let admit = site_path(site, "sites");
    let mut request =
        Request::new(Method::Get, &admit)
            .signed_in(1)
            .launching(&FRONT_KEY, now(), site);
    request.params.push(("SPEEDYSPEC_ADMIT", "1".into()));
    no_route(&send(php, &hub.area, &request)?)
        .map_err(|e| format!("launch proof on admit: {e}"))?;
    // An admit proof on launch, with and without the admit mark.
    let launch = launch_path(site);
    let unmarked =
        Request::new(Method::Get, &launch).proven(&FRONT_KEY, now(), "admit", site, None);
    refused_without_password(&send(php, &hub.area, &unmarked)?, "admit proof on launch")?;
    let marked = Request::new(Method::Get, &launch).admitting(&FRONT_KEY, now(), site);
    refused_without_password(
        &send(php, &hub.area, &marked)?,
        "marked admit proof on launch",
    )?;
    // A launch proof carrying the admit mark.
    let mut marked_launch = Request::new(Method::Get, &launch).launching(&FRONT_KEY, now(), site);
    marked_launch.params.push(("SPEEDYSPEC_ADMIT", "1".into()));
    refused_without_password(
        &send(php, &hub.area, &marked_launch)?,
        "marked launch proof",
    )?;
    // A link proof on launch, and a launch proof on link.
    let link_proof =
        Request::new(Method::Get, &launch).proven(&FRONT_KEY, now(), "link", site, Some(3));
    refused_without_password(&send(php, &hub.area, &link_proof)?, "link proof on launch")?;
    let link = format!("/wp-json/ss-admin-api/v1/members/{site}/links/3");
    let launch_on_link = Request::new(Method::Put, &link).launching(&FRONT_KEY, now(), site);
    let response = send_with(
        php,
        &hub.area,
        &launch_on_link,
        Some(("application/json", r#"{"localUser":66}"#)),
    )?;
    no_route(&response).map_err(|e| format!("launch proof on link: {e}"))
}

fn case_site_bound(php: &Php, hub: &Hub) -> Result<(), String> {
    let (one, other) = (hub.read_write.0.get(), hub.read_only.0.get());
    // An admit proof for one site on another's admit route.
    let admit = site_path(other, "sites");
    let request = Request::new(Method::Get, &admit)
        .signed_in(1)
        .admitting(&FRONT_KEY, now(), one);
    no_route(&send(php, &hub.area, &request)?).map_err(|e| format!("admit: {e}"))?;
    // A launch proof for one site on another's launch.
    let launch = launch_path(other);
    let request = Request::new(Method::Get, &launch).launching(&FRONT_KEY, now(), one);
    refused_without_password(&send(php, &hub.area, &request)?, "launch")?;
    // A link proof for one site, or for another user, on a link.
    let links: Rc<dyn MemberLinks> = hub.container.make_port(MEMBER_LINKS).unwrap();
    let link = format!("/wp-json/ss-admin-api/v1/members/{other}/links/3");
    for (site, user, what) in [(one, 3, "another site"), (other, 4, "another user")] {
        let request =
            Request::new(Method::Put, &link).proven(&FRONT_KEY, now(), "link", site, Some(user));
        let response = send_with(
            php,
            &hub.area,
            &request,
            Some(("application/json", r#"{"localUser":66}"#)),
        )?;
        no_route(&response).map_err(|e| format!("link for {what}: {e}"))?;
        check(links.get(user, hub.read_only.0).unwrap().is_none(), || {
            format!("link for {what}: recorded")
        })?;
    }
    Ok(())
}

/// `response` as the CGI answer the front reads from a hub worker.
fn cgi_answer(response: &RestResponse) -> HubAnswer {
    let mut out = format!("Status: {}\r\n", response.status);
    for (name, value) in &response.headers {
        out.push_str(&format!("{name}: {value}\r\n"));
    }
    out.push_str("Content-Type: application/json\r\n\r\n");
    if response.status != 204 {
        out.push_str(&speedyspec_rest::encode::json_text(&response.data));
    }
    HubAnswer::new(out.into_bytes())
}

/// P33: the front's own code mints each hop's proof and reads each answer; the hub's own routes verify and answer.
fn case_round_trip(php: &Php, hub: &Hub) -> Result<(), String> {
    let (id, installation) = &hub.read_write;
    let site = id.get();
    let err = |e: speedyspec_php_front::FrontError| e.to_string();
    // Admit.
    let proof = mint_proof(&FRONT_KEY, Purpose::Admit, site, None).map_err(err)?;
    let path = site_path(site, "sites");
    let mut request = Request::new(Method::Get, &path).signed_in(1);
    request.params.push(("SPEEDYSPEC_ADMIT", "1".into()));
    request.params.push(("SPEEDYSPEC_FRONT_PROOF", proof.token));
    let response = send(php, &hub.area, &request)?;
    match read_admit_answer(&FRONT_KEY, site, None, cgi_answer(&response)).map_err(err)? {
        Admission::Database(admitted)
            if admitted.installation == *installation && admitted.hub_user == 1 => {}
        other => return Err(format!("not admitted to the member: {other:?}")),
    }
    // The same answer read for another routed site is refused.
    check(
        read_admit_answer(&FRONT_KEY, site + 1, None, cgi_answer(&response)).is_err(),
        || "a decision for one site was read for another".into(),
    )?;
    // Launch.
    let proof = mint_proof(&FRONT_KEY, Purpose::Launch, site, None).map_err(err)?;
    let launch = launch_path(site);
    let mut request = Request::new(Method::Get, &launch);
    request.params.push(("SPEEDYSPEC_FRONT_PROOF", proof.token));
    let response = send(php, &hub.area, &request)?;
    let launched =
        read_launch_answer(&FRONT_KEY, site, &proof.jti, &cgi_answer(&response)).map_err(err)?;
    check(
        launched.installation == *installation && launched.password.reveal() == PASSWORD.as_bytes(),
        || format!("{launched:?}"),
    )?;
    check(
        read_launch_answer(&FRONT_KEY, site, "another", &cgi_answer(&response)).is_err(),
        || "a launch opened for another proof".into(),
    )?;
    // Link.
    let proof = mint_proof(&FRONT_KEY, Purpose::Link, site, Some(4)).map_err(err)?;
    let link = format!("/wp-json/ss-admin-api/v1/members/{site}/links/4");
    let mut request = Request::new(Method::Put, &link);
    request.params.push(("SPEEDYSPEC_FRONT_PROOF", proof.token));
    let body = serde_json::to_string(&LinkBody { local_user: 88 }).unwrap();
    let response = send_with(php, &hub.area, &request, Some(("application/json", &body)))?;
    let links: Rc<dyn MemberLinks> = hub.container.make_port(MEMBER_LINKS).unwrap();
    check(
        response.status == 204 && links.get(4, *id).unwrap() == Some(88),
        || format!("{response:?}"),
    )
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
    CONTAINER.with(|c| *c.borrow_mut() = Some(container.clone()));
    let sites_log = Rc::new(RefCell::new(Vec::new()));
    let sites: Rc<dyn MySites> = Rc::new(HubSites {
        log: sites_log.clone(),
    });
    container.bind_port::<dyn MySites>(MY_SITES, move |_, _| Ok(sites.clone()));
    let areas: Vec<Rc<dyn NativeArea>> = vec![Rc::new(hooks), Rc::new(area.clone())];
    let php = match Php::boot(BootOptions {
        hooks: Rc::new(MemoryHooks::new()),
        preload: &[],
        areas,
        strip_native_under: Vec::new(),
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
        sites_log,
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

//! The gate's endpoints at the admin API app's root, over fakes: which raw paths are the gate (exactly the root paths,
//! one optional trailing slash), `site`, `session` (the JWT carrier cookie only), `changes` (the server's own calls
//! only), the method rule, and the public probes `readyz` and `versionz`. The bodies are checked against the shapes
//! speedyspec-server's `FastCgiGateCalls` accepts.

#[path = "support/i18n.rs"]
mod i18n_support;
#[path = "support/meta.rs"]
mod meta_support;

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;

use speedyspec_admin::{MemoryPageRegistry, RedirectHelpers};
use speedyspec_admin_contracts::{
    AdminError, AdminPage, AdminPath, AdminReply, ClassicAdmin, ClassicEnvironment, ComponentId,
    FormPost, PageData, PageRegistry, ScreenEntry, ScreenScope,
};
use speedyspec_admin_shell::gate::{
    GATE_CHANGES_PATH, GATE_SESSION_PATH, GATE_SITE_PATH, GATE_VERSION, GateEndpoint, GateRequest,
    HEALTHZ_PATH, Probe, READYZ_PATH, VERSIONZ_FILTER, VERSIONZ_PATH, answer, match_gate_path,
    match_probe_path, mount_path, probe, ready, version,
};
use speedyspec_admin_shell::{
    DatabaseHealth, ResponseCookies, ShellFailure, ShellHelpers, ShellHooks, ShellPorts,
};
use speedyspec_operation_contracts::{Identity, Value};
use speedyspec_wp_hooks_contracts::HookValue;
use speedyspec_wp_options_contracts::{Options, OptionsError};
use speedyspec_wp_users_contracts::{
    AuthFailure, Authentication, ChangeSet, Credentials, SessionChanges, SessionClaims,
    SessionMethod, SessionTokens, SignedIn, TokenIssueError, TokenRejected, UserError, UserId,
};

const NOW: i64 = 1_800_000_000;
const CARRIER: &str = "ss_admin_session_hash";
const LOGGED_IN: &str = "wordpress_logged_in_hash";

// ---- Fakes -------------------------------------------------------------------------------------------------------

/// User 7 has `read` and `edit_posts`.
struct FakeIdentity;

impl Identity for FakeIdentity {
    fn can(&self, user: Option<u64>, capability: &str, _: &[Value]) -> bool {
        user == Some(7) && ["read", "edit_posts"].contains(&capability)
    }
}

#[derive(Default)]
struct FakeOptions {
    siteurl: RefCell<Option<String>>,
    down: Cell<bool>,
}

impl Options for FakeOptions {
    fn get_option(
        &self,
        name: &str,
        default: Option<HookValue>,
    ) -> Result<HookValue, OptionsError> {
        if self.down.get() {
            return Err(OptionsError::Db("gone away".into()));
        }
        match (name, self.siteurl.borrow().as_ref()) {
            ("siteurl", Some(url)) => Ok(HookValue::Str(url.clone())),
            _ => Ok(default.unwrap_or(HookValue::Bool(false))),
        }
    }
    fn add_option(
        &self,
        _: &str,
        _: HookValue,
        _: HookValue,
        _: HookValue,
    ) -> Result<bool, OptionsError> {
        unimplemented!()
    }
    fn update_option(&self, _: &str, _: HookValue, _: HookValue) -> Result<bool, OptionsError> {
        unimplemented!()
    }
    fn delete_option(&self, _: &str) -> Result<bool, OptionsError> {
        unimplemented!()
    }
}

/// Only what the gate may touch: nothing (it verifies through the tokens), and it must never read a cookie itself.
struct FakeAuth;

impl Authentication for FakeAuth {
    fn sign_on(&self, _: &Credentials) -> Result<SignedIn, AuthFailure> {
        unimplemented!()
    }
    fn application_password_session(&self, _: UserId, _: &str) -> Result<SignedIn, AuthFailure> {
        unimplemented!()
    }
    fn session_active(&self, _: UserId, _: &str) -> Result<bool, UserError> {
        unimplemented!()
    }
    fn end_session(&self, _: UserId, _: &str) -> Result<(), UserError> {
        unimplemented!()
    }
    fn log_out(&self, _: UserId) -> Result<Vec<String>, UserError> {
        unimplemented!()
    }
    fn validate_logged_in(&self, _: &str) -> Option<UserId> {
        panic!("the gate reads no logged_in cookie")
    }
    fn logged_in_cookie_name(&self) -> String {
        LOGGED_IN.into()
    }
}

/// `jwt.<user>.<session>` tokens; a session in `ended` is refused, as `SessionTokens::verify` refuses an ended one.
#[derive(Default)]
struct FakeTokens {
    ended: RefCell<Vec<String>>,
}

impl SessionTokens for FakeTokens {
    fn issue(&self, _: &SignedIn, _: SessionMethod) -> Result<String, TokenIssueError> {
        unimplemented!()
    }
    fn verify(&self, token: &str) -> Result<SessionClaims, TokenRejected> {
        let mut parts = token.splitn(3, '.');
        let (Some("jwt"), Some(user), Some(session)) = (parts.next(), parts.next(), parts.next())
        else {
            return Err(TokenRejected::Signature);
        };
        let user = UserId(user.parse().map_err(|_| TokenRejected::Malformed)?);
        if self.ended.borrow().iter().any(|s| s == session) {
            return Err(TokenRejected::SessionEnded);
        }
        Ok(SessionClaims {
            user,
            session: session.to_owned(),
            method: SessionMethod::Password,
            issued: NOW,
            expires: NOW + 3600,
            id: "jti".into(),
        })
    }
}

/// Cursor `"5"` is current; `"3"` saw users 2 and 7 change since; anything else is unknown (reset).
#[derive(Default)]
struct FakeChanges {
    asked: RefCell<Vec<String>>,
}

impl SessionChanges for FakeChanges {
    fn since(&self, cursor: &str) -> (String, ChangeSet) {
        self.asked.borrow_mut().push(cursor.to_owned());
        match cursor {
            "3" => ("5".into(), ChangeSet::Users(vec![UserId(2), UserId(7)])),
            "5" => ("5".into(), ChangeSet::Users(Vec::new())),
            _ => ("5".into(), ChangeSet::Reset),
        }
    }
}

/// Whether the database answers.
struct FakeDatabase(Cell<bool>);

impl DatabaseHealth for FakeDatabase {
    fn answers(&self) -> bool {
        self.0.get()
    }
}

struct Unused;

impl ClassicEnvironment for Unused {
    fn enter(
        &self,
        _: &ScreenEntry,
        _: Option<&FormPost>,
    ) -> Result<Box<dyn ScreenScope>, AdminError> {
        unimplemented!()
    }
}

impl speedyspec_admin_contracts::MenuSource for Unused {
    fn entries(
        &self,
        _: Option<u64>,
    ) -> Result<Vec<speedyspec_admin_contracts::MenuEntry>, AdminError> {
        unimplemented!()
    }
}

impl ClassicAdmin for Unused {
    fn plugin_page_hook(&self, _: &str, _: &str) -> Option<String> {
        unimplemented!()
    }
    fn user_can_access(&self, _: &AdminPath, _: Option<u64>) -> bool {
        unimplemented!()
    }
    fn page_title(&self) -> String {
        unimplemented!()
    }
    fn page_parent(&self) -> Option<String> {
        unimplemented!()
    }
    fn resolve_legacy(&self, _: &str, _: Option<u64>) -> Option<Value> {
        unimplemented!()
    }
    fn importer_screen(&self, _: &str) -> Option<Value> {
        unimplemented!()
    }
}

impl ResponseCookies for Unused {
    fn set_cookie(&self, _: &str) {
        panic!("the gate sets no cookie")
    }
}

#[derive(Default)]
struct FakeHelpers {
    /// `$upgrading` of `ABSPATH/.maintenance`, when it exists.
    upgrading: Cell<Option<i64>>,
    failure: RefCell<Option<ShellFailure>>,
}

impl RedirectHelpers for FakeHelpers {
    fn admin_url(&self) -> String {
        unimplemented!()
    }
    fn validate_redirect(&self, _: &str) -> String {
        unimplemented!()
    }
}

impl ShellHelpers for FakeHelpers {
    fn translate(&self, text: &str) -> String {
        text.to_owned()
    }
    fn strip_tags(&self, s: &str) -> String {
        s.to_owned()
    }
    fn home_url(&self, path: &str) -> String {
        format!("https://site.test/{path}")
    }
    fn is_rtl(&self) -> bool {
        false
    }
    fn timezone_string(&self) -> String {
        "UTC".into()
    }
    fn add_query_arg(&self, _: &str, _: &str, url: &str) -> String {
        url.to_owned()
    }
    fn remove_query_args(&self, _: &[&str], url: &str) -> String {
        url.to_owned()
    }
    fn kses_post(&self, html: &str) -> String {
        html.to_owned()
    }
    fn kses(&self, html: &str, _: &[(&str, &[&str])]) -> String {
        html.to_owned()
    }
    fn cookie_hash(&self) -> String {
        "hash".into()
    }
    fn cookie_path(&self) -> String {
        "/".into()
    }
    fn is_ssl(&self) -> bool {
        true
    }
    fn post_type_meta_caps(&self) -> Vec<String> {
        Vec::new()
    }
    fn html_entity_decode(&self, s: &str) -> String {
        s.to_owned()
    }
    fn admin_url_to(&self, path: &str) -> String {
        format!("https://site.test/wp-admin/{path}")
    }
    fn user_admin_url(&self) -> String {
        unimplemented!()
    }
    fn dashboard_url(&self, _: UserId) -> String {
        unimplemented!()
    }
    fn has_active_blog(&self, _: UserId) -> bool {
        unimplemented!()
    }
    fn is_allowed_http_origin(&self, _: &str) -> bool {
        unimplemented!()
    }
    fn is_admin_origin(&self, _: &str) -> bool {
        unimplemented!()
    }
    fn request_cookie(&self, _: &str) -> Option<String> {
        panic!("the gate reads the cookie from its request's Cookie header only")
    }
    fn set_current_user(&self, _: UserId) {
        panic!("the gate signs no one in")
    }
    fn authenticated_app_password(&self) -> Option<String> {
        panic!("the gate ignores Authorization")
    }
    fn admin_email_verification(&self, _: &str) -> Value {
        unimplemented!()
    }
    fn now(&self) -> i64 {
        NOW
    }
    fn maintenance_started(&self) -> Option<i64> {
        self.upgrading.get()
    }
    fn site_url(&self) -> String {
        unimplemented!()
    }
    fn admin_origin(&self) -> Option<String> {
        unimplemented!()
    }
    fn uuid4(&self) -> String {
        unimplemented!()
    }
    fn page_screen(
        &self,
        _: &str,
        _: speedyspec_admin_contracts::AdminContext,
    ) -> speedyspec_admin_contracts::ScreenEntry {
        unimplemented!()
    }
    fn menu_refuses_screen(&self, _: &str, _: speedyspec_admin_contracts::AdminContext) -> bool {
        unimplemented!()
    }
    fn set_data_exit_answer(&self, _: Option<speedyspec_admin_shell::DataExitAnswer>) {
        unimplemented!()
    }
    fn captured_assets(
        &self,
        _: speedyspec_wp_scripts_contracts::DependencyKind,
        _: &[String],
    ) -> Vec<speedyspec_admin_contracts::CapturedAsset> {
        unimplemented!()
    }
    fn ajax_url(&self) -> String {
        unimplemented!()
    }
    fn number_format(&self) -> (String, String) {
        unimplemented!()
    }
    fn snapshot_globals(&self, _: &[&str]) -> speedyspec_admin_shell::RestoreGlobals {
        unimplemented!()
    }
    fn set_screen_exit_answer(&self, _: Option<speedyspec_admin_shell::ScreenExitAnswer>) {
        unimplemented!()
    }
    fn sanitize_key(&self, _: &str) -> String {
        unimplemented!()
    }
    fn user_option_name(&self, _: &str) -> String {
        unimplemented!()
    }
    fn post_types(&self) -> Vec<String> {
        unimplemented!()
    }
    fn taxonomies(&self) -> Vec<String> {
        unimplemented!()
    }
    fn lang_dir(&self) -> String {
        unimplemented!()
    }
    fn template_directory(&self) -> String {
        unimplemented!()
    }
    fn stylesheet_directory(&self) -> String {
        unimplemented!()
    }
    fn script_textdomain(&self, _: &str, _: &str, _: &str, _: &str, _: &str) -> Option<String> {
        unimplemented!()
    }
    fn rest_url(&self) -> String {
        unimplemented!()
    }
    fn defer_admin_init(&self) -> bool {
        unimplemented!()
    }
    fn options_head(&self) -> String {
        unimplemented!()
    }
    fn sanitize_text_field(&self, _: &str) -> String {
        unimplemented!()
    }
    fn set_transient(&self, _: &str, _: speedyspec_wp_hooks_contracts::HookValue, _: i64) -> bool {
        unimplemented!()
    }
    fn wp_get_allowed_options(&self) -> Vec<(String, Vec<String>)> {
        unimplemented!()
    }
    fn add_settings_error(&self, _: &str, _: &str, _: &str, _: &str) {
        unimplemented!()
    }
    fn get_settings_errors(&self) -> Vec<speedyspec_admin_shell::SettingsError> {
        unimplemented!()
    }
    fn load_default_textdomain(&self, _: &str) -> bool {
        unimplemented!()
    }
    fn wp_get_referer(&self) -> Option<String> {
        unimplemented!()
    }
    fn deprecated_argument(&self, _: &str, _: &str, _: &str) {
        unimplemented!()
    }
    fn has_action(&self, _: &str) -> bool {
        unimplemented!()
    }
    fn take_failure(&self) -> Option<ShellFailure> {
        self.failure.borrow_mut().take()
    }
}

/// Filters answer what a test set for the hook, else their first argument.
#[derive(Default)]
struct FakeHooks {
    filters: RefCell<HashMap<String, Value>>,
    fired: RefCell<Vec<(String, Vec<Value>)>>,
}

impl ShellHooks for FakeHooks {
    fn apply_filters(&self, hook: &str, args: &[Value]) -> Result<Value, ShellFailure> {
        self.fired
            .borrow_mut()
            .push((hook.to_owned(), args.to_vec()));
        Ok(self
            .filters
            .borrow()
            .get(hook)
            .cloned()
            .unwrap_or_else(|| args.first().cloned().unwrap_or(Value::Null)))
    }
    fn do_action(&self, _: &str, _: &[Value]) -> Result<(), ShellFailure> {
        unimplemented!()
    }
    fn apply_filters_with_user(
        &self,
        _: &str,
        _: &[Value],
        _: UserId,
    ) -> Result<Value, ShellFailure> {
        unimplemented!()
    }
}

// ---- The world ---------------------------------------------------------------------------------------------------

struct World {
    pages: Rc<MemoryPageRegistry>,
    options: Rc<FakeOptions>,
    auth: bool,
    tokens: Option<Rc<FakeTokens>>,
    changes: Option<Rc<FakeChanges>>,
    helpers: Rc<FakeHelpers>,
    hooks: Rc<FakeHooks>,
    database: Rc<FakeDatabase>,
}

impl World {
    fn new() -> World {
        let pages = Rc::new(MemoryPageRegistry::new());
        for (path, capability, component) in [
            ("options-general.php", "manage_options", "core/general"),
            ("edit.php", "edit_posts", "core/posts"),
        ] {
            pages.register(page(path, capability, component)).unwrap();
        }
        World {
            pages,
            options: Rc::new(FakeOptions::default()),
            auth: true,
            tokens: Some(Rc::new(FakeTokens::default())),
            changes: Some(Rc::new(FakeChanges::default())),
            helpers: Rc::new(FakeHelpers::default()),
            hooks: Rc::new(FakeHooks::default()),
            database: Rc::new(FakeDatabase(Cell::new(true))),
        }
    }

    fn ports(&self) -> ShellPorts {
        ShellPorts {
            identity: Rc::new(FakeIdentity),
            pages: self.pages.clone(),
            routes: Rc::new(speedyspec_admin::MemoryRouteRegistry::new()),
            menu: Rc::new(Unused),
            options: self.options.clone(),
            meta: Rc::new(meta_support::UnusedMeta),
            users: None,
            capabilities: None,
            user_sites: None,
            auth: self
                .auth
                .then(|| Rc::new(FakeAuth) as Rc<dyn Authentication>),
            tokens: self.tokens.clone().map(|t| t as Rc<dyn SessionTokens>),
            changes: self.changes.clone().map(|c| c as Rc<dyn SessionChanges>),
            nonces: None,
            sites: None,
            text_domains: None,
            translation_files: Rc::new(i18n_support::UnusedFiles),
            screens: None,
            scripts: None,
            styles: None,
            modules: None,
            classic: Rc::new(Unused),
            classic_admin: Rc::new(Unused),
            cookies: Rc::new(Unused),
            helpers: self.helpers.clone(),
            hooks: self.hooks.clone(),
            multisite: false,
            runtime_version: "9.8.7",
            database: self.database.clone(),
        }
    }

    fn answer(&self, endpoint: GateEndpoint, request: &GateRequest<'_>) -> AdminReply {
        answer(&self.ports(), endpoint, request)
    }
}

fn page(path: &str, capability: &str, component: &str) -> AdminPage {
    AdminPage {
        path: AdminPath::new(path).unwrap(),
        title: path.into(),
        capability: capability.into(),
        capability_filter: None,
        component: ComponentId::new(component).unwrap(),
        module: None,
        menu: None,
        text_domains: vec![],
        script_translations: vec![],
        parts: vec![],
        data: PageData::None,
        writes: vec![],
        legacy_queries: vec![],
        screen_setup: None,
        screen_scripts: None,
        screen_render: None,
    }
}

/// A `GET` from a visitor (a client address), with `cookie` as its `Cookie` header.
fn get(cookie: Option<&str>) -> GateRequest<'_> {
    GateRequest {
        method: "GET",
        cookie,
        since: None,
        from_server: false,
    }
}

/// A `GET` the server sends itself (no client address), asking for changes since `since`.
fn server(since: Option<&str>) -> GateRequest<'_> {
    GateRequest {
        method: "GET",
        cookie: None,
        since,
        from_server: true,
    }
}

fn json(value: &Value) -> serde_json::Value {
    match value {
        Value::Null => serde_json::Value::Null,
        Value::Bool(b) => (*b).into(),
        Value::Int(i) => (*i).into(),
        Value::Float(f) => (*f).into(),
        Value::String(s) => s.clone().into(),
        Value::List(items) => items.iter().map(json).collect(),
        Value::Map(map) => map.iter().map(|(k, v)| (k.clone(), json(v))).collect(),
        other => format!("{other:?}").into(),
    }
}

fn header<'a>(reply: &'a AdminReply, name: &str) -> Option<&'a str> {
    reply
        .headers
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case(name))
        .map(|(_, v)| v.as_str())
}

/// Every gate and probe reply is JSON that no cache keeps.
fn assert_json_no_store(reply: &AdminReply) {
    assert_eq!(
        header(reply, "Cache-Control"),
        Some("no-store"),
        "{reply:?}"
    );
    if reply.status != 204 {
        assert_eq!(
            header(reply, "Content-Type"),
            Some("application/json; charset=UTF-8"),
            "{reply:?}"
        );
    }
}

/// The REST error shape: `{code, message, data: {status}}`.
fn assert_error(reply: &AdminReply, status: u16, code: &str) {
    assert_eq!(reply.status, status, "{reply:?}");
    let body = json(&reply.body);
    assert_eq!(body["code"], code, "{body}");
    assert!(
        body["message"].as_str().is_some_and(|m| !m.is_empty()),
        "{body}"
    );
    assert_eq!(body["data"]["status"], status, "{body}");
    assert_json_no_store(reply);
}

// ---- Paths -------------------------------------------------------------------------------------------------------

#[test]
fn match_exact_paths() {
    assert_eq!(GATE_VERSION, 1);
    assert_eq!(GATE_SITE_PATH, "/ss-admin-api/v1/gate/site");
    assert_eq!(GATE_SESSION_PATH, "/ss-admin-api/v1/gate/session");
    assert_eq!(GATE_CHANGES_PATH, "/ss-admin-api/v1/gate/changes");
    assert_eq!(match_gate_path(GATE_SITE_PATH), Some(GateEndpoint::Site));
    assert_eq!(
        match_gate_path(GATE_SESSION_PATH),
        Some(GateEndpoint::Session)
    );
    assert_eq!(
        match_gate_path(GATE_CHANGES_PATH),
        Some(GateEndpoint::Changes)
    );
    assert_eq!(match_probe_path(HEALTHZ_PATH), Some(Probe::Live));
    assert_eq!(match_probe_path(READYZ_PATH), Some(Probe::Ready));
    assert_eq!(match_probe_path(VERSIONZ_PATH), Some(Probe::Version));
    for other in [
        "",
        "/",
        "/ss-admin-api/v1/gate",
        "/ss-admin-api/v1/gate/",
        "/ss-admin-api/v1/gate/other",
        "/ss-admin-api/v1/gate/site/x",
        "/ss-admin-api/v1/gate/sitex",
        "ss-admin-api/v1/gate/site",
        "/ss-admin-api/v2/gate/site",
        "/ss-admin-api/v1/gate/site ",
    ] {
        assert_eq!(match_gate_path(other), None, "{other:?}");
    }
    for other in [
        "/health",
        "/healthz/x",
        "healthz",
        "/readyz.php",
        "/wp-json/healthz",
    ] {
        assert_eq!(match_probe_path(other), None, "{other:?}");
    }
}

#[test]
fn match_one_trailing_slash() {
    assert_eq!(
        match_gate_path("/ss-admin-api/v1/gate/site/"),
        Some(GateEndpoint::Site)
    );
    assert_eq!(
        match_gate_path("/ss-admin-api/v1/gate/session/"),
        Some(GateEndpoint::Session)
    );
    assert_eq!(
        match_gate_path("/ss-admin-api/v1/gate/changes/"),
        Some(GateEndpoint::Changes)
    );
    assert_eq!(match_probe_path("/healthz/"), Some(Probe::Live));
    assert_eq!(match_gate_path("/ss-admin-api/v1/gate/site//"), None);
    assert_eq!(match_probe_path("/readyz//"), None);
}

#[test]
fn no_match_under_wp_json() {
    for path in [
        "/wp-json/ss-admin-api/v1/gate/site",
        "/wp-json/ss-admin-api/v1/gate/session",
        "/wp-json/ss-admin-api/v1/gate/changes",
        "/index.php/ss-admin-api/v1/gate/site",
        "/index.php",
    ] {
        assert_eq!(match_gate_path(path), None, "{path}");
    }
}

#[test]
fn no_match_other_case() {
    for path in [
        "/SS-ADMIN-API/v1/gate/site",
        "/ss-admin-api/V1/gate/session",
        "/ss-admin-api/v1/Gate/changes",
        "/ss-admin-api/v1/gate/Changes",
    ] {
        assert_eq!(match_gate_path(path), None, "{path}");
    }
    assert_eq!(match_probe_path("/HEALTHZ"), None);
    assert_eq!(match_probe_path("/Versionz"), None);
}

#[test]
fn no_match_encoded() {
    for path in [
        "/ss-admin-api/v1/gate/%73ite",
        "/ss-admin-api%2Fv1%2Fgate%2Fchanges",
        "/ss-admin-api/v1/gate/changes%2F",
        "/ss-admin-api/v1/gate/site%20",
        "/%73s-admin-api/v1/gate/session",
    ] {
        assert_eq!(match_gate_path(path), None, "{path}");
    }
    assert_eq!(match_probe_path("/health%7a"), None);
}

#[test]
fn no_match_double_slash() {
    for path in [
        "//ss-admin-api/v1/gate/site",
        "/ss-admin-api//v1/gate/site",
        "/ss-admin-api/v1/gate//changes",
        "/ss-admin-api/v1/./gate/session",
        "/ss-admin-api/v1/x/../gate/session",
    ] {
        assert_eq!(match_gate_path(path), None, "{path}");
    }
    assert_eq!(match_probe_path("//healthz"), None);
}

// ---- site --------------------------------------------------------------------------------------------------------

#[test]
fn site_installed_and_maintenance() {
    let world = World::new();
    // Not installed: no siteurl.
    let reply = world.answer(GateEndpoint::Site, &get(None));
    assert_eq!(reply.status, 200);
    assert_eq!(
        json(&reply.body),
        serde_json::json!({"installed": false, "maintenance": false})
    );
    assert_json_no_store(&reply);

    *world.options.siteurl.borrow_mut() = Some("https://site.test".into());
    let reply = world.answer(GateEndpoint::Site, &get(None));
    assert_eq!(
        json(&reply.body),
        serde_json::json!({"installed": true, "maintenance": false})
    );

    // Within ten minutes of `$upgrading`: in maintenance, as the filter allows.
    world.helpers.upgrading.set(Some(NOW - 599));
    let reply = world.answer(GateEndpoint::Site, &get(None));
    assert_eq!(
        json(&reply.body),
        serde_json::json!({"installed": true, "maintenance": true})
    );
    assert!(
        world
            .hooks
            .fired
            .borrow()
            .iter()
            .any(|(hook, args)| hook == "enable_maintenance_mode"
                && args == &[Value::Bool(true), Value::Int(NOW - 599)])
    );

    // The filter can turn it off.
    world
        .hooks
        .filters
        .borrow_mut()
        .insert("enable_maintenance_mode".into(), Value::Bool(false));
    let reply = world.answer(GateEndpoint::Site, &get(None));
    assert_eq!(json(&reply.body)["maintenance"], false);
    world.hooks.filters.borrow_mut().clear();

    // Ten minutes or older: over, and the filter is not asked.
    world.hooks.fired.borrow_mut().clear();
    world.helpers.upgrading.set(Some(NOW - 600));
    let reply = world.answer(GateEndpoint::Site, &get(None));
    assert_eq!(json(&reply.body)["maintenance"], false);
    assert!(world.hooks.fired.borrow().is_empty());

    // The answer parses as the server's site state.
    world.helpers.upgrading.set(Some(NOW));
    let reply = world.answer(GateEndpoint::Site, &get(None));
    assert_eq!(server_site_state(&reply), Ok((true, true)));
}

// ---- session -----------------------------------------------------------------------------------------------------

#[test]
fn session_valid_jwt_cookie_200() {
    let world = World::new();
    let cookie = format!("other=1; {CARRIER}=jwt.7.s1; {LOGGED_IN}=x");
    let reply = world.answer(GateEndpoint::Session, &get(Some(&cookie)));
    assert_eq!(reply.status, 200, "{reply:?}");
    assert_eq!(
        json(&reply.body),
        serde_json::json!({"user": {"id": 7}, "pages": ["core/posts"]})
    );
    assert_json_no_store(&reply);
    assert_eq!(
        server_session(&reply),
        Some((7, vec!["core/posts".to_owned()]))
    );
}

#[test]
fn session_no_cookie_401() {
    let world = World::new();
    for cookie in [
        None,
        Some(""),
        Some("other=1"),
        Some(&format!("{CARRIER}=")[..]),
    ] {
        let reply = world.answer(GateEndpoint::Session, &get(cookie));
        assert_error(&reply, 401, "rest_not_logged_in");
        assert_eq!(server_session(&reply), None);
    }
}

#[test]
fn session_logged_in_cookie_alone_401() {
    let world = World::new();
    let cookie = format!("{LOGGED_IN}=logged-7; wordpress_sec_hash=auth-7");
    let reply = world.answer(GateEndpoint::Session, &get(Some(&cookie)));
    assert_error(&reply, 401, "rest_not_logged_in");
}

#[test]
fn session_bearer_header_ignored_401() {
    // The gate's request carries only the Cookie header; a bearer-like cookie name, or a token under another
    // cookie's name, is not the carrier.
    let world = World::new();
    for cookie in [
        "Authorization=Bearer jwt.7.s1".to_owned(),
        "ss_admin_session_other=jwt.7.s1".to_owned(),
        format!("{}=jwt.7.s1", CARRIER.to_uppercase()),
        format!("x{CARRIER}=jwt.7.s1"),
    ] {
        let reply = world.answer(GateEndpoint::Session, &get(Some(&cookie)));
        assert_error(&reply, 401, "rest_not_logged_in");
    }
}

#[test]
fn session_ended_token_401() {
    let world = World::new();
    world
        .tokens
        .as_ref()
        .unwrap()
        .ended
        .borrow_mut()
        .push("s1".into());
    let cookie = format!("{CARRIER}=jwt.7.s1");
    let reply = world.answer(GateEndpoint::Session, &get(Some(&cookie)));
    assert_error(&reply, 401, "rest_not_logged_in");
}

#[test]
fn session_forged_token_401() {
    let world = World::new();
    for token in ["forged", "a.b.c", "jwt.x.s1", "jwt.0.s1", "jwt.-3.s1"] {
        let cookie = format!("{CARRIER}={token}");
        let reply = world.answer(GateEndpoint::Session, &get(Some(&cookie)));
        assert_error(&reply, 401, "rest_not_logged_in");
    }
}

#[test]
fn session_auth_unbound_401() {
    let cookie = format!("{CARRIER}=jwt.7.s1");
    let mut world = World::new();
    world.auth = false;
    assert_error(
        &world.answer(GateEndpoint::Session, &get(Some(&cookie))),
        401,
        "rest_not_logged_in",
    );
    let mut world = World::new();
    world.tokens = None;
    assert_error(
        &world.answer(GateEndpoint::Session, &get(Some(&cookie))),
        401,
        "rest_not_logged_in",
    );
}

// ---- changes -----------------------------------------------------------------------------------------------------

#[test]
fn changes_users() {
    let world = World::new();
    let reply = world.answer(GateEndpoint::Changes, &server(Some("3")));
    assert_eq!(reply.status, 200, "{reply:?}");
    assert_eq!(
        json(&reply.body),
        serde_json::json!({"cursor": "5", "users": [2, 7]})
    );
    assert_json_no_store(&reply);
    assert_eq!(server_changes(&reply), Ok(("5".into(), Some(vec![2, 7]))));
    // An unknown cursor: reset.
    let reply = world.answer(GateEndpoint::Changes, &server(Some("old")));
    assert_eq!(
        json(&reply.body),
        serde_json::json!({"cursor": "5", "reset": true})
    );
    assert_eq!(server_changes(&reply), Ok(("5".into(), None)));
}

#[test]
fn changes_empty_since_current_cursor() {
    let world = World::new();
    for since in [None, Some("")] {
        let reply = world.answer(GateEndpoint::Changes, &server(since));
        assert_eq!(reply.status, 200);
        assert_eq!(
            json(&reply.body),
            serde_json::json!({"cursor": "5", "users": []}),
            "{since:?}"
        );
        assert_eq!(server_changes(&reply), Ok(("5".into(), Some(vec![]))));
    }
}

#[test]
fn changes_unbound_reset() {
    let mut world = World::new();
    world.changes = None;
    for since in [None, Some(""), Some("3"), Some("0")] {
        let reply = world.answer(GateEndpoint::Changes, &server(since));
        assert_eq!(reply.status, 200);
        assert_eq!(
            json(&reply.body),
            serde_json::json!({"cursor": "0", "reset": true})
        );
        assert_eq!(server_changes(&reply), Ok(("0".into(), None)));
    }
}

#[test]
fn changes_from_a_client_address_404() {
    let world = World::new();
    for method in ["GET", "POST", "HEAD"] {
        let request = GateRequest {
            method,
            cookie: None,
            since: Some("3"),
            from_server: false,
        };
        assert_error(
            &world.answer(GateEndpoint::Changes, &request),
            404,
            "rest_no_route",
        );
    }
    assert!(world.changes.as_ref().unwrap().asked.borrow().is_empty());
}

// ---- Methods -----------------------------------------------------------------------------------------------------

#[test]
fn post_is_405() {
    let world = World::new();
    let cookie = format!("{CARRIER}=jwt.7.s1");
    for endpoint in [
        GateEndpoint::Site,
        GateEndpoint::Session,
        GateEndpoint::Changes,
    ] {
        for method in ["POST", "PUT", "DELETE", "HEAD", "get"] {
            let request = GateRequest {
                method,
                cookie: Some(&cookie),
                since: None,
                from_server: true,
            };
            let reply = world.answer(endpoint, &request);
            assert_error(&reply, 405, "ss_admin_method_not_allowed");
            assert_eq!(
                header(&reply, "Allow"),
                Some("GET"),
                "{endpoint:?} {method}"
            );
        }
    }
    for which in [Probe::Live, Probe::Ready, Probe::Version] {
        let reply = probe(&world.ports(), which, "POST");
        assert_error(&reply, 405, "ss_admin_method_not_allowed");
        assert_eq!(header(&reply, "Allow"), Some("GET, HEAD"));
        assert_eq!(
            probe(&world.ports(), which, "HEAD").status / 100,
            2,
            "{which:?}"
        );
    }
}

// ---- Probes ------------------------------------------------------------------------------------------------------

#[test]
fn readyz_ok() {
    let world = World::new();
    // Installed or not, the database answered.
    for siteurl in [None, Some("https://site.test")] {
        *world.options.siteurl.borrow_mut() = siteurl.map(Into::into);
        let reply = ready(&world.ports());
        assert_eq!(reply.status, 200);
        assert_eq!(json(&reply.body), serde_json::json!({"status": "ok"}));
        assert_json_no_store(&reply);
        assert_eq!(header(&reply, "Retry-After"), None);
    }
    assert_eq!(probe(&world.ports(), Probe::Ready, "GET").status, 200);
    let live = probe(&world.ports(), Probe::Live, "GET");
    assert_eq!(json(&live.body), serde_json::json!({"status": "ok"}));
}

#[test]
fn readyz_database_down_503() {
    let world = World::new();
    world.options.down.set(true);
    let reply = ready(&world.ports());
    assert_eq!(reply.status, 503);
    // No reason: the probe is public.
    assert_eq!(
        json(&reply.body),
        serde_json::json!({"status": "unavailable"})
    );
    assert_eq!(header(&reply, "Retry-After"), Some("5"));
    assert_json_no_store(&reply);
    // Options that still read (a cache, or WordPress's get_option() swallowing the error) do not make it ready: the
    // database itself must answer.
    world.options.down.set(false);
    world.database.0.set(false);
    let reply = ready(&world.ports());
    assert_eq!(reply.status, 503);
    assert_eq!(
        json(&reply.body),
        serde_json::json!({"status": "unavailable"})
    );
    assert_eq!(probe(&world.ports(), Probe::Ready, "GET").status, 503);
}

#[test]
fn paths_under_a_mount() {
    assert_eq!(mount_path("/healthz", "/"), Some("/healthz"));
    assert_eq!(mount_path("/healthz", ""), Some("/healthz"));
    assert_eq!(
        mount_path("/admin-api/healthz", "/admin-api/"),
        Some("/healthz")
    );
    assert_eq!(
        mount_path("/admin-api/ss-admin-api/v1/gate/site", "/admin-api/"),
        Some(GATE_SITE_PATH)
    );
    assert_eq!(mount_path("/admin-api", "/admin-api/"), Some(""));
    // Exact and case-sensitive; never another mount that merely starts the same.
    assert_eq!(mount_path("/healthz", "/admin-api/"), None);
    assert_eq!(mount_path("/Admin-api/healthz", "/admin-api/"), None);
    assert_eq!(mount_path("/admin-apix/healthz", "/admin-api/"), None);
    assert_eq!(mount_path("//admin-api/healthz", "/admin-api/"), None);
}

#[test]
fn versionz_uses_injected_version() {
    let world = World::new();
    let reply = version(&world.ports());
    assert_eq!(reply.status, 200);
    assert_eq!(
        json(&reply.body),
        serde_json::json!({"speedyspec": "9.8.7"})
    );
    assert_json_no_store(&reply);
    let fired = world.hooks.fired.borrow();
    assert_eq!(fired.len(), 1);
    assert_eq!(fired[0].0, VERSIONZ_FILTER);
    assert_eq!(VERSIONZ_FILTER, "speedyspec_versionz");
    drop(fired);

    // Filtered to nothing, or to anything but a map of scalars: 204, no body.
    for filtered in [
        Value::Map(Default::default()),
        Value::Bool(false),
        Value::Null,
        Value::from("1.0"),
        Value::List(vec![Value::from("a")]),
        Value::map([("nested", Value::map([("a", Value::Int(1))]))]),
        Value::map([("none", Value::Null)]),
    ] {
        world
            .hooks
            .filters
            .borrow_mut()
            .insert(VERSIONZ_FILTER.into(), filtered.clone());
        let reply = version(&world.ports());
        assert_eq!(reply.status, 204, "{filtered:?}");
        assert_eq!(reply.body, Value::Null);
        assert_eq!(header(&reply, "Cache-Control"), Some("no-store"));
    }
    let replaced = Value::map([
        ("build", Value::from("abc")),
        ("n", Value::Int(2)),
        ("ok", Value::Bool(true)),
    ]);
    world
        .hooks
        .filters
        .borrow_mut()
        .insert(VERSIONZ_FILTER.into(), replaced);
    let reply = version(&world.ports());
    assert_eq!(reply.status, 200);
    assert_eq!(
        json(&reply.body),
        serde_json::json!({"build": "abc", "n": 2, "ok": true})
    );
}

// ---- The server's parsers (copied shapes from speedyspec-server's FastCgiGateCalls) -------------------------------

/// The JSON a reply's body is sent as.
fn body_json(reply: &AdminReply) -> serde_json::Value {
    json(&reply.body)
}

/// `FastCgiGateCalls::site`: a 200 with boolean `installed` and `maintenance`.
fn server_site_state(reply: &AdminReply) -> Result<(bool, bool), String> {
    if reply.status != 200 {
        return Err(format!("site state answered {}", reply.status));
    }
    let body = body_json(reply);
    match (body["installed"].as_bool(), body["maintenance"].as_bool()) {
        (Some(installed), Some(maintenance)) => Ok((installed, maintenance)),
        _ => Err("site state needs boolean installed and maintenance".into()),
    }
}

/// `read_session`: signed in only for a 200 naming a positive integer user id; `pages` a list of strings.
fn server_session(reply: &AdminReply) -> Option<(u64, Vec<String>)> {
    if reply.status != 200 {
        return None;
    }
    let body = body_json(reply);
    let user = body["user"]["id"].as_u64().filter(|id| *id > 0)?;
    let pages = body["pages"]
        .as_array()
        .filter(|list| list.iter().all(serde_json::Value::is_string))
        .map(|list| {
            list.iter()
                .filter_map(|p| p.as_str().map(str::to_owned))
                .collect()
        })
        .unwrap_or_default();
    Some((user, pages))
}

/// `read_changes`: a string cursor, then `reset: true`, else `users`, a list of ids (`None` is a reset).
fn server_changes(reply: &AdminReply) -> Result<(String, Option<Vec<u64>>), String> {
    if reply.status != 200 {
        return Err(format!("changes answered {}", reply.status));
    }
    let value = body_json(reply);
    let cursor = value["cursor"]
        .as_str()
        .ok_or("changes needs a string cursor")?
        .to_owned();
    if value["reset"].as_bool() == Some(true) {
        return Ok((cursor, None));
    }
    let users = value["users"]
        .as_array()
        .and_then(|list| {
            list.iter()
                .map(serde_json::Value::as_u64)
                .collect::<Option<Vec<u64>>>()
        })
        .ok_or("changes needs users, a list of ids, or reset")?;
    Ok((cursor, Some(users)))
}

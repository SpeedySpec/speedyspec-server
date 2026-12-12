//! The router over fakes for every port: the manifest's shape, registered pages (data, redirects, help, refusals with
//! the classic screen's message), importer and classic screens (with `legacy.screen` for plugin pages, Ruling R1),
//! the version and its fingerprint, and the import map's URLs (Ruling R5).

#[macro_use]
#[path = "support/stubs.rs"]
mod stubs;
#[path = "support/i18n.rs"]
mod i18n_support;
#[path = "support/meta.rs"]
mod meta_support;

use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, HashMap};
use std::rc::Rc;

use speedyspec_admin::{MemoryPageRegistry, MemoryRouteRegistry, RedirectHelpers};
use speedyspec_admin_contracts::{
    AdminCall, AdminContext, AdminError, AdminPage, AdminPath, AdminReply, AdminRoute,
    CapturedAssets, CapturedOutput, ClassicAdmin, ClassicEnvironment, ComponentId,
    ComponentReplacement, ContractId, FormPost, HelpTab, Interrupted, MenuEntry, MenuPlacement,
    MenuSource, PageData, PageDataSource, PageRegistry, RouteHandler, RouteName, RouteRegistry,
    ScreenEntry, ScreenScope, SlotModule,
};
use speedyspec_admin_shell::{
    DataExitAnswer, DatabaseHealth, ROUTER, ResponseCookies, ShellFailure, ShellHelpers,
    ShellHooks, ShellPorts, shell_operations, shell_registrar,
};
use speedyspec_operation_contracts::{Identity, Kind, Value};
use speedyspec_php_serialize::PhpValue;
use speedyspec_rest_contracts::RestMethod;
use speedyspec_wp_hooks_contracts::HookValue;
use speedyspec_wp_options_contracts::{Options, OptionsError};
use speedyspec_wp_scripts_contracts::ScriptModules;
use speedyspec_wp_users_contracts::{
    Redacted, User, UserError, UserField, UserId, UserProfiles, Users,
};

const SITE: &str = "https://site.test";

thread_local! {
    /// What the router read or ran, in order: plugin code, filters and option reads, as the reference's hook order.
    static LOG: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
}

fn log(what: impl Into<String>) {
    LOG.with(|l| l.borrow_mut().push(what.into()));
}

fn take_log() -> Vec<String> {
    LOG.with(|l| std::mem::take(&mut *l.borrow_mut()))
}

// ---- Fakes -------------------------------------------------------------------------------------------------------

/// User 7 has the capabilities granted; nobody else has any.
#[derive(Default)]
struct FakeIdentity {
    caps: RefCell<Vec<String>>,
}

impl Identity for FakeIdentity {
    fn can(&self, user: Option<u64>, capability: &str, _: &[Value]) -> bool {
        user == Some(7) && self.caps.borrow().iter().any(|c| c == capability)
    }
}

#[derive(Default)]
struct FakeOptions {
    values: RefCell<HashMap<String, HookValue>>,
    writes: RefCell<Vec<String>>,
    /// Every write attempted, refused or not.
    attempts: RefCell<Vec<String>>,
    /// Whether a write fails, as a read-only session's INSERT or UPDATE does.
    refuse_writes: Cell<bool>,
}

impl Options for FakeOptions {
    fn get_option(
        &self,
        name: &str,
        default: Option<HookValue>,
    ) -> Result<HookValue, OptionsError> {
        log(format!("option:{name}"));
        Ok(self
            .values
            .borrow()
            .get(name)
            .cloned()
            .or(default)
            .unwrap_or(HookValue::Bool(false)))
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
    fn update_option(
        &self,
        name: &str,
        value: HookValue,
        autoload: HookValue,
    ) -> Result<bool, OptionsError> {
        assert!(matches!(autoload, HookValue::Bool(false)), "not autoloaded");
        self.attempts.borrow_mut().push(name.to_owned());
        if self.refuse_writes.get() {
            return Err(OptionsError::Db("read-only session".into()));
        }
        self.writes.borrow_mut().push(name.to_owned());
        self.values.borrow_mut().insert(name.to_owned(), value);
        Ok(true)
    }
    fn delete_option(&self, _: &str) -> Result<bool, OptionsError> {
        unimplemented!()
    }
}

/// A `wp_users` row whose display name is `User {id}`.
fn row(id: i64) -> User {
    User {
        id: UserId(id),
        login: format!("user{id}").into_bytes(),
        pass: Redacted::new(Vec::new()),
        nicename: format!("user{id}").into_bytes(),
        email: Vec::new(),
        url: Vec::new(),
        registered: Vec::new(),
        activation_key: Redacted::new(Vec::new()),
        status: 0,
        display_name: format!("User {id}").into_bytes(),
        spam: None,
        deleted: None,
        extra: Vec::new(),
    }
}

/// Every user exists; the shell looks one up by its id.
struct FakeUsers;

impl Users for FakeUsers {
    fn data_by(&self, _: &PhpValue, _: &PhpValue) -> Result<Option<PhpValue>, UserError> {
        unimplemented!()
    }
    fn user_by(&self, field: UserField, value: &[u8]) -> Result<Option<User>, UserError> {
        assert_eq!(field, UserField::Id);
        let id = std::str::from_utf8(value).unwrap().parse().unwrap();
        Ok(Some(row(id)))
    }
}

struct FakeProfiles;

impl UserProfiles for FakeProfiles {
    fn user_locale(&self, _: UserId) -> Result<String, UserError> {
        log("user_locale");
        Ok("de_DE".into())
    }
    fn avatar_url(&self, user: UserId) -> Result<String, UserError> {
        Ok(format!("https://avatar.test/{}", user.0))
    }
    fn user_setting(&self, _: UserId, _: &str) -> Result<Option<String>, UserError> {
        Ok(None)
    }
    fn set_user_setting(&self, _: UserId, _: &str, _: Option<&str>) -> Result<bool, UserError> {
        Ok(true)
    }
}

/// The classic menu: Dashboard, and Tools with one child.
struct FakeMenu;

fn entry(path: &str, label: &str, capability: &str, children: Vec<MenuEntry>) -> MenuEntry {
    MenuEntry {
        path: AdminPath::new(path).unwrap(),
        label: label.into(),
        icon: None,
        count: None,
        capability: capability.into(),
        position: None,
        children,
    }
}

impl MenuSource for FakeMenu {
    fn entries(&self, _: Option<u64>) -> Result<Vec<MenuEntry>, AdminError> {
        Ok(vec![
            entry("index.php", "Dashboard", "read", vec![]),
            entry(
                "tools.php",
                "Tools",
                "read",
                vec![entry("tools.php", "Available Tools", "read", vec![])],
            ),
        ])
    }
}

/// `admin_page_access_denied` answers what the test set; entering is recorded.
#[derive(Default)]
struct FakeClassic {
    denied: RefCell<Option<Interrupted>>,
    entered: RefCell<Vec<ScreenEntry>>,
    fired: RefCell<Vec<String>>,
}

struct FakeScope(Rc<FakeClassic>);

impl ScreenScope for FakeScope {
    fn set_screen(&self) -> Result<(), AdminError> {
        Ok(())
    }
    fn capture_action_stopping(
        &self,
        _: &str,
        _: &[Value],
    ) -> (Vec<CapturedOutput>, Option<Interrupted>) {
        unimplemented!()
    }
    fn do_action(&self, hook: &str, _: &[Value]) -> Result<String, Interrupted> {
        log(hook);
        self.0.fired.borrow_mut().push(hook.to_owned());
        match self.0.denied.borrow().clone() {
            Some(interrupted) => Err(interrupted),
            None => Ok("printed and discarded".into()),
        }
    }
    fn capture_action(&self, _: &str, _: &[Value], _: &[&str]) -> Vec<CapturedOutput> {
        unimplemented!()
    }
    fn exited(&self) -> bool {
        false
    }
    fn capture_assets(&self, _: &mut dyn FnMut()) -> CapturedAssets {
        unimplemented!()
    }
    fn call_page(&self, _: &str) -> Result<String, Interrupted> {
        unimplemented!()
    }
}

struct Environment(Rc<FakeClassic>);

impl ClassicEnvironment for Environment {
    fn enter(
        &self,
        entry: &ScreenEntry,
        post: Option<&FormPost>,
    ) -> Result<Box<dyn ScreenScope>, AdminError> {
        assert!(post.is_none(), "a read");
        self.0.entered.borrow_mut().push(entry.clone());
        Ok(Box::new(FakeScope(self.0.clone())))
    }
}

/// Classic screens and importers by path.
#[derive(Default)]
struct FakeClassicAdmin {
    legacy: RefCell<HashMap<String, Value>>,
    importers: RefCell<HashMap<String, Value>>,
}

impl ClassicAdmin for FakeClassicAdmin {
    fn plugin_page_hook(&self, _: &str, _: &str) -> Option<String> {
        unimplemented!()
    }
    fn user_can_access(&self, _: &AdminPath, _: Option<u64>) -> bool {
        panic!("never the router's existence or capability check")
    }
    fn page_title(&self) -> String {
        unimplemented!()
    }
    fn page_parent(&self) -> Option<String> {
        unimplemented!()
    }
    fn resolve_legacy(&self, path: &str, user: Option<u64>) -> Option<Value> {
        assert_eq!(user, Some(7));
        self.legacy.borrow().get(path).cloned()
    }
    fn importer_screen(&self, path: &str) -> Option<Value> {
        self.importers.borrow().get(path).cloned()
    }
}

/// Module URLs on the site, a CDN, or nowhere.
struct FakeModules;

impl ScriptModules for FakeModules {
    fn urls(&self, ids: &[String]) -> BTreeMap<String, String> {
        ids.iter()
            .filter(|id| id.as_str() != "unknown")
            .map(|id| {
                let url = if id.starts_with("cdn/") {
                    format!("https://cdn.test/{id}.js")
                } else {
                    format!("{SITE}/wp-content/plugins/{id}.js?ver=1")
                };
                (id.clone(), url)
            })
            .collect()
    }
}

/// `wp_kses()` as far as the tests read it: a tag that is not allowed is removed, its text kept; `<script>`'s text
/// too.
fn kses_filter(html: &str, allowed: &[&str]) -> String {
    let mut out = String::new();
    let mut rest = html;
    while let Some(open) = rest.find('<') {
        out.push_str(&rest[..open]);
        let Some(close) = rest[open..].find('>') else {
            break;
        };
        let tag = &rest[open + 1..open + close];
        let name = tag
            .trim_start_matches('/')
            .split([' ', '/'])
            .next()
            .unwrap_or("");
        if allowed.contains(&name) {
            out.push_str(&rest[open..=open + close]);
        }
        rest = &rest[open + close + 1..];
    }
    out.push_str(rest);
    out
}

/// A `wp_kses()` call: the HTML, and each allowed element with its attributes.
type KsesCall = (String, Vec<(String, Vec<String>)>);

#[derive(Default)]
struct FakeHelpers {
    admin_origin: RefCell<Option<String>>,
    uuids: Cell<u32>,
    /// `wp_generate_uuid4()` failing: `""` every time.
    uuid_fails: Cell<bool>,
    refuses: Cell<bool>,
    kses_calls: RefCell<Vec<KsesCall>>,
    exit_answers: RefCell<Vec<Option<DataExitAnswer>>>,
}

impl RedirectHelpers for FakeHelpers {
    fn admin_url(&self) -> String {
        format!("{SITE}/wp-admin/")
    }
    fn validate_redirect(&self, url: &str) -> String {
        url.to_owned()
    }
}

impl ShellHelpers for FakeHelpers {
    fn translate(&self, text: &str) -> String {
        text.to_owned()
    }
    fn strip_tags(&self, s: &str) -> String {
        kses_filter(s, &[]).trim().to_owned()
    }
    fn home_url(&self, path: &str) -> String {
        log("home_url");
        format!("{SITE}{path}")
    }
    fn is_rtl(&self) -> bool {
        false
    }
    fn timezone_string(&self) -> String {
        "Europe/Berlin".into()
    }
    fn add_query_arg(&self, _: &str, _: &str, _: &str) -> String {
        unimplemented!()
    }
    fn remove_query_args(&self, _: &[&str], _: &str) -> String {
        unimplemented!()
    }
    fn kses_post(&self, html: &str) -> String {
        log("kses_post");
        kses_filter(html, &["p", "a", "strong", "em"])
    }
    fn kses(&self, html: &str, allowed: &[(&str, &[&str])]) -> String {
        self.kses_calls.borrow_mut().push((
            html.to_owned(),
            allowed
                .iter()
                .map(|(tag, attrs)| {
                    (
                        (*tag).to_owned(),
                        attrs.iter().map(|a| (*a).to_owned()).collect(),
                    )
                })
                .collect(),
        ));
        let tags: Vec<&str> = allowed.iter().map(|(tag, _)| *tag).collect();
        kses_filter(html, &tags)
    }
    fn cookie_hash(&self) -> String {
        unimplemented!()
    }
    fn cookie_path(&self) -> String {
        unimplemented!()
    }
    fn is_ssl(&self) -> bool {
        true
    }
    fn post_type_meta_caps(&self) -> Vec<String> {
        unimplemented!()
    }
    fn html_entity_decode(&self, _: &str) -> String {
        unimplemented!()
    }
    fn admin_url_to(&self, _: &str) -> String {
        unimplemented!()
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
        unimplemented!()
    }
    fn set_current_user(&self, _: UserId) {
        unimplemented!()
    }
    fn authenticated_app_password(&self) -> Option<String> {
        unimplemented!()
    }
    fn admin_email_verification(&self, _: &str) -> Value {
        unimplemented!()
    }
    fn now(&self) -> i64 {
        unimplemented!()
    }
    fn maintenance_started(&self) -> Option<i64> {
        unimplemented!()
    }
    fn site_url(&self) -> String {
        SITE.into()
    }
    fn admin_origin(&self) -> Option<String> {
        self.admin_origin.borrow().clone()
    }
    fn uuid4(&self) -> String {
        if self.uuid_fails.get() {
            return String::new();
        }
        self.uuids.set(self.uuids.get() + 1);
        format!("uuid-{}", self.uuids.get())
    }
    fn page_screen(&self, lookup: &str, context: AdminContext) -> ScreenEntry {
        ScreenEntry {
            screen_id: format!("{}-{}", lookup.trim_end_matches(".php"), context.as_str()),
            query: BTreeMap::new(),
            pagenow: Some(lookup.into()),
            hook_suffix: Some(lookup.into()),
            plugin_page: None,
            title: None,
            parent_file: None,
            submenu_file: None,
            typenow: None,
            page_hook: None,
        }
    }
    fn menu_refuses_screen(&self, _: &str, _: AdminContext) -> bool {
        self.refuses.get()
    }
    fn set_data_exit_answer(&self, answer: Option<DataExitAnswer>) {
        self.exit_answers.borrow_mut().push(answer);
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
    helper_stubs!();
    fn take_failure(&self) -> Option<ShellFailure> {
        None
    }
}

struct Unused;

impl ShellHooks for Unused {
    fn apply_filters(&self, _: &str, _: &[Value]) -> Result<Value, ShellFailure> {
        unimplemented!()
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

impl ResponseCookies for Unused {
    fn set_cookie(&self, _: &str) {
        unimplemented!()
    }
}

impl DatabaseHealth for Unused {
    fn answers(&self) -> bool {
        true
    }
}

/// A data callback's answer, and the calls it was given.
struct FakeData {
    reply: AdminReply,
    calls: RefCell<Vec<AdminCall>>,
}

impl PageDataSource for FakeData {
    fn data(&self, call: &AdminCall) -> Result<AdminReply, AdminError> {
        log("data_callback");
        self.calls.borrow_mut().push(call.clone());
        Ok(self.reply.clone())
    }
}

/// A data source that fails.
struct FailingData;

impl PageDataSource for FailingData {
    fn data(&self, _: &AdminCall) -> Result<AdminReply, AdminError> {
        Err(AdminError::Handler {
            code: "boom".into(),
            message: "boom".into(),
            status: 500,
        })
    }
}

// ---- The world ---------------------------------------------------------------------------------------------------

struct World {
    identity: Rc<FakeIdentity>,
    pages: Rc<MemoryPageRegistry>,
    routes: Rc<MemoryRouteRegistry>,
    options: Rc<FakeOptions>,
    classic: Rc<FakeClassic>,
    classic_admin: Rc<FakeClassicAdmin>,
    helpers: Rc<FakeHelpers>,
    users: bool,
    profiles: bool,
    modules: bool,
    multisite: bool,
    read_only: Rc<Cell<bool>>,
}

impl World {
    fn new() -> Rc<World> {
        let identity = Rc::new(FakeIdentity::default());
        identity
            .caps
            .borrow_mut()
            .extend(["read".to_owned(), "manage_options".to_owned()]);
        Rc::new(World {
            identity,
            pages: Rc::new(MemoryPageRegistry::new()),
            routes: Rc::new(MemoryRouteRegistry::new()),
            options: Rc::new(FakeOptions::default()),
            classic: Rc::new(FakeClassic::default()),
            classic_admin: Rc::new(FakeClassicAdmin::default()),
            helpers: Rc::new(FakeHelpers::default()),
            users: true,
            profiles: true,
            modules: true,
            multisite: false,
            read_only: Rc::new(Cell::new(false)),
        })
    }

    fn ports(&self) -> ShellPorts {
        ShellPorts {
            identity: self.identity.clone(),
            pages: self.pages.clone(),
            routes: self.routes.clone(),
            menu: Rc::new(FakeMenu),
            options: self.options.clone(),
            meta: Rc::new(meta_support::UnusedMeta),
            users: self.users.then(|| Rc::new(FakeUsers) as Rc<dyn Users>),
            profiles: self
                .profiles
                .then(|| Rc::new(FakeProfiles) as Rc<dyn UserProfiles>),
            capabilities: None,
            user_sites: None,
            auth: None,
            tokens: None,
            changes: None,
            nonces: None,
            sites: None,
            settings_allowed: None,
            settings_errors: None,
            text_domains: None,
            translation_files: Rc::new(i18n_support::UnusedFiles),
            screens: None,
            scripts: None,
            styles: None,
            modules: self
                .modules
                .then(|| Rc::new(FakeModules) as Rc<dyn ScriptModules>),
            classic: Rc::new(Environment(self.classic.clone())),
            classic_admin: self.classic_admin.clone(),
            cookies: Rc::new(Unused),
            helpers: self.helpers.clone(),
            hooks: Rc::new(Unused),
            multisite: self.multisite,
            runtime_version: "0.0.0-test",
            database: Rc::new(Unused),
            members: None,
            token_scopes: None,
            read_only: {
                let read_only = self.read_only.clone();
                Rc::new(move || read_only.get())
            },
        }
    }

    /// `GET router` with `query`, as `user`, through the route the registrar registers and the operation's handler.
    fn get(self: &Rc<Self>, user: Option<u64>, query: &[(&str, &str)]) -> AdminReply {
        let routes = MemoryRouteRegistry::new();
        let world = self.clone();
        shell_registrar(Rc::new(move || world.ports()))(self.pages.as_ref(), &routes);
        let route: AdminRoute = routes
            .routes()
            .into_iter()
            .find(|r| r.name.as_str() == ROUTER)
            .expect("the router route");
        assert_eq!(route.route, "/router");
        assert_eq!(route.methods, vec![RestMethod::Get]);
        assert_eq!(
            route.hooks,
            vec!["admin_menu", "_admin_menu", "admin_page_access_denied"]
        );
        let RouteHandler::Operation(name) = &route.handler else {
            panic!("an operation route");
        };
        let world = self.clone();
        let operation = shell_operations(Rc::new(move || world.ports()))
            .into_iter()
            .find(|o| o.spec.name.as_str() == name)
            .expect("the router operation");
        assert_eq!(operation.spec.kind, Kind::Query);
        assert!(operation.spec.exposed_on("rest"));
        assert!(!operation.spec.exposed_on("abilities"));
        assert!(!operation.spec.exposed_on("xmlrpc"));
        let call = AdminCall {
            route: RouteName::new(ROUTER).unwrap(),
            method: RestMethod::Get,
            path_params: BTreeMap::new(),
            query: query
                .iter()
                .map(|(k, v)| ((*k).to_owned(), Value::from(*v)))
                .collect(),
            body: Value::Map(Default::default()),
            user,
            headers: BTreeMap::new(),
            raw_body: Vec::new(),
        };
        match operation.handler.handle(&call) {
            Ok(reply) => reply,
            Err(AdminError::Handler {
                code,
                message,
                status,
            }) => AdminReply {
                status,
                body: Value::map([
                    ("code", Value::from(code)),
                    ("message", Value::from(message)),
                ]),
                headers: Vec::new(),
            },
            Err(other) => panic!("{other:?}"),
        }
    }

    fn register(&self, page: AdminPage) {
        self.pages.register(page).unwrap();
    }
}

fn page(path: &str, capability: &str, component: &str) -> AdminPage {
    AdminPage {
        path: AdminPath::new(path).unwrap(),
        title: format!("<em>{path}</em>"),
        capability: capability.into(),
        capability_filter: None,
        component: ComponentId::new(component).unwrap(),
        module: None,
        menu: None,
        menu_current: None,
        text_domains: vec!["default".into()],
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

fn json(value: &Value) -> String {
    format!("{value:?}")
}

fn get<'a>(value: &'a Value, path: &[&str]) -> &'a Value {
    path.iter().fold(value, |v, key| {
        v.get(key)
            .unwrap_or_else(|| panic!("{key} missing in {}", json(value)))
    })
}

fn empty_map() -> Value {
    Value::map(Vec::<(String, Value)>::new())
}

// ---- Tests -------------------------------------------------------------------------------------------------------

#[test]
fn signed_out_401() {
    let world = World::new();
    let reply = world.get(None, &[]);
    assert_eq!(reply.status, 401);
    assert_eq!(
        get(&reply.body, &["code"]),
        &Value::from("rest_not_logged_in")
    );
    assert_eq!(
        get(&reply.body, &["message"]),
        &Value::from("You are not currently logged in.")
    );
}

#[test]
fn manifest_shape() {
    let world = World::new();
    world.options.values.borrow_mut().extend([
        ("date_format".to_owned(), HookValue::Str("j. F Y".into())),
        ("time_format".to_owned(), HookValue::Str("H:i".into())),
        ("start_of_week".to_owned(), HookValue::Str("1".into())),
    ]);
    let reply = world.get(Some(7), &[]);
    assert_eq!(reply.status, 200, "{}", json(&reply.body));
    let Value::Map(body) = &reply.body else {
        panic!()
    };
    let keys: Vec<&str> = body.keys().map(String::as_str).collect();
    assert_eq!(
        keys,
        [
            "apiVersion",
            "version",
            "locale",
            "user",
            "homeUrl",
            "importMap",
            "menu",
            "replacements",
            "slots",
            "features"
        ]
    );
    assert_eq!(body["apiVersion"], Value::Int(1));
    assert!(matches!(&body["version"], Value::String(v) if v.len() == 6));
    assert_eq!(
        body["locale"],
        Value::map([
            ("code", Value::from("de_DE")),
            ("dir", Value::from("ltr")),
            ("timezone", Value::from("Europe/Berlin")),
            ("dateFormat", Value::from("j. F Y")),
            ("timeFormat", Value::from("H:i")),
            ("startOfWeek", Value::Int(1)),
        ])
    );
    assert_eq!(
        body["user"],
        Value::map([
            ("id", Value::Int(7)),
            ("name", Value::from("User 7")),
            ("avatar", Value::from("https://avatar.test/7")),
        ])
    );
    assert_eq!(body["homeUrl"], Value::from("https://site.test/"));
    // Empty maps are objects.
    assert_eq!(body["importMap"], Value::map([("imports", empty_map())]));
    assert_eq!(body["replacements"], empty_map());
    assert_eq!(body["slots"], empty_map());
    assert_eq!(body["features"], Value::List(vec![]));
    let Value::List(menu) = &body["menu"] else {
        panic!()
    };
    assert_eq!(menu.len(), 2);
    assert_eq!(get(&menu[1], &["path"]), &Value::from("tools.php"));
    assert_eq!(get(&menu[1], &["icon"]), &Value::from(""));
    assert!(!body.contains_key("page"));
    assert!(!body.contains_key("unavailable"));
}

#[test]
fn unbound_users_and_modules_are_unavailable() {
    let mut world = World::new();
    let world_mut = Rc::get_mut(&mut world).unwrap();
    world_mut.users = false;
    world_mut.profiles = false;
    Rc::get_mut(&mut world).unwrap().modules = false;
    let reply = world.get(Some(7), &[]);
    assert_eq!(reply.status, 200);
    assert_eq!(
        get(&reply.body, &["unavailable"]),
        &Value::List(vec![Value::from("users"), Value::from("scripts")])
    );
    assert_eq!(get(&reply.body, &["user", "name"]), &Value::from(""));
}

#[test]
fn replacements_and_slots() {
    let world = World::new();
    let contract = |c: &str| ComponentId::new(c).unwrap();
    for (module, priority) in [("acme/a", 10), ("acme/b", 5), ("acme/c", 10)] {
        world.pages.add_replacement(ComponentReplacement {
            contract: contract("core/dashboard"),
            module: module.into(),
            implements: "1.0".into(),
            priority,
        });
    }
    for (module, priority) in [("acme/late", 20), ("acme/early", 1), ("acme/also", 20)] {
        world.pages.add_slot_module(SlotModule {
            contract: ContractId::new("core/dashboard").unwrap(),
            slot: "after".into(),
            module: module.into(),
            priority,
        });
    }
    let reply = world.get(Some(7), &[]);
    assert_eq!(
        get(&reply.body, &["replacements"]),
        &Value::map([(
            "core/dashboard",
            Value::map([
                ("module", Value::from("acme/c")),
                ("implements", Value::from("1.0")),
                ("priority", Value::Int(10)),
            ])
        )])
    );
    let modules: Vec<Value> = ["acme/early", "acme/late", "acme/also"]
        .iter()
        .zip([1, 20, 20])
        .map(|(m, p)| Value::map([("module", Value::from(*m)), ("priority", Value::Int(p))]))
        .collect();
    assert_eq!(
        get(&reply.body, &["slots"]),
        &Value::map([(
            "core/dashboard",
            Value::map([("after", Value::List(modules))])
        )])
    );
    let imports = get(&reply.body, &["importMap", "imports"]);
    for module in ["acme/c", "acme/early", "acme/late", "acme/also"] {
        assert!(
            imports.get(module).is_some(),
            "{module} in {}",
            json(imports)
        );
    }
    assert!(imports.get("acme/a").is_none(), "only the winner");
}

#[test]
fn registered_page_with_data() {
    let world = World::new();
    let data = Rc::new(FakeData {
        reply: AdminReply::ok(Value::map([
            ("count", Value::Int(3)),
            ("menuCurrent", Value::from("edit.php")),
        ])),
        calls: RefCell::new(Vec::new()),
    });
    let mut acme = page("admin.php?page=acme", "manage_options", "acme/dashboard");
    acme.module = Some("acme/dashboard".into());
    acme.data = PageData::Source(data.clone());
    acme.menu = Some(MenuPlacement {
        parent: None,
        label: None,
        icon: None,
        position: None,
        current: Some(AdminPath::new("tools.php").unwrap()),
    });
    world.register(acme);
    let reply = world.get(Some(7), &[("path", "admin.php?page=acme&tab=2")]);
    assert_eq!(reply.status, 200, "{}", json(&reply.body));
    let page = get(&reply.body, &["page"]);
    let Value::Map(fields) = page else { panic!() };
    let keys: Vec<&str> = fields.keys().map(String::as_str).collect();
    assert_eq!(
        keys,
        [
            "path",
            "title",
            "component",
            "textDomains",
            "scriptTranslations",
            "data",
            "help",
            "menuCurrent",
            "module"
        ]
    );
    assert_eq!(fields["path"], Value::from("admin.php?page=acme&tab=2"));
    assert_eq!(fields["title"], Value::from("admin.php?page=acme"));
    assert_eq!(fields["component"], Value::from("acme/dashboard"));
    assert_eq!(fields["module"], Value::from("acme/dashboard"));
    assert_eq!(
        fields["data"],
        Value::map([
            ("count", Value::Int(3)),
            ("menuCurrent", Value::from("edit.php"))
        ])
    );
    // The data's menuCurrent wins over the registration's.
    assert_eq!(fields["menuCurrent"], Value::from("edit.php"));
    assert_eq!(
        fields["help"],
        Value::map([("tabs", Value::List(vec![])), ("sidebar", Value::Null)])
    );
    // The callback got the router's request.
    let calls = data.calls.borrow();
    assert_eq!(calls.len(), 1);
    assert_eq!(
        calls[0].query.get("path"),
        Some(&Value::from("admin.php?page=acme&tab=2"))
    );
    // An exiting callback would have answered the router's whole shape, with no data; then the answer is unset.
    let answers = world.helpers.exit_answers.borrow();
    assert_eq!(answers.len(), 2);
    let (status, exit) = answers[0].as_ref().expect("set before the callback")();
    assert_eq!(status, 200);
    assert_eq!(get(&exit, &["apiVersion"]), &Value::Int(1));
    assert_eq!(get(&exit, &["page", "data"]), &empty_map());
    assert_eq!(
        get(&exit, &["page", "menuCurrent"]),
        &Value::from("tools.php")
    );
    assert!(answers[1].is_none());
}

/// A page registered with `menu_current` and no menu placement (core's comment edit screen marks
/// `edit-comments.php`): the router answers it as `menuCurrent` when the data names none (the reference's
/// `get_menu_current()`), and with no `menu_current` at all, `null`.
#[test]
fn menu_current_without_a_menu_placement() {
    let world = World::new();
    let mut edit = page(
        "comment.php?action=editcomment",
        "read",
        "core/comment-edit",
    );
    edit.menu_current = Some(AdminPath::new("edit-comments.php").unwrap());
    world.register(edit);
    world.register(page("tools.php", "read", "core/tools"));
    let reply = world.get(Some(7), &[("path", "comment.php?action=editcomment&c=1")]);
    assert_eq!(reply.status, 200, "{}", json(&reply.body));
    assert_eq!(
        get(&reply.body, &["page", "menuCurrent"]),
        &Value::from("edit-comments.php")
    );
    let reply = world.get(Some(7), &[("path", "tools.php")]);
    assert_eq!(reply.status, 200, "{}", json(&reply.body));
    assert_eq!(get(&reply.body, &["page", "menuCurrent"]), &Value::Null);
}

#[test]
fn registered_page_forbidden_403_with_markup() {
    let world = World::new();
    world.register(page(
        "options-general.php",
        "manage_network",
        "core/settings-general",
    ));
    *world.classic.denied.borrow_mut() = Some(Interrupted::Died {
        message: "Nope <b>x</b><script>".into(),
        status: 403,
    });
    let reply = world.get(Some(7), &[("path", "options-general.php")]);
    assert_eq!(reply.status, 403);
    assert_eq!(get(&reply.body, &["code"]), &Value::from("rest_forbidden"));
    assert_eq!(
        get(&reply.body, &["message"]),
        &Value::from("Sorry, you are not allowed to access this page.")
    );
    assert_eq!(get(&reply.body, &["data", "status"]), &Value::Int(403));
    // The die's raw message through wp_kses() with the reference's elements: links (href), code, strong, em. `<b>`
    // is not one of them, so only its text stays, and the script goes.
    assert_eq!(
        get(&reply.body, &["data", "markup"]),
        &Value::from("Nope x")
    );
    let kses = world.helpers.kses_calls.borrow();
    assert_eq!(kses[0].0, "Nope <b>x</b><script>");
    let allowed: Vec<(String, Vec<String>)> = [
        ("a", vec!["href"]),
        ("code", vec![]),
        ("strong", vec![]),
        ("em", vec![]),
    ]
    .into_iter()
    .map(|(t, a)| (t.to_owned(), a.into_iter().map(str::to_owned).collect()))
    .collect();
    assert_eq!(kses[0].1, allowed);
    // The classic screen was entered as its GET and the hook fired there.
    assert_eq!(
        world.classic.entered.borrow()[0].screen_id,
        "options-general-site"
    );
    assert_eq!(*world.classic.fired.borrow(), ["admin_page_access_denied"]);
}

#[test]
fn forbidden_markup_from_the_menu_or_null() {
    let world = World::new();
    world.register(page(
        "options-general.php",
        "manage_network",
        "core/settings-general",
    ));
    // A redirecting callback is dropped; the menu refuses the screen.
    *world.classic.denied.borrow_mut() = Some(Interrupted::Redirect {
        location: "https://evil.test/".into(),
        status: 302,
    });
    world.helpers.refuses.set(true);
    let reply = world.get(Some(7), &[("path", "options-general.php")]);
    assert_eq!(
        get(&reply.body, &["data", "markup"]),
        &Value::from("Sorry, you are not allowed to access this page.")
    );
    // No message, and the menu lets the user in: null.
    *world.classic.denied.borrow_mut() = None;
    world.helpers.refuses.set(false);
    let reply = world.get(Some(7), &[("path", "options-general.php")]);
    assert_eq!(reply.status, 403);
    assert_eq!(get(&reply.body, &["data", "markup"]), &Value::Null);
}

#[test]
fn data_redirect_answer() {
    let world = World::new();
    let redirect = |to: &str| {
        Rc::new(FakeData {
            reply: AdminReply {
                status: 303,
                body: Value::map([("redirect", Value::from(to)), ("location", Value::Null)]),
                headers: Vec::new(),
            },
            calls: RefCell::new(Vec::new()),
        })
    };
    let mut tools = page("tools.php", "read", "core/tools");
    tools.data = PageData::Source(redirect("import.php?invalid=x"));
    world.register(tools);
    let reply = world.get(Some(7), &[("path", "tools.php")]);
    assert_eq!(
        get(&reply.body, &["page"]),
        &Value::map([
            ("path", Value::from("tools.php")),
            ("title", Value::from("tools.php")),
            ("component", Value::from("core/tools")),
            ("redirect", Value::from("import.php?invalid=x")),
            ("data", empty_map()),
        ])
    );
    // An unsafe path is never sent: the page answers with no data.
    let mut tools = page("tools.php", "read", "core/tools");
    tools.data = PageData::Source(redirect("//evil.test/x"));
    world.register(tools);
    let reply = world.get(Some(7), &[("path", "tools.php")]);
    assert_eq!(get(&reply.body, &["page", "data"]), &empty_map());
    assert!(get(&reply.body, &["page"]).get("redirect").is_none());
}

#[test]
fn legacy_plugin_page_names_screen() {
    let world = World::new();
    world.classic_admin.legacy.borrow_mut().insert(
        "admin.php?page=acme/settings.php".into(),
        Value::map([
            ("path", Value::from("admin.php?page=acme/settings.php")),
            ("title", Value::from("Acme <span>2</span>")),
            ("component", Value::from("core/legacy")),
            (
                "legacy",
                Value::map([(
                    "src",
                    Value::from("/wp-admin/admin.php?page=acme/settings.php"),
                )]),
            ),
        ]),
    );
    let reply = world.get(Some(7), &[("path", "admin.php?page=acme/settings.php")]);
    assert_eq!(reply.status, 200, "{}", json(&reply.body));
    assert_eq!(
        get(&reply.body, &["page"]),
        &Value::map([
            ("path", Value::from("admin.php?page=acme/settings.php")),
            ("title", Value::from("Acme 2")),
            ("component", Value::from("core/legacy")),
            ("textDomains", Value::List(vec![Value::from("default")])),
            ("data", empty_map()),
            (
                "legacy",
                Value::map([
                    (
                        "src",
                        Value::from("/wp-admin/admin.php?page=acme/settings.php")
                    ),
                    ("screen", Value::from("screens/acme%2Fsettings.php")),
                ])
            ),
        ])
    );
}

#[test]
fn legacy_core_page_src_kept() {
    let world = World::new();
    world.classic_admin.legacy.borrow_mut().insert(
        "tools.php".into(),
        Value::map([
            ("path", Value::from("tools.php")),
            ("title", Value::from("")),
            ("component", Value::from("core/legacy")),
            (
                "legacy",
                Value::map([("src", Value::from("/wp-admin/tools.php"))]),
            ),
        ]),
    );
    let reply = world.get(Some(7), &[("path", "tools.php")]);
    let page = get(&reply.body, &["page"]);
    assert_eq!(
        get(page, &["legacy"]),
        &Value::map([("src", Value::from("/wp-admin/tools.php"))])
    );
    // No title from the classic menu: the menu item's label.
    assert_eq!(get(page, &["title"]), &Value::from("Tools"));
    assert!(page.get("menuCurrent").is_none());
}

#[test]
fn importer_screens() {
    let world = World::new();
    world.classic_admin.importers.borrow_mut().extend([
        (
            "admin.php?import=rss".to_owned(),
            Value::map([
                ("path", Value::from("admin.php?import=rss")),
                ("title", Value::from("Import")),
                ("component", Value::from("core/legacy")),
                ("menuCurrent", Value::from("import.php")),
                (
                    "legacy",
                    Value::map([("src", Value::from("/wp-admin/admin.php?import=rss"))]),
                ),
            ]),
        ),
        (
            "admin.php?import=nope".to_owned(),
            Value::map([("redirect", Value::from("import.php?invalid=nope"))]),
        ),
        (
            "admin.php?import=denied".to_owned(),
            Value::map([
                ("code", Value::from("rest_forbidden")),
                (
                    "message",
                    Value::from("Sorry, you are not allowed to import content into this site."),
                ),
                (
                    "data",
                    Value::map([
                        ("status", Value::Int(403)),
                        (
                            "markup",
                            Value::from(
                                "Sorry, you are not allowed to import content into this site.",
                            ),
                        ),
                    ]),
                ),
            ]),
        ),
    ]);
    let reply = world.get(Some(7), &[("path", "admin.php?import=rss")]);
    let page = get(&reply.body, &["page"]);
    assert_eq!(get(page, &["menuCurrent"]), &Value::from("import.php"));
    assert_eq!(
        get(page, &["legacy"]),
        &Value::map([("src", Value::from("/wp-admin/admin.php?import=rss"))])
    );
    let reply = world.get(Some(7), &[("path", "admin.php?import=nope")]);
    assert_eq!(
        get(&reply.body, &["page"]),
        &Value::map([
            ("path", Value::from("admin.php?import=nope")),
            ("title", Value::from("Import")),
            ("component", Value::from("core/legacy")),
            ("redirect", Value::from("import.php?invalid=nope")),
            ("data", empty_map()),
        ])
    );
    let reply = world.get(Some(7), &[("path", "admin.php?import=denied")]);
    assert_eq!(reply.status, 403);
    assert_eq!(get(&reply.body, &["code"]), &Value::from("rest_forbidden"));
    assert_eq!(
        get(&reply.body, &["data", "markup"]),
        &Value::from("Sorry, you are not allowed to import content into this site.")
    );
}

#[test]
fn unknown_page_404() {
    let world = World::new();
    let reply = world.get(Some(7), &[("path", "nothing.php")]);
    assert_eq!(reply.status, 404);
    assert_eq!(
        get(&reply.body, &["code"]),
        &Value::from("rest_admin_page_not_found")
    );
    assert_eq!(
        get(&reply.body, &["message"]),
        &Value::from("The admin page does not exist.")
    );
}

#[test]
fn network_context_on_single_site_404() {
    let world = World::new();
    world.register(page("index.php", "read", "core/dashboard"));
    let reply = world.get(Some(7), &[("path", ""), ("context", "network")]);
    assert_eq!(reply.status, 404);
    assert_eq!(
        get(&reply.body, &["code"]),
        &Value::from("rest_admin_page_not_found")
    );
    // The site admin's dashboard is the empty path.
    let reply = world.get(Some(7), &[("path", "")]);
    assert_eq!(
        get(&reply.body, &["page", "path"]),
        &Value::from("index.php")
    );
    // A context that is none of the three is refused first.
    let reply = world.get(Some(7), &[("path", ""), ("context", "galaxy")]);
    assert_eq!(reply.status, 400);
    assert_eq!(
        get(&reply.body, &["code"]),
        &Value::from("rest_invalid_param")
    );
    assert_eq!(
        get(&reply.body, &["data", "params", "context"]),
        &Value::from("context is not one of site, network, and user.")
    );
}

#[test]
fn page_lookup_matches_as_the_registry() {
    let world = World::new();
    world.register(page("edit.php", "read", "core/posts"));
    world.register(page("edit.php?post_type=page", "read", "core/pages"));
    let mut legacy = page("upload.php", "read", "core/media");
    legacy.legacy_queries = vec![("mode".into(), Some("list".into()))];
    world.register(legacy);
    world
        .pages
        .unregister(&AdminPath::new("edit.php?post_type=product").unwrap());
    world.classic_admin.legacy.borrow_mut().extend(
        [
            "edit.php?post_type=product&paged=2",
            "edit.php?page=acme",
            "upload.php?mode=list",
        ]
        .map(|p| {
            (
                p.to_owned(),
                Value::map([
                    ("path", Value::from(p)),
                    ("title", Value::from("Classic")),
                    ("component", Value::from("core/legacy")),
                    (
                        "legacy",
                        Value::map([("src", Value::from(format!("/wp-admin/{p}")))]),
                    ),
                ]),
            )
        }),
    );
    let component = |path: &str| {
        get(
            &world.get(Some(7), &[("path", path)]).body,
            &["page", "component"],
        )
        .clone()
    };
    assert_eq!(
        component("edit.php?post_type=page&paged=2"),
        Value::from("core/pages")
    );
    assert_eq!(
        component("edit.php?post_type=post"),
        Value::from("core/posts")
    );
    // Unregistered more specifically, a plugin page under the file, a legacy query: the classic screen.
    assert_eq!(
        component("edit.php?post_type=product&paged=2"),
        Value::from("core/legacy")
    );
    assert_eq!(component("edit.php?page=acme"), Value::from("core/legacy"));
    assert_eq!(
        component("upload.php?mode=list"),
        Value::from("core/legacy")
    );
    assert_eq!(component("upload.php?mode=grid"), Value::from("core/media"));
}

#[test]
fn a_read_only_request_derives_its_version_without_writing() {
    // A read-only member (its connection, or the request's lock, P41): nothing stored and every write refused.
    let world = World::new();
    world.read_only.set(true);
    world.options.refuse_writes.set(true);
    world.register(page("tools.php", "read", "core/tools"));
    let reply = world.get(Some(7), &[]);
    assert_eq!(reply.status, 200, "{}", json(&reply.body));
    let version = get(&reply.body, &["version"]).clone();
    assert!(
        matches!(&version, Value::String(v) if v.len() == 6),
        "{version:?}"
    );
    assert!(
        world.options.attempts.borrow().is_empty(),
        "no write attempted: {:?}",
        world.options.attempts.borrow()
    );
    // Derived from the fingerprint, so it is the same on every request (and every replica) ...
    assert_eq!(get(&world.get(Some(7), &[]).body, &["version"]), &version);
    // ... and turns over when the structure changes.
    world.register(page("plugins.php", "read", "core/plugins"));
    assert_ne!(get(&world.get(Some(7), &[]).body, &["version"]), &version);
    assert!(world.options.attempts.borrow().is_empty());
}

#[test]
fn a_read_write_request_still_stores_the_version() {
    let world = World::new();
    let reply = world.get(Some(7), &[]);
    assert_eq!(reply.status, 200);
    let writes = world.options.writes.borrow().clone();
    assert!(
        writes.iter().any(|w| w == "wp_admin_router_version")
            && writes.iter().any(|w| w == "wp_admin_router_fingerprint"),
        "{writes:?}"
    );
}

#[test]
fn a_read_write_request_whose_write_fails_answers_500() {
    let world = World::new();
    world.options.refuse_writes.set(true);
    assert_eq!(world.get(Some(7), &[]).status, 500);
}

#[test]
fn version_bumps_when_fingerprint_changes() {
    let world = World::new();
    let version = |w: &Rc<World>| get(&w.get(Some(7), &[]).body, &["version"]).clone();
    let first = version(&world);
    // The first request stores the initial version, then the fingerprint, which bumps it.
    assert_ne!(first, Value::from("5f4840"));
    let writes = world.options.writes.borrow().len();
    assert_eq!(version(&world), first, "unchanged");
    assert_eq!(
        world.options.writes.borrow().len(),
        writes,
        "nothing written"
    );
    // A title is not structural.
    world.register(page("tools.php", "read", "core/tools"));
    let second = version(&world);
    assert_ne!(second, first);
    let mut retitled = page("tools.php", "read", "core/tools");
    retitled.title = "Werkzeuge".into();
    world.register(retitled);
    assert_eq!(version(&world), second);
    let mut moved = page("tools.php", "read", "core/tools");
    moved.capability = "manage_options".into();
    world.register(moved);
    assert_ne!(version(&world), second);
}

#[test]
fn imports_absolute_when_cross_origin() {
    let world = World::new();
    let mut acme = page("admin.php?page=acme", "read", "acme/dashboard");
    acme.module = Some("acme/dashboard".into());
    world.register(acme);
    let mut secret = page("admin.php?page=secret", "manage_network", "acme/secret");
    secret.module = Some("acme/secret".into());
    world.register(secret);
    world.pages.add_replacement(ComponentReplacement {
        contract: ComponentId::new("core/dashboard").unwrap(),
        module: "cdn/dash".into(),
        implements: "1".into(),
        priority: 1,
    });
    let imports = |w: &Rc<World>| get(&w.get(Some(7), &[]).body, &["importMap", "imports"]).clone();
    // The admin served elsewhere (Ruling R5): absolute.
    *world.helpers.admin_origin.borrow_mut() = Some("https://admin.elsewhere.test".into());
    assert_eq!(
        imports(&world),
        Value::map([
            (
                "acme/dashboard",
                Value::from("https://site.test/wp-content/plugins/acme/dashboard.js?ver=1")
            ),
            ("cdn/dash", Value::from("https://cdn.test/cdn/dash.js")),
        ])
    );
    // The admin on the site's own origin: root-relative, other hosts as they are.
    *world.helpers.admin_origin.borrow_mut() = Some(SITE.into());
    assert_eq!(
        imports(&world),
        Value::map([
            (
                "acme/dashboard",
                Value::from("/wp-content/plugins/acme/dashboard.js?ver=1")
            ),
            ("cdn/dash", Value::from("https://cdn.test/cdn/dash.js")),
        ])
    );
}

#[test]
fn help_kses() {
    let world = World::new();
    world.register(page("tools.php", "read", "core/tools"));
    let path = AdminPath::new("tools.php").unwrap();
    for (id, priority) in [("second", 20), ("first", 10)] {
        world.pages.add_help_tab(
            &path,
            HelpTab {
                id: id.into(),
                title: format!("<b>{id}</b>"),
                content: "<p>Hi <script>x</script><strong>there</strong></p>".into(),
                priority,
                context: AdminContext::Site,
            },
        );
    }
    world.pages.set_help_sidebar(
        &path,
        "<p>More <iframe>no</iframe></p>".into(),
        AdminContext::Site,
    );
    let reply = world.get(Some(7), &[("path", "tools.php?tab=x")]);
    let tab = |id: &str, priority: i64| {
        Value::map([
            ("id", Value::from(id)),
            ("title", Value::from(id)),
            ("content", Value::from("<p>Hi x<strong>there</strong></p>")),
            ("priority", Value::Int(priority)),
        ])
    };
    assert_eq!(
        get(&reply.body, &["page", "help"]),
        &Value::map([
            (
                "tabs",
                Value::List(vec![tab("first", 10), tab("second", 20)])
            ),
            ("sidebar", Value::from("<p>More no</p>")),
        ])
    );
}

/// The position of `what` in `log`.
fn at(log: &[String], what: &str) -> usize {
    log.iter()
        .position(|l| l == what)
        .unwrap_or_else(|| panic!("{what} not in {log:?}"))
}

#[test]
fn hook_order_as_the_reference() {
    let world = World::new();
    let mut tools = page("tools.php", "read", "core/tools");
    tools.data = PageData::Source(Rc::new(FakeData {
        reply: AdminReply::ok(Value::map([("a", Value::Int(1))])),
        calls: RefCell::new(Vec::new()),
    }));
    world.register(tools);
    world.pages.add_help_tab(
        &AdminPath::new("tools.php").unwrap(),
        HelpTab {
            id: "t".into(),
            title: "T".into(),
            content: "<p>c</p>".into(),
            priority: 10,
            context: AdminContext::Site,
        },
    );
    take_log();
    let reply = world.get(Some(7), &[("path", "tools.php")]);
    assert_eq!(reply.status, 200, "{}", json(&reply.body));
    let log = take_log();
    // The version is refreshed, then the page (data callback, then its help), then the manifest.
    let refreshed = at(&log, "option:wp_admin_router_fingerprint");
    let data = at(&log, "data_callback");
    let help = at(&log, "kses_post");
    let version = log
        .iter()
        .rposition(|l| l == "option:wp_admin_router_version")
        .unwrap();
    let order = [
        refreshed,
        data,
        help,
        version,
        at(&log, "user_locale"),
        at(&log, "option:date_format"),
        at(&log, "option:start_of_week"),
        at(&log, "home_url"),
    ];
    assert!(order.windows(2).all(|w| w[0] < w[1]), "{log:?}");
}

#[test]
fn refused_and_missing_pages_read_no_manifest() {
    let world = World::new();
    world.register(page(
        "options-general.php",
        "manage_network",
        "core/settings-general",
    ));
    take_log();
    let reply = world.get(Some(7), &[("path", "options-general.php")]);
    assert_eq!(reply.status, 403);
    let log = take_log();
    assert!(
        log.contains(&"admin_page_access_denied".to_owned()),
        "{log:?}"
    );
    for read in ["user_locale", "option:date_format", "home_url"] {
        assert!(
            !log.contains(&read.to_owned()),
            "{read} read on a 403: {log:?}"
        );
    }
    let reply = world.get(Some(7), &[("path", "nothing.php")]);
    assert_eq!(reply.status, 404);
    let log = take_log();
    assert!(!log.contains(&"user_locale".to_owned()), "{log:?}");
}

#[test]
fn redirect_reads_no_help() {
    let world = World::new();
    let mut tools = page("tools.php", "read", "core/tools");
    tools.data = PageData::Source(Rc::new(FakeData {
        reply: AdminReply {
            status: 303,
            body: Value::map([
                ("redirect", Value::from("import.php")),
                ("location", Value::Null),
            ]),
            headers: Vec::new(),
        },
        calls: RefCell::new(Vec::new()),
    }));
    world.register(tools);
    world.pages.set_help_sidebar(
        &AdminPath::new("tools.php").unwrap(),
        "<p>s</p>".into(),
        AdminContext::Site,
    );
    take_log();
    let reply = world.get(Some(7), &[("path", "tools.php")]);
    assert_eq!(
        get(&reply.body, &["page", "redirect"]),
        &Value::from("import.php")
    );
    assert!(!take_log().contains(&"kses_post".to_owned()));
}

#[test]
fn data_failures_give_empty_data() {
    let world = World::new();
    let plain_called = Rc::new(Cell::new(false));
    struct Plain(Rc<Cell<bool>>);
    impl speedyspec_admin_contracts::PlainRouteHandler for Plain {
        fn handle(&self, _: &AdminCall) -> Result<AdminReply, AdminError> {
            self.0.set(true);
            Ok(AdminReply::ok(Value::map([("secret", Value::Int(1))])))
        }
    }
    let route = |name: &str, handler: RouteHandler, capability: Option<&str>| AdminRoute {
        name: RouteName::new(name).unwrap(),
        route: format!("/{}", name.trim_start_matches("ss-admin-api/")),
        methods: vec![RestMethod::Get],
        handler,
        capability: capability.map(str::to_owned),
        hooks: vec![],
    };
    world
        .routes
        .register(route(
            "ss-admin-api/op-data",
            RouteHandler::Operation("ss-admin-api/op-data".into()),
            None,
        ))
        .unwrap();
    world
        .routes
        .register(route(
            "ss-admin-api/guarded-data",
            RouteHandler::Plain(Rc::new(Plain(plain_called.clone()))),
            Some("manage_network"),
        ))
        .unwrap();
    for (path, data) in [
        (
            "a.php",
            PageData::Route(RouteName::new("ss-admin-api/op-data").unwrap()),
        ),
        (
            "b.php",
            PageData::Route(RouteName::new("ss-admin-api/guarded-data").unwrap()),
        ),
        (
            "c.php",
            PageData::Route(RouteName::new("ss-admin-api/missing").unwrap()),
        ),
        ("d.php", PageData::Source(Rc::new(FailingData))),
    ] {
        let mut p = page(path, "read", "core/x");
        p.data = data;
        world.register(p);
        let reply = world.get(Some(7), &[("path", path)]);
        assert_eq!(reply.status, 200, "{path}: {}", json(&reply.body));
        assert_eq!(get(&reply.body, &["page", "data"]), &empty_map(), "{path}");
    }
    assert!(
        !plain_called.get(),
        "the route's capability was not checked"
    );
}

#[test]
fn version_bump_is_bounded() {
    let world = World::new();
    world.helpers.uuid_fails.set(true);
    // An earlier failed bump left md5( '' ).
    world.options.values.borrow_mut().insert(
        "wp_admin_router_version".into(),
        HookValue::Str("d41d8c".into()),
    );
    let reply = world.get(Some(7), &[]);
    let version = get(&reply.body, &["version"]).clone();
    assert!(
        matches!(&version, Value::String(v) if v.len() == 6 && v != "d41d8c"),
        "{version:?}"
    );
}

#[test]
fn unsafe_importer_redirect_is_not_found() {
    let world = World::new();
    world.classic_admin.importers.borrow_mut().insert(
        "admin.php?import=x".into(),
        Value::map([("redirect", Value::from("https://evil.test/"))]),
    );
    // A classic screen at the same path is never reached.
    world.classic_admin.legacy.borrow_mut().insert(
        "admin.php?import=x".into(),
        Value::map([
            ("path", Value::from("admin.php?import=x")),
            ("title", Value::from("X")),
            ("component", Value::from("core/legacy")),
            ("legacy", Value::map([("src", Value::from("/x"))])),
        ]),
    );
    let reply = world.get(Some(7), &[("path", "admin.php?import=x")]);
    assert_eq!(reply.status, 404);
}

#[test]
fn page_lookup_any_order_encoding_and_length() {
    let world = World::new();
    world.register(page("edit.php", "read", "core/posts"));
    world
        .pages
        .unregister(&AdminPath::new("edit.php?post_type=product&mode=x%20y").unwrap());
    world.pages.add_help_tab(
        &AdminPath::new("edit.php?mode=list&post_type=post").unwrap(),
        HelpTab {
            id: "h".into(),
            title: "Help".into(),
            content: "c".into(),
            priority: 1,
            context: AdminContext::Site,
        },
    );
    let padding: String = (0..14).map(|i| format!("&p{i}=1")).collect();
    // Unregistered with its pairs in another order and encoding, behind 14 more arguments: the classic screen.
    let unregistered = format!("edit.php?mode=x+y{padding}&post_type=product");
    world.classic_admin.legacy.borrow_mut().insert(
        unregistered.clone(),
        Value::map([
            ("path", Value::from(unregistered.as_str())),
            ("title", Value::from("P")),
            ("component", Value::from("core/legacy")),
            ("legacy", Value::map([("src", Value::from("/p"))])),
        ]),
    );
    let reply = world.get(Some(7), &[("path", &unregistered)]);
    assert_eq!(
        get(&reply.body, &["page", "component"]),
        &Value::from("core/legacy")
    );
    // Help registered with another order, found behind 14 more arguments.
    let posts = format!("edit.php?post_type=post{padding}&mode=list");
    let reply = world.get(Some(7), &[("path", &posts)]);
    assert_eq!(
        get(&reply.body, &["page", "component"]),
        &Value::from("core/posts")
    );
    let Value::List(tabs) = get(&reply.body, &["page", "help", "tabs"]) else {
        panic!()
    };
    assert_eq!(tabs.len(), 1, "{}", json(&reply.body));
}

/// `features` lists `journal` exactly when the journal's route is registered (phase 5), read from the route registry.
#[test]
fn features_list_the_journal_when_its_route_is_registered() {
    let world = World::new();
    let reply = world.get(Some(7), &[]);
    assert_eq!(reply.status, 200, "{}", json(&reply.body));
    assert_eq!(get(&reply.body, &["features"]), &Value::List(vec![]));
    // Another of the journal's routes alone is not the feature.
    let route = |name: &str| AdminRoute {
        name: RouteName::new(name).unwrap(),
        route: format!("/{}", name.trim_start_matches("ss-admin-api/")),
        methods: vec![RestMethod::Post],
        handler: RouteHandler::Operation(name.into()),
        capability: Some("read".into()),
        hooks: vec![],
    };
    world
        .routes
        .register(route("ss-admin-api/journal-discard"))
        .unwrap();
    let reply = world.get(Some(7), &[]);
    assert_eq!(get(&reply.body, &["features"]), &Value::List(vec![]));
    world
        .routes
        .register(route("ss-admin-api/journal"))
        .unwrap();
    let reply = world.get(Some(7), &[]);
    assert_eq!(
        get(&reply.body, &["features"]),
        &Value::List(vec![Value::from("journal")])
    );
}

/// Plain handler that is never called: the live route only has to be registered.
struct NeverCalled;

impl speedyspec_admin_contracts::PlainRouteHandler for NeverCalled {
    fn handle(&self, _call: &AdminCall) -> Result<AdminReply, AdminError> {
        unreachable!("the router never calls the live route")
    }
}

#[test]
fn features_name_live_while_the_live_route_is_registered() {
    let world = World::new();
    world
        .routes
        .register(AdminRoute {
            name: RouteName::new(speedyspec_live_contracts::routes::LIVE_ROUTE).unwrap(),
            route: "/live".to_owned(),
            methods: vec![RestMethod::Get],
            handler: RouteHandler::Plain(Rc::new(NeverCalled)),
            capability: None,
            hooks: vec![],
        })
        .unwrap();
    let reply = world.get(Some(7), &[]);
    assert_eq!(reply.status, 200, "{}", json(&reply.body));
    assert_eq!(
        reply.body.get("features"),
        Some(&Value::List(vec![Value::from("live")]))
    );
}

/// With both routes registered, `features` names both, the journal first.
#[test]
fn features_name_the_journal_and_live_together() {
    let world = World::new();
    world
        .routes
        .register(AdminRoute {
            name: RouteName::new("ss-admin-api/journal").unwrap(),
            route: "/journal".to_owned(),
            methods: vec![RestMethod::Post],
            handler: RouteHandler::Operation("ss-admin-api/journal".into()),
            capability: Some("read".into()),
            hooks: vec![],
        })
        .unwrap();
    world
        .routes
        .register(AdminRoute {
            name: RouteName::new(speedyspec_live_contracts::routes::LIVE_ROUTE).unwrap(),
            route: "/live".to_owned(),
            methods: vec![RestMethod::Get],
            handler: RouteHandler::Plain(Rc::new(NeverCalled)),
            capability: None,
            hooks: vec![],
        })
        .unwrap();
    let reply = world.get(Some(7), &[]);
    assert_eq!(
        get(&reply.body, &["features"]),
        &Value::List(vec![Value::from("journal"), Value::from("live")])
    );
}

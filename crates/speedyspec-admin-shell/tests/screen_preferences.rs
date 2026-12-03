//! The screen preferences route over fakes for every port: each preference's user meta key and stored value as the
//! reference writes them, the boxes always shown, the argument checks, the page capabilities (static pages first), the
//! welcome panel's capability, the items per page and its filters, the user settings (and the users area unbound), and
//! the redirect after Screen Options.

#[path = "support/i18n.rs"]
mod i18n_support;

use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, HashMap};
use std::rc::Rc;

use speedyspec_admin::{MemoryPageRegistry, MemoryRouteRegistry, RedirectHelpers};
use speedyspec_admin_contracts::{
    AdminCall, AdminContext, AdminError, AdminPage, AdminPath, AdminReply, AdminRoute,
    CapturedAsset, ClassicAdmin, ClassicEnvironment, ComponentId, FormPost, MenuEntry, MenuSource,
    PageCapabilityFilter, PageData, PageRegistry, RouteHandler, RouteName, RouteRegistry,
    ScreenEntry, ScreenScope,
};
use speedyspec_admin_shell::{
    DataExitAnswer, DatabaseHealth, ResponseCookies, RestoreGlobals, SCREEN_PREFERENCES,
    ShellFailure, ShellHelpers, ShellHooks, ShellPorts, shell_operations, shell_registrar,
};
use speedyspec_operation_contracts::{Identity, Kind, Value};
use speedyspec_php_serialize::{PhpKey, PhpValue};
use speedyspec_rest_contracts::RestMethod;
use speedyspec_wp_hooks_contracts::HookValue;
use speedyspec_wp_meta_contracts::{
    Meta, MetaId, MetaKey, MetaType, Metadata, MetadataError, ObjectId, UpdateOutcome,
};
use speedyspec_wp_options_contracts::{Options, OptionsError};
use speedyspec_wp_scripts_contracts::DependencyKind;
use speedyspec_wp_users_contracts::{UserError, UserId, Users};

// ---- Fakes -------------------------------------------------------------------------------------------------------

/// Each user's capabilities.
#[derive(Default)]
struct FakeIdentity {
    caps: RefCell<HashMap<u64, Vec<String>>>,
}

impl Identity for FakeIdentity {
    fn can(&self, user: Option<u64>, capability: &str, _: &[Value]) -> bool {
        user.and_then(|u| self.caps.borrow().get(&u).cloned())
            .is_some_and(|caps| caps.iter().any(|c| c == capability))
    }
}

/// The user meta, as stored, and every write in order.
#[derive(Default)]
struct FakeMeta {
    stored: RefCell<HashMap<(u64, Vec<u8>), PhpValue>>,
    writes: RefCell<Vec<String>>,
}

impl Metadata for FakeMeta {
    fn add(
        &self,
        _: &MetaType,
        _: ObjectId,
        _: &MetaKey,
        _: PhpValue,
        _: bool,
    ) -> Result<Option<MetaId>, MetadataError> {
        unimplemented!()
    }
    fn update(
        &self,
        meta_type: &MetaType,
        object: ObjectId,
        key: &MetaKey,
        value: PhpValue,
        prev: Option<PhpValue>,
    ) -> Result<UpdateOutcome, MetadataError> {
        assert_eq!(meta_type.name(), "user");
        assert!(prev.is_none());
        self.writes
            .borrow_mut()
            .push(String::from_utf8_lossy(key.as_bytes()).into_owned());
        self.stored
            .borrow_mut()
            .insert((object.0, key.as_bytes().to_vec()), value);
        Ok(UpdateOutcome::Updated)
    }
    fn delete(
        &self,
        _: &MetaType,
        _: ObjectId,
        _: &MetaKey,
        _: Option<PhpValue>,
        _: bool,
    ) -> Result<bool, MetadataError> {
        unimplemented!()
    }
    fn get(
        &self,
        meta_type: &MetaType,
        object: ObjectId,
        key: Option<&MetaKey>,
        single: bool,
    ) -> Result<PhpValue, MetadataError> {
        assert_eq!(meta_type.name(), "user");
        assert!(single);
        let key = key.expect("a key").as_bytes().to_vec();
        Ok(self
            .stored
            .borrow()
            .get(&(object.0, key))
            .cloned()
            .unwrap_or(PhpValue::Str(Vec::new())))
    }
    fn get_raw(
        &self,
        _: &MetaType,
        _: ObjectId,
        _: Option<&MetaKey>,
        _: bool,
    ) -> Result<Option<PhpValue>, MetadataError> {
        unimplemented!()
    }
    fn get_default(
        &self,
        _: &MetaType,
        _: ObjectId,
        _: &MetaKey,
        _: bool,
    ) -> Result<PhpValue, MetadataError> {
        unimplemented!()
    }
    fn exists(&self, _: &MetaType, _: ObjectId, _: &MetaKey) -> Result<bool, MetadataError> {
        unimplemented!()
    }
    fn get_by_mid(&self, _: &MetaType, _: MetaId) -> Result<Option<Meta>, MetadataError> {
        unimplemented!()
    }
    fn update_by_mid(
        &self,
        _: &MetaType,
        _: MetaId,
        _: PhpValue,
        _: Option<&MetaKey>,
    ) -> Result<bool, MetadataError> {
        unimplemented!()
    }
    fn delete_by_mid(&self, _: &MetaType, _: MetaId) -> Result<bool, MetadataError> {
        unimplemented!()
    }
    fn update_cache(
        &self,
        _: &MetaType,
        _: &[ObjectId],
    ) -> Result<Option<PhpValue>, MetadataError> {
        unimplemented!()
    }
}

/// The user settings set, in order: `(user, name, value)`.
#[derive(Default)]
struct FakeUsers {
    settings: RefCell<Vec<(i64, String, Option<String>)>>,
}

impl Users for FakeUsers {
    fn display_name(&self, _: UserId) -> Result<Option<String>, UserError> {
        unimplemented!()
    }
    fn user_locale(&self, _: UserId) -> Result<String, UserError> {
        unimplemented!()
    }
    fn avatar_url(&self, _: UserId) -> Result<String, UserError> {
        unimplemented!()
    }
    fn user_setting(&self, _: UserId, _: &str) -> Result<Option<String>, UserError> {
        unimplemented!()
    }
    fn set_user_setting(
        &self,
        user: UserId,
        name: &str,
        value: Option<&str>,
    ) -> Result<bool, UserError> {
        self.settings
            .borrow_mut()
            .push((user.0, name.to_owned(), value.map(str::to_owned)));
        Ok(true)
    }
}

/// The filters fired, with their arguments; each answers its configured value, else its first argument.
#[derive(Default)]
struct FakeHooks {
    fired: RefCell<Vec<(String, Vec<Value>)>>,
    answers: RefCell<HashMap<String, Value>>,
}

impl ShellHooks for FakeHooks {
    fn apply_filters(&self, hook: &str, args: &[Value]) -> Result<Value, ShellFailure> {
        self.fired
            .borrow_mut()
            .push((hook.to_owned(), args.to_vec()));
        Ok(self
            .answers
            .borrow()
            .get(hook)
            .cloned()
            .unwrap_or_else(|| args[0].clone()))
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

/// Counts the calls of a page's capability callback; it answers `capability`.
struct CountingFilter {
    calls: Rc<Cell<usize>>,
    capability: &'static str,
}

impl PageCapabilityFilter for CountingFilter {
    fn capability(&self, _: &str) -> String {
        self.calls.set(self.calls.get() + 1);
        self.capability.to_owned()
    }
}

const ADMIN: &str = "http://example.test/wp-admin/";

#[derive(Default)]
struct FakeHelpers;

/// `(file, [(key, value)])` of a URL's query.
fn split_url(url: &str) -> (&str, Vec<(String, String)>) {
    let (file, query) = url.split_once('?').unwrap_or((url, ""));
    let pairs = query
        .split('&')
        .filter(|p| !p.is_empty())
        .map(|p| {
            let (k, v) = p.split_once('=').unwrap_or((p, ""));
            (k.to_owned(), v.to_owned())
        })
        .collect();
    (file, pairs)
}

fn join_url(file: &str, pairs: &[(String, String)]) -> String {
    if pairs.is_empty() {
        return file.to_owned();
    }
    let query: Vec<String> = pairs.iter().map(|(k, v)| format!("{k}={v}")).collect();
    format!("{file}?{}", query.join("&"))
}

impl RedirectHelpers for FakeHelpers {
    fn admin_url(&self) -> String {
        ADMIN.into()
    }
    fn validate_redirect(&self, url: &str) -> String {
        if url.starts_with("http://example.test/") || url.starts_with('/') {
            url.to_owned()
        } else {
            String::new()
        }
    }
}

impl ShellHelpers for FakeHelpers {
    fn translate(&self, text: &str) -> String {
        text.to_owned()
    }
    fn strip_tags(&self, _: &str) -> String {
        unimplemented!()
    }
    fn home_url(&self, _: &str) -> String {
        unimplemented!()
    }
    fn is_rtl(&self) -> bool {
        unimplemented!()
    }
    fn timezone_string(&self) -> String {
        unimplemented!()
    }
    fn add_query_arg(&self, key: &str, value: &str, url: &str) -> String {
        let (file, mut pairs) = split_url(url);
        match pairs.iter_mut().find(|(k, _)| k == key) {
            Some(pair) => pair.1 = value.to_owned(),
            None => pairs.push((key.to_owned(), value.to_owned())),
        }
        join_url(file, &pairs)
    }
    fn remove_query_args(&self, keys: &[&str], url: &str) -> String {
        let (file, pairs) = split_url(url);
        let pairs: Vec<(String, String)> = pairs
            .into_iter()
            .filter(|(k, _)| !keys.contains(&k.as_str()))
            .collect();
        join_url(file, &pairs)
    }
    fn kses_post(&self, _: &str) -> String {
        unimplemented!()
    }
    fn kses(&self, _: &str, _: &[(&str, &[&str])]) -> String {
        unimplemented!()
    }
    fn cookie_hash(&self) -> String {
        unimplemented!()
    }
    fn cookie_path(&self) -> String {
        unimplemented!()
    }
    fn is_ssl(&self) -> bool {
        unimplemented!()
    }
    fn post_type_meta_caps(&self) -> Vec<String> {
        unimplemented!()
    }
    fn html_entity_decode(&self, _: &str) -> String {
        unimplemented!()
    }
    fn admin_url_to(&self, path: &str) -> String {
        format!("{ADMIN}{path}")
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
        unimplemented!()
    }
    fn admin_origin(&self) -> Option<String> {
        unimplemented!()
    }
    fn uuid4(&self) -> String {
        unimplemented!()
    }
    /// A file's screen is its name (`index.php` is `dashboard`), with the context's suffix.
    fn page_screen(&self, lookup: &str, context: AdminContext) -> ScreenEntry {
        let file = lookup.split('?').next().unwrap_or(lookup);
        let file = file.rsplit('/').next().unwrap_or(file);
        let id = match file {
            "index.php" => "dashboard".to_owned(),
            other => other.trim_end_matches(".php").to_owned(),
        };
        let id = match context {
            AdminContext::Site => id,
            other => format!("{id}-{}", other.as_str()),
        };
        ScreenEntry {
            screen_id: id,
            query: BTreeMap::new(),
            pagenow: Some(file.into()),
            hook_suffix: None,
            plugin_page: None,
            title: None,
            parent_file: None,
            submenu_file: None,
            typenow: None,
            page_hook: None,
        }
    }
    fn menu_refuses_screen(&self, _: &str, _: AdminContext) -> bool {
        unimplemented!()
    }
    fn set_data_exit_answer(&self, _: Option<DataExitAnswer>) {
        unimplemented!()
    }
    fn captured_assets(&self, _: DependencyKind, _: &[String]) -> Vec<CapturedAsset> {
        unimplemented!()
    }
    fn ajax_url(&self) -> String {
        unimplemented!()
    }
    fn number_format(&self) -> (String, String) {
        unimplemented!()
    }
    fn snapshot_globals(&self, _: &[&str]) -> RestoreGlobals {
        unimplemented!()
    }
    fn set_screen_exit_answer(&self, _: Option<speedyspec_admin_shell::ScreenExitAnswer>) {
        unimplemented!()
    }
    /// `sanitize_key()`: lower-case, then only `[a-z0-9_-]`.
    fn sanitize_key(&self, key: &str) -> String {
        key.to_ascii_lowercase()
            .chars()
            .filter(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == '-')
            .collect()
    }
    fn user_option_name(&self, option: &str) -> String {
        format!("wp_{option}")
    }
    fn post_types(&self) -> Vec<String> {
        vec!["post".into(), "page".into()]
    }
    fn taxonomies(&self) -> Vec<String> {
        vec!["category".into(), "post_tag".into()]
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
        None
    }
}

struct Unused;

impl MenuSource for Unused {
    fn entries(&self, _: Option<u64>) -> Result<Vec<MenuEntry>, AdminError> {
        unimplemented!()
    }
}

impl ClassicEnvironment for Unused {
    fn enter(
        &self,
        _: &ScreenEntry,
        _: Option<&FormPost>,
    ) -> Result<Box<dyn ScreenScope>, AdminError> {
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
        unimplemented!()
    }
}

impl DatabaseHealth for Unused {
    fn answers(&self) -> bool {
        true
    }
}

impl Options for Unused {
    fn get_option(&self, _: &str, _: Option<HookValue>) -> Result<HookValue, OptionsError> {
        unimplemented!()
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

// ---- The world ---------------------------------------------------------------------------------------------------

/// The administrator is user 7; user 9 is a subscriber.
const ADMIN_USER: u64 = 7;
const SUBSCRIBER: u64 = 9;

struct World {
    identity: Rc<FakeIdentity>,
    pages: Rc<MemoryPageRegistry>,
    meta: Rc<FakeMeta>,
    users: Option<Rc<FakeUsers>>,
    hooks: Rc<FakeHooks>,
}

impl World {
    fn new() -> Rc<World> {
        Self::build(true)
    }

    fn build(users_bound: bool) -> Rc<World> {
        let identity = Rc::new(FakeIdentity::default());
        identity.caps.borrow_mut().insert(
            ADMIN_USER,
            ["read", "manage_options", "edit_theme_options"]
                .map(str::to_owned)
                .to_vec(),
        );
        identity
            .caps
            .borrow_mut()
            .insert(SUBSCRIBER, vec!["read".to_owned()]);
        Rc::new(World {
            identity,
            pages: Rc::new(MemoryPageRegistry::new()),
            meta: Rc::new(FakeMeta::default()),
            users: users_bound.then(|| Rc::new(FakeUsers::default())),
            hooks: Rc::new(FakeHooks::default()),
        })
    }

    fn ports(&self) -> ShellPorts {
        ShellPorts {
            identity: self.identity.clone(),
            pages: self.pages.clone(),
            routes: Rc::new(MemoryRouteRegistry::new()),
            menu: Rc::new(Unused),
            options: Rc::new(Unused),
            meta: self.meta.clone(),
            users: self.users.clone().map(|u| u as Rc<dyn Users>),
            capabilities: None,
            user_sites: None,
            auth: None,
            tokens: None,
            changes: None,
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
            helpers: Rc::new(FakeHelpers),
            hooks: self.hooks.clone(),
            multisite: false,
            runtime_version: "0.0.0-test",
            database: Rc::new(Unused),
        }
    }

    fn page(&self, path: &str, capability: &str, filter: Option<Rc<dyn PageCapabilityFilter>>) {
        self.pages
            .register(AdminPage {
                path: AdminPath::new(path).unwrap(),
                title: path.into(),
                capability: capability.into(),
                capability_filter: filter,
                component: ComponentId::new("acme/page").unwrap(),
                module: Some("acme".into()),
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
            })
            .unwrap();
    }

    /// `POST screen-preferences/{screen}` with `body`, as `user`, through the route the registrar registers and the
    /// operation's handler.
    fn post(self: &Rc<Self>, screen: &str, user: Option<u64>, body: Value) -> AdminReply {
        let routes = MemoryRouteRegistry::new();
        let world = self.clone();
        shell_registrar(Rc::new(move || world.ports()))(self.pages.as_ref(), &routes);
        let route: AdminRoute = routes
            .routes()
            .into_iter()
            .find(|r| r.name.as_str() == SCREEN_PREFERENCES)
            .expect("the route");
        assert_eq!(route.methods, vec![RestMethod::Post]);
        assert_eq!(route.route, "/screen-preferences/(?P<screen>[^/]+)");
        assert_eq!(
            route.hooks,
            vec![
                "set-screen-option".to_owned(),
                "set_screen_option_{option}".to_owned()
            ]
        );
        let RouteHandler::Operation(operation_name) = &route.handler else {
            panic!("an operation route");
        };
        let world = self.clone();
        let operation = shell_operations(Rc::new(move || world.ports()))
            .into_iter()
            .find(|o| o.spec.name.as_str() == operation_name)
            .expect("the operation");
        assert_eq!(operation.spec.kind, Kind::Command);
        assert!(operation.spec.exposed_on("rest"));
        assert!(!operation.spec.exposed_on("abilities"));
        let call = AdminCall {
            route: RouteName::new(SCREEN_PREFERENCES).unwrap(),
            method: RestMethod::Post,
            path_params: BTreeMap::from([("screen".to_owned(), Value::from(screen))]),
            query: BTreeMap::new(),
            body,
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

    /// As the administrator.
    fn save(self: &Rc<Self>, screen: &str, body: Value) -> AdminReply {
        self.post(screen, Some(ADMIN_USER), body)
    }

    fn stored(&self, user: u64, key: &str) -> Option<PhpValue> {
        self.meta
            .stored
            .borrow()
            .get(&(user, key.as_bytes().to_vec()))
            .cloned()
    }

    fn writes(&self) -> Vec<String> {
        self.meta.writes.borrow().clone()
    }
}

fn body(fields: &[(&str, Value)]) -> Value {
    Value::map(fields.iter().cloned())
}

fn strings(items: &[&str]) -> Value {
    Value::List(items.iter().map(|s| Value::from(*s)).collect())
}

fn s(text: &str) -> PhpValue {
    PhpValue::Str(text.as_bytes().to_vec())
}

fn int_key(i: i64) -> PhpKey {
    PhpKey::Int(i)
}

fn str_key(k: &str) -> PhpKey {
    PhpKey::Str(k.as_bytes().to_vec())
}

fn ok(reply: &AdminReply) -> &Value {
    assert_eq!(reply.status, 200, "{:?}", reply.body);
    &reply.body
}

// ---- Each preference ---------------------------------------------------------------------------------------------

#[test]
fn order_is_comma_separated_ids_per_context() {
    let world = World::new();
    let reply = world.save(
        "dashboard",
        body(&[(
            "order",
            Value::map([("normal", strings(&["a", "b"])), ("side", strings(&[]))]),
        )]),
    );
    assert_eq!(
        ok(&reply),
        &body(&[(
            "order",
            Value::map([("normal", strings(&["a", "b"])), ("side", strings(&[]))]),
        )])
    );
    assert_eq!(
        world.stored(ADMIN_USER, "meta-box-order_dashboard"),
        Some(PhpValue::Array(vec![
            (str_key("normal"), s("a,b")),
            (str_key("side"), s("")),
        ]))
    );
}

#[test]
fn empty_order_writes_nothing() {
    let world = World::new();
    let reply = world.save("dashboard", body(&[("order", Value::map::<&str>([]))]));
    assert_eq!(ok(&reply), &Value::List(Vec::new()));
    assert!(world.writes().is_empty());
}

#[test]
fn columns_unless_zero() {
    let world = World::new();
    let reply = world.save("dashboard", body(&[("columns", Value::Int(2))]));
    assert_eq!(ok(&reply), &body(&[("columns", Value::Int(2))]));
    assert_eq!(
        world.stored(ADMIN_USER, "screen_layout_dashboard"),
        Some(PhpValue::Int(2))
    );

    let world = World::new();
    let reply = world.save("dashboard", body(&[("columns", Value::from("0"))]));
    assert_eq!(ok(&reply), &Value::List(Vec::new()));
    assert!(world.writes().is_empty());
}

#[test]
fn closed_keeps_the_ajax_handlers_keys() {
    let world = World::new();
    let reply = world.save("dashboard", body(&[("closed", strings(&["a,,b"]))]));
    assert_eq!(ok(&reply), &body(&[("closed", strings(&["a", "b"]))]));
    // array_filter( explode( ',', 'a,,b' ) ): the keys are kept.
    assert_eq!(
        world.stored(ADMIN_USER, "closedpostboxes_dashboard"),
        Some(PhpValue::Array(vec![
            (int_key(0), s("a")),
            (int_key(2), s("b"))
        ]))
    );
}

#[test]
fn values_are_slashed_for_update_user_meta() {
    let world = World::new();
    let reply = world.save("dashboard", body(&[("closed", strings(&["it's"]))]));
    assert_eq!(ok(&reply), &body(&[("closed", strings(&["it's"]))]));
    assert_eq!(
        world.stored(ADMIN_USER, "closedpostboxes_dashboard"),
        Some(PhpValue::Array(vec![(int_key(0), s("it\\'s"))]))
    );
}

#[test]
fn closed_as_a_string_is_a_list() {
    let world = World::new();
    let reply = world.save("dashboard", body(&[("closed", Value::from("a, b"))]));
    assert_eq!(ok(&reply), &body(&[("closed", strings(&["a", "b"]))]));
}

#[test]
fn hidden_never_always_shown() {
    let world = World::new();
    let reply = world.save(
        "dashboard",
        body(&[(
            "hidden",
            strings(&[
                "submitdiv",
                "a",
                "manage-menu",
                "linksubmitdiv",
                "b",
                "create-menu",
            ]),
        )]),
    );
    assert_eq!(ok(&reply), &body(&[("hidden", strings(&["a", "b"]))]));
    assert_eq!(
        world.stored(ADMIN_USER, "metaboxhidden_dashboard"),
        Some(PhpValue::Array(vec![
            (int_key(1), s("a")),
            (int_key(4), s("b"))
        ]))
    );
}

#[test]
fn reordering_is_a_user_option() {
    let world = World::new();
    let reply = world.save("dashboard", body(&[("reordering", Value::Bool(false))]));
    assert_eq!(ok(&reply), &body(&[("reordering", Value::Bool(false))]));
    assert_eq!(
        world.stored(ADMIN_USER, "wp_meta_box_reordering"),
        Some(s("disabled"))
    );
    world.save("dashboard", body(&[("reordering", Value::from("true"))]));
    assert_eq!(
        world.stored(ADMIN_USER, "wp_meta_box_reordering"),
        Some(s("enabled"))
    );
}

#[test]
fn welcome_is_one_or_zero() {
    let world = World::new();
    let reply = world.save("dashboard", body(&[("welcome", Value::Bool(true))]));
    assert_eq!(ok(&reply), &body(&[("welcome", Value::Bool(true))]));
    assert_eq!(
        world.stored(ADMIN_USER, "show_welcome_panel"),
        Some(PhpValue::Int(1))
    );
    world.save("dashboard", body(&[("welcome", Value::Int(0))]));
    assert_eq!(
        world.stored(ADMIN_USER, "show_welcome_panel"),
        Some(PhpValue::Int(0))
    );
}

#[test]
fn welcome_needs_cap() {
    let world = World::new();
    let reply = world.post(
        "dashboard",
        Some(SUBSCRIBER),
        body(&[("closed", strings(&["a"])), ("welcome", Value::Bool(true))]),
    );
    assert_eq!(reply.status, 403);
    assert_eq!(
        reply.body.get("code"),
        Some(&Value::from("rest_cannot_edit_welcome_panel"))
    );
    // Nothing in the request is saved.
    assert!(world.writes().is_empty());
}

#[test]
fn per_page_of_core_lists() {
    let world = World::new();
    let reply = world.save("edit-comments", body(&[("perPage", Value::Int(30))]));
    assert_eq!(ok(&reply), &body(&[("perPage", Value::Int(30))]));
    assert_eq!(
        world.stored(ADMIN_USER, "edit_comments_per_page"),
        Some(PhpValue::Int(30))
    );
    // A post type's and a taxonomy's own names, and the privacy request screens.
    world.save("edit-page", body(&[("perPage", Value::Int(5))]));
    assert_eq!(
        world.stored(ADMIN_USER, "edit_page_per_page"),
        Some(PhpValue::Int(5))
    );
    world.save("edit-category", body(&[("perPage", Value::Int(6))]));
    assert_eq!(
        world.stored(ADMIN_USER, "edit_category_per_page"),
        Some(PhpValue::Int(6))
    );
    let reply = world.save("export-personal-data", body(&[("perPage", Value::Int(7))]));
    assert_eq!(ok(&reply), &body(&[("perPage", Value::Int(7))]));
    assert_eq!(
        world.stored(ADMIN_USER, "export_personal_data_requests_per_page"),
        Some(PhpValue::Int(7))
    );
    // Out of 1 to 999: refused, and left out of the answer.
    let reply = world.save("edit-comments", body(&[("perPage", Value::Int(1000))]));
    assert_eq!(ok(&reply), &Value::List(Vec::new()));
    assert_eq!(
        world.stored(ADMIN_USER, "edit_comments_per_page"),
        Some(PhpValue::Int(30))
    );
    assert!(world.hooks.fired.borrow().is_empty());
}

#[test]
fn per_page_of_other_lists_through_the_filters() {
    let world = World::new();
    // No filter answers: not saved.
    let reply = world.save("acme-list", body(&[("perPage", Value::Int(25))]));
    assert_eq!(ok(&reply), &Value::List(Vec::new()));
    assert_eq!(
        world.hooks.fired.borrow().clone(),
        vec![
            (
                "set-screen-option".to_owned(),
                vec![
                    Value::Bool(false),
                    Value::from("acme_list_per_page"),
                    Value::from("25")
                ]
            ),
            (
                "set_screen_option_acme_list_per_page".to_owned(),
                vec![
                    Value::Bool(false),
                    Value::from("acme_list_per_page"),
                    Value::from("25")
                ]
            ),
        ]
    );
    assert!(world.writes().is_empty());

    // `set-screen-option` answers a value, the dynamic filter passes it on: saved as given.
    let world = World::new();
    world
        .hooks
        .answers
        .borrow_mut()
        .insert("set-screen-option".into(), Value::from("25"));
    let reply = world.save("toplevel_page_acme", body(&[("perPage", Value::Int(25))]));
    assert_eq!(ok(&reply), &body(&[("perPage", Value::Int(25))]));
    assert_eq!(
        world.stored(ADMIN_USER, "toplevel_page_acme_per_page"),
        Some(s("25"))
    );
    assert_eq!(
        world.hooks.fired.borrow()[1],
        (
            "set_screen_option_toplevel_page_acme_per_page".to_owned(),
            vec![
                Value::from("25"),
                Value::from("toplevel_page_acme_per_page"),
                Value::from("25")
            ]
        )
    );
}

#[test]
fn columns_hidden_as_the_ajax_handler_splits_it() {
    let world = World::new();
    let reply = world.save(
        "edit-post",
        body(&[("columnsHidden", strings(&["title", "", "date"]))]),
    );
    assert_eq!(
        ok(&reply),
        &body(&[("columnsHidden", strings(&["title", "", "date"]))])
    );
    assert_eq!(
        world.stored(ADMIN_USER, "manageedit-postcolumnshidden"),
        Some(PhpValue::Array(vec![
            (int_key(0), s("title")),
            (int_key(1), s("")),
            (int_key(2), s("date")),
        ]))
    );
    let reply = world.save("edit-post", body(&[("columnsHidden", strings(&[]))]));
    assert_eq!(ok(&reply), &body(&[("columnsHidden", strings(&[]))]));
    assert_eq!(
        world.stored(ADMIN_USER, "manageedit-postcolumnshidden"),
        Some(PhpValue::Array(Vec::new()))
    );
}

#[test]
fn mode_is_a_user_setting() {
    let world = World::new();
    let reply = world.save("edit-post", body(&[("mode", Value::from("excerpt"))]));
    assert_eq!(ok(&reply), &body(&[("mode", Value::from("excerpt"))]));
    assert_eq!(
        world.users.as_ref().unwrap().settings.borrow().clone(),
        vec![(
            ADMIN_USER as i64,
            "posts_list_mode".to_owned(),
            Some("excerpt".to_owned())
        )]
    );
}

#[test]
fn category_tab_is_the_cats_setting() {
    let world = World::new();
    let reply = world.save("link", body(&[("categoryTab", Value::from("pop"))]));
    assert_eq!(ok(&reply), &body(&[("categoryTab", Value::from("pop"))]));
    let reply = world.save("link", body(&[("categoryTab", Value::from("all"))]));
    assert_eq!(ok(&reply), &body(&[("categoryTab", Value::from("all"))]));
    assert_eq!(
        world.users.as_ref().unwrap().settings.borrow().clone(),
        vec![
            (ADMIN_USER as i64, "cats".to_owned(), Some("pop".to_owned())),
            (ADMIN_USER as i64, "cats".to_owned(), None),
        ]
    );
}

#[test]
fn users_unbound_skips_the_settings() {
    let world = World::build(false);
    let reply = world.save(
        "edit-post",
        body(&[
            ("closed", strings(&["a"])),
            ("mode", Value::from("list")),
            ("categoryTab", Value::from("pop")),
        ]),
    );
    assert_eq!(
        ok(&reply),
        &body(&[
            ("closed", strings(&["a"])),
            ("unavailable", strings(&["users"])),
        ])
    );
}

#[test]
fn only_the_preferences_given_in_the_reference_order() {
    let world = World::new();
    let reply = world.save(
        "dashboard",
        body(&[
            ("welcome", Value::Bool(false)),
            ("closed", strings(&["a"])),
            ("columns", Value::Int(1)),
            ("order", Value::map([("side", strings(&["x"]))])),
        ]),
    );
    let Value::Map(answer) = ok(&reply) else {
        panic!("a map");
    };
    assert_eq!(
        answer.keys().cloned().collect::<Vec<_>>(),
        ["order", "columns", "closed", "welcome"]
    );
    assert_eq!(
        world.writes(),
        [
            "meta-box-order_dashboard",
            "screen_layout_dashboard",
            "closedpostboxes_dashboard",
            "show_welcome_panel"
        ]
    );
}

// ---- Arguments and permission ------------------------------------------------------------------------------------

#[test]
fn invalid_screen_400() {
    let world = World::new();
    let reply = world.save("dashboard_x y", body(&[("closed", strings(&["a"]))]));
    assert_eq!(reply.status, 400);
    assert_eq!(
        reply.body.get("code"),
        Some(&Value::from("rest_invalid_param"))
    );
    let details = reply
        .body
        .get("data")
        .and_then(|d| d.get("details"))
        .unwrap();
    assert_eq!(
        details.get("screen"),
        Some(&Value::map([
            ("code", Value::from("rest_invalid_screen")),
            ("message", Value::from("Invalid screen ID.")),
            ("data", Value::map([("status", Value::Int(400))])),
        ]))
    );
    assert!(world.writes().is_empty());
}

#[test]
fn invalid_arguments_400() {
    for (name, value, param, code) in [
        (
            "closed",
            Value::List(vec![strings(&["a"])]),
            "closed[0]",
            "rest_invalid_type",
        ),
        ("order", Value::from("normal"), "order", "rest_invalid_type"),
        (
            "order",
            Value::map([("normal", Value::List(vec![strings(&["a"])]))]),
            "order[normal][0]",
            "rest_invalid_type",
        ),
        (
            "reordering",
            Value::from("maybe"),
            "reordering",
            "rest_invalid_type",
        ),
        (
            "perPage",
            Value::from("many"),
            "perPage",
            "rest_invalid_type",
        ),
        ("mode", Value::from("grid"), "mode", "rest_not_in_enum"),
        (
            "categoryTab",
            Value::from("most"),
            "categoryTab",
            "rest_not_in_enum",
        ),
        ("referer", Value::Int(3), "referer", "rest_invalid_type"),
    ] {
        let world = World::new();
        let reply = world.save("dashboard", body(&[(name, value)]));
        assert_eq!(reply.status, 400, "{name}");
        let detail = reply
            .body
            .get("data")
            .and_then(|d| d.get("details"))
            .and_then(|d| d.get(name))
            .unwrap_or_else(|| panic!("{name}: {:?}", reply.body));
        assert_eq!(detail.get("code"), Some(&Value::from(code)), "{name}");
        if code == "rest_invalid_type" {
            assert_eq!(
                detail.get("data"),
                Some(&Value::map([("param", Value::from(param))])),
                "{name}"
            );
        }
        assert!(world.writes().is_empty(), "{name}");
    }
}

#[test]
fn signed_out_401() {
    let world = World::new();
    let reply = world.post("dashboard", None, body(&[("closed", strings(&["a"]))]));
    assert_eq!(reply.status, 401);
    assert_eq!(
        reply.body.get("code"),
        Some(&Value::from("rest_not_logged_in"))
    );
    assert!(world.writes().is_empty());
}

#[test]
fn registered_page_capability_403() {
    let world = World::new();
    world.page("index.php", "manage_options", None);
    let reply = world.post(
        "dashboard",
        Some(SUBSCRIBER),
        body(&[("closed", strings(&["a"]))]),
    );
    assert_eq!(reply.status, 403);
    assert_eq!(reply.body.get("code"), Some(&Value::from("rest_forbidden")));
    assert!(world.writes().is_empty());
    assert_eq!(
        world
            .save("dashboard", body(&[("closed", strings(&["a"]))]))
            .status,
        200
    );
    // A screen no registered page has is the user's own; a plugin page (`?page=`) is never the screen's.
    world.page("admin.php?page=acme", "manage_options", None);
    let reply = world.post(
        "acme-screen",
        Some(SUBSCRIBER),
        body(&[("hidden", strings(&["a"]))]),
    );
    assert_eq!(reply.status, 200);
    assert_eq!(
        world.stored(SUBSCRIBER, "metaboxhidden_acme-screen"),
        Some(PhpValue::Array(vec![(int_key(0), s("a"))]))
    );
    let reply = world.post(
        "admin",
        Some(SUBSCRIBER),
        body(&[("hidden", strings(&["a"]))]),
    );
    assert_eq!(reply.status, 200);
}

#[test]
fn capability_callback_not_called_when_static_page_admits() {
    let world = World::new();
    let calls = Rc::new(Cell::new(0));
    // Registered first, with a callback; the static page admits the administrator without it.
    world.page(
        "options-privacy.php?tab=policyguide",
        "manage_privacy_options",
        Some(Rc::new(CountingFilter {
            calls: calls.clone(),
            capability: "edit_posts",
        })),
    );
    world.page("options-privacy.php", "manage_options", None);
    let reply = world.save("options-privacy", body(&[("hidden", strings(&["a"]))]));
    assert_eq!(reply.status, 200);
    assert_eq!(calls.get(), 0);
    // A user the static page refuses: the callback is asked, and refuses too.
    let reply = world.post(
        "options-privacy",
        Some(SUBSCRIBER),
        body(&[("hidden", strings(&["a"]))]),
    );
    assert_eq!(reply.status, 403);
    assert_eq!(calls.get(), 1);
}

// ---- The redirect after Screen Options -----------------------------------------------------------------------------

#[test]
fn referer_redirect_drops_paged() {
    let world = World::new();
    let reply = world.save(
        "edit-post",
        body(&[
            ("perPage", Value::Int(5)),
            ("mode", Value::from("excerpt")),
            ("referer", Value::from("edit.php?paged=3&mode=list")),
        ]),
    );
    assert_eq!(
        ok(&reply),
        &body(&[
            ("perPage", Value::Int(5)),
            ("mode", Value::from("excerpt")),
            ("redirect", Value::from("edit.php?mode=excerpt")),
            ("location", Value::Null),
        ])
    );
    assert_eq!(
        world.stored(ADMIN_USER, "edit_post_per_page"),
        Some(PhpValue::Int(5))
    );

    let reply = world.save(
        "edit-comments",
        body(&[
            ("perPage", Value::Int(5)),
            (
                "referer",
                Value::from("edit-comments.php?paged=2&apage=2&pagenum=2"),
            ),
        ]),
    );
    assert_eq!(
        ok(&reply).get("redirect"),
        Some(&Value::from("edit-comments.php"))
    );

    // Without a referer, or with one on another host: no target.
    let reply = world.save("edit-post", body(&[("perPage", Value::Int(5))]));
    assert_eq!(ok(&reply).get("redirect"), None);
    let reply = world.save(
        "edit-post",
        body(&[
            ("perPage", Value::Int(5)),
            (
                "referer",
                Value::from("https://another.test/wp-admin/edit.php"),
            ),
        ]),
    );
    assert_eq!(ok(&reply).get("redirect"), None);
}

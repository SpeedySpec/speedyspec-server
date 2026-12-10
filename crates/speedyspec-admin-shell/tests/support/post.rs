//! A world of fakes for the plugin screen posts (`POST screens/{page}`): a classic environment whose `$_POST` is the
//! form it was entered with (and is put back when the scope is dropped), hooks whose callbacks read it and save
//! options, the options with a sanitize callback, the nonces, the capabilities and the Settings API's helpers.
#![allow(dead_code)]

use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, HashMap};
use std::rc::Rc;

use speedyspec_admin::{MemoryPageRegistry, MemoryRouteRegistry, RedirectHelpers};
use speedyspec_admin_contracts::{
    AdminCall, AdminContext, AdminError, AdminPath, AdminReply, AdminRoute, CapturedAsset,
    CapturedAssets, CapturedOutput, ClassicAdmin, ClassicEnvironment, FormPost, Interrupted,
    MenuEntry, MenuSource, RouteHandler, RouteName, RouteRegistry, ScreenEntry, ScreenScope,
};
use speedyspec_admin_shell::{
    DataExitAnswer, DatabaseHealth, ResponseCookies, RestoreGlobals, SCREENS_POST,
    ScreenExitAnswer, SettingsError, ShellFailure, ShellHelpers, ShellHooks, ShellPorts,
    form_values, shell_operations, shell_registrar,
};
use speedyspec_operation_contracts::{Identity, Value};
use speedyspec_rest_contracts::RestMethod;
use speedyspec_wp_hooks_contracts::{HookValue, Key};
use speedyspec_wp_options_contracts::{Options, OptionsError};
use speedyspec_wp_screen_contracts::{ScreenInfo, Screens};
use speedyspec_wp_scripts_contracts::DependencyKind;
use speedyspec_wp_settings_contracts::{
    AllowedGroups, AllowedOptions, SettingsApiError, SettingsErrors,
};
use speedyspec_wp_users_contracts::{Nonces, UserError, UserId, UserProfiles};

use crate::{i18n_support, meta_support};

thread_local! {
    /// What the world did, in order.
    static LOG: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
}

pub fn log(what: impl Into<String>) {
    LOG.with(|l| l.borrow_mut().push(what.into()));
}

pub fn take_log() -> Vec<String> {
    LOG.with(|l| std::mem::take(&mut *l.borrow_mut()))
}

pub const HOOK: &str = "toplevel_page_acme";
pub const ADMIN: &str = "https://site.test/wp-admin/";

/// What a hook's callback does.
#[derive(Clone)]
pub enum Callback {
    Prints(&'static str),
    /// `update_option( $option, $_POST[ $field ] )` when the field was posted.
    SavesPost {
        field: &'static str,
        option: &'static str,
    },
    /// Prints `get_option( $option )`.
    PrintsOption(&'static str),
    /// Prints `$_GET` and `$_POST` (`GET k=v;… POST k=v;…`).
    PrintsRequest,
    /// `wp_redirect( $location, $status ); exit;`.
    Redirects(&'static str, u16),
    /// `wp_die( $message, '', $status )`.
    Dies(&'static str, u16),
    /// `exit`, under a native callback: the script is ending.
    Exits,
}

#[derive(Default)]
pub struct FakeClassic {
    pub hooks: RefCell<HashMap<String, Vec<Callback>>>,
    /// Each entry, with the form it was entered with.
    pub entered: RefCell<Vec<(ScreenEntry, Option<FormPost>)>>,
    /// The superglobals while a scope is open: `$_GET` and `$_POST` (`None`: the request's own, outside any scope).
    pub request: RefCell<Option<(BTreeMap<String, String>, FormPost)>>,
    pub ending: Cell<bool>,
    pub unbound: Cell<bool>,
}

pub struct FakeScope {
    world: Rc<World>,
}

impl FakeScope {
    fn run(&self, hook: &str, args: &[Value]) -> Result<String, Interrupted> {
        let world = &self.world;
        assert!(!world.classic.ending.get(), "no PHP after an exit: {hook}");
        log(format!("fire {hook} {args:?}"));
        let callbacks = world
            .classic
            .hooks
            .borrow()
            .get(hook)
            .cloned()
            .unwrap_or_default();
        let mut html = String::new();
        for callback in callbacks {
            match callback {
                Callback::Prints(text) => html.push_str(text),
                Callback::SavesPost { field, option } => {
                    let request = world.classic.request.borrow();
                    let (_, post) = request.as_ref().expect("a scope is open");
                    let values = form_values(post);
                    if let Some((_, value)) = values.iter().find(|(k, _)| k == field) {
                        world
                            .options
                            .update_option(option, value.clone(), HookValue::Null)
                            .unwrap();
                    }
                }
                Callback::PrintsOption(option) => {
                    if let Some(HookValue::Str(value)) = world.options.stored(option) {
                        html.push_str(&value);
                    }
                }
                Callback::PrintsRequest => {
                    let request = world.classic.request.borrow();
                    let (get, post) = request.as_ref().expect("a scope is open");
                    let get: Vec<String> = get.iter().map(|(k, v)| format!("{k}={v}")).collect();
                    let post: Vec<String> = post
                        .fields
                        .iter()
                        .map(|(k, v)| format!("{k}={v}"))
                        .collect();
                    html.push_str(&format!("GET {} POST {}", get.join(";"), post.join(";")));
                }
                Callback::Redirects(location, status) => {
                    return Err(Interrupted::Redirect {
                        location: location.into(),
                        status,
                    });
                }
                Callback::Dies(message, status) => {
                    return Err(Interrupted::Died {
                        message: message.into(),
                        status,
                    });
                }
                Callback::Exits => {
                    world.classic.ending.set(true);
                    return Err(Interrupted::Exited);
                }
            }
        }
        Ok(html)
    }
}

impl ScreenScope for FakeScope {
    fn set_screen(&self) -> Result<(), AdminError> {
        assert!(!self.world.classic.ending.get(), "no PHP after an exit");
        if self.world.classic.unbound.get() {
            return Err(AdminError::Unavailable {
                area: "screen".into(),
            });
        }
        log("fire current_screen");
        Ok(())
    }
    fn do_action(&self, hook: &str, args: &[Value]) -> Result<String, Interrupted> {
        self.run(hook, args)
    }
    fn capture_action(&self, _: &str, _: &[Value], _: &[&str]) -> Vec<CapturedOutput> {
        unimplemented!()
    }
    fn capture_action_stopping(
        &self,
        hook: &str,
        args: &[Value],
    ) -> (Vec<CapturedOutput>, Option<Interrupted>) {
        match self.run(hook, args) {
            Ok(html) if html.is_empty() => (Vec::new(), None),
            Ok(html) => (vec![CapturedOutput { html, error: false }], None),
            Err(why) => (Vec::new(), Some(why)),
        }
    }
    fn capture_assets(&self, run: &mut dyn FnMut()) -> CapturedAssets {
        run();
        CapturedAssets {
            scripts: Vec::new(),
            styles: Vec::new(),
            ajaxurl: String::new(),
        }
    }
    fn call_page(&self, hook_suffix: &str) -> Result<String, Interrupted> {
        self.run(hook_suffix, &[])
    }
    fn exited(&self) -> bool {
        self.world.classic.ending.get()
    }
}

impl Drop for FakeScope {
    fn drop(&mut self) {
        log("scope restored");
        *self.world.classic.request.borrow_mut() = None;
    }
}

struct Environment(Rc<World>);

impl ClassicEnvironment for Environment {
    fn enter(
        &self,
        entry: &ScreenEntry,
        post: Option<&FormPost>,
    ) -> Result<Box<dyn ScreenScope>, AdminError> {
        // As the PHP environment: entering needs no screen; `set_screen` answers it unavailable.
        let world = &self.0;
        log(format!("enter {}", entry.screen_id));
        world
            .classic
            .entered
            .borrow_mut()
            .push((entry.clone(), post.cloned()));
        // As the PHP environment: the screen's query, the form's query over it.
        let mut get = entry.query.clone();
        let post = post.cloned().unwrap_or(FormPost {
            fields: Vec::new(),
            query: BTreeMap::new(),
        });
        get.extend(post.query.clone());
        *world.classic.request.borrow_mut() = Some((get, post));
        Ok(Box::new(FakeScope {
            world: world.clone(),
        }))
    }
}

pub struct FakeClassicAdmin;

impl ClassicAdmin for FakeClassicAdmin {
    fn plugin_page_hook(&self, page: &str, _: &str) -> Option<String> {
        (page == "acme").then(|| HOOK.to_owned())
    }
    fn user_can_access(&self, page: &AdminPath, user: Option<u64>) -> bool {
        user == Some(7) && page.as_str() == "admin.php?page=acme"
    }
    fn page_title(&self) -> String {
        "Acme".into()
    }
    fn page_parent(&self) -> Option<String> {
        None
    }
    fn resolve_legacy(&self, _: &str, _: Option<u64>) -> Option<Value> {
        unimplemented!()
    }
    fn importer_screen(&self, _: &str) -> Option<Value> {
        unimplemented!()
    }
}

pub struct FakeScreens;

impl Screens for FakeScreens {
    fn set_current(
        &self,
        _: &str,
        _: &BTreeMap<String, String>,
        _: &str,
    ) -> Result<ScreenInfo, String> {
        unimplemented!()
    }
    fn current(&self) -> Option<ScreenInfo> {
        unimplemented!()
    }
    fn restore(&self, _: Option<ScreenInfo>) {
        unimplemented!()
    }
    fn id_for_hook(&self, hook_suffix: &str) -> String {
        hook_suffix.to_owned()
    }
}

/// The options: `acme_color` is registered with `sanitize_hex_color` as its sanitize callback.
#[derive(Default)]
pub struct FakeOptions {
    pub stored: RefCell<BTreeMap<String, HookValue>>,
}

impl FakeOptions {
    pub fn stored(&self, name: &str) -> Option<HookValue> {
        self.stored.borrow().get(name).cloned()
    }
}

/// `sanitize_hex_color()`: `#` and 3 or 6 hex digits, else `''`.
fn sanitize_hex_color(value: &str) -> String {
    let digits = value.strip_prefix('#').unwrap_or("-");
    if (digits.len() == 3 || digits.len() == 6) && digits.bytes().all(|b| b.is_ascii_hexdigit()) {
        value.to_owned()
    } else {
        String::new()
    }
}

impl Options for FakeOptions {
    fn get_option(
        &self,
        name: &str,
        default: Option<HookValue>,
    ) -> Result<HookValue, OptionsError> {
        Ok(self
            .stored(name)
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
        assert_eq!(autoload, HookValue::Null, "the default autoload");
        let value = match (name, value) {
            ("acme_color", HookValue::Str(color)) => HookValue::Str(sanitize_hex_color(&color)),
            (_, value) => value,
        };
        log(format!("update_option {name} {value:?}"));
        self.stored.borrow_mut().insert(name.to_owned(), value);
        Ok(true)
    }
    fn delete_option(&self, _: &str) -> Result<bool, OptionsError> {
        unimplemented!()
    }
}

/// The `settings` area: the allowed options (`allowed_options` logged) and the settings errors.
pub struct FakeSettings {
    pub allowed: RefCell<AllowedGroups>,
    /// `allowed_options()` fails (a plugin's `allowed_options` filter died or threw).
    pub fails: Cell<bool>,
    pub errors: RefCell<Vec<SettingsError>>,
}

impl AllowedOptions for FakeSettings {
    fn allowed_options(&self) -> Result<AllowedGroups, SettingsApiError> {
        log("allowed_options");
        if self.fails.get() {
            return Err(SettingsApiError::Hook("allowed_options failed".into()));
        }
        Ok(self.allowed.borrow().clone())
    }
    fn classic_allowed_options(&self) -> Result<AllowedGroups, SettingsApiError> {
        unimplemented!("options.php reads wp_get_allowed_options()")
    }
}

impl SettingsErrors for FakeSettings {
    fn add(&self, error: SettingsError) {
        self.errors.borrow_mut().push(error);
    }
    fn all(&self) -> Vec<SettingsError> {
        self.errors.borrow().clone()
    }
}

/// A nonce is valid for its action when it is `nonce-{action}`.
pub struct FakeNonces;

impl Nonces for FakeNonces {
    fn create(&self, action: &str) -> String {
        format!("nonce-{action}")
    }
    fn verify(&self, nonce: &str, action: &str) -> Option<u8> {
        log(format!("verify {nonce} {action}"));
        (nonce == format!("nonce-{action}")).then_some(1)
    }
}

/// The current user's locale is the `WPLANG` option's, else `en_US`.
pub struct FakeProfiles(pub Rc<FakeOptions>);

impl UserProfiles for FakeProfiles {
    fn user_locale(&self, user: UserId) -> Result<String, UserError> {
        assert_eq!(
            user,
            UserId(0),
            "the current user, as get_user_locale() reads it"
        );
        Ok(match self.0.stored("WPLANG") {
            Some(HookValue::Str(locale)) if !locale.is_empty() => locale,
            _ => "en_US".into(),
        })
    }
    fn avatar_url(&self, _: UserId) -> Result<String, UserError> {
        unimplemented!()
    }
    fn user_setting(&self, _: UserId, _: &str) -> Result<Option<String>, UserError> {
        unimplemented!()
    }
    fn set_user_setting(&self, _: UserId, _: &str, _: Option<&str>) -> Result<bool, UserError> {
        unimplemented!()
    }
}

/// User 7's capabilities.
pub struct FakeIdentity(pub Rc<World>);

impl Identity for FakeIdentity {
    fn can(&self, user: Option<u64>, capability: &str, _: &[Value]) -> bool {
        log(format!("can {capability}"));
        user == Some(7) && self.0.caps.borrow().iter().any(|c| c == capability)
    }
}

/// `apply_filters()` answering a filter's override, else its value.
pub struct FakeHooks(pub Rc<World>);

impl ShellHooks for FakeHooks {
    fn apply_filters(&self, hook: &str, args: &[Value]) -> Result<Value, ShellFailure> {
        log(format!("filter {hook}"));
        Ok(self
            .0
            .filters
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

pub struct FakeHelpers {
    pub world: RefCell<Option<std::rc::Weak<World>>>,
    pub admin_init_owed: Cell<bool>,
    pub transients: RefCell<BTreeMap<String, HookValue>>,
    pub exit_answers: RefCell<Vec<Option<ScreenExitAnswer>>>,
    pub failure: RefCell<Option<ShellFailure>>,
    /// The request's admin base (`X-SS-Admin-Base`), behind `admin_url()` when set.
    pub admin_base: RefCell<Option<String>>,
}

impl FakeHelpers {
    fn world(&self) -> Rc<World> {
        self.world
            .borrow()
            .as_ref()
            .and_then(|w| w.upgrade())
            .expect("the world")
    }

    fn php(&self, what: &str) {
        assert!(
            !self.world().classic.ending.get(),
            "no PHP after an exit: {what}"
        );
    }
}

impl RedirectHelpers for FakeHelpers {
    fn admin_url(&self) -> String {
        self.php("admin_url");
        self.admin_base
            .borrow()
            .clone()
            .unwrap_or_else(|| ADMIN.into())
    }
    fn validate_redirect(&self, url: &str) -> String {
        if url.starts_with("https://site.test/") || url.starts_with('/') {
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
    fn strip_tags(&self, html: &str) -> String {
        html.to_owned()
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
        self.php("add_query_arg");
        let glue = if url.contains('?') { '&' } else { '?' };
        format!("{url}{glue}{key}={value}")
    }
    fn remove_query_args(&self, _: &[&str], url: &str) -> String {
        url.to_owned()
    }
    /// `<script>` elements dropped, as far as the tests need.
    fn kses_post(&self, html: &str) -> String {
        self.php("kses_post");
        let mut out = html.to_owned();
        while let (Some(start), Some(end)) = (out.find("<script>"), out.find("</script>")) {
            out.replace_range(start..end + "</script>".len(), "");
        }
        out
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
        "https://site.test".into()
    }
    fn admin_origin(&self) -> Option<String> {
        unimplemented!()
    }
    fn uuid4(&self) -> String {
        unimplemented!()
    }
    fn page_screen(&self, _: &str, _: AdminContext) -> ScreenEntry {
        unimplemented!()
    }
    fn menu_refuses_screen(&self, _: &str, _: AdminContext) -> bool {
        unimplemented!()
    }
    fn set_data_exit_answer(&self, _: Option<DataExitAnswer>) {
        unimplemented!()
    }
    fn captured_assets(&self, _: DependencyKind, _: &[String]) -> Vec<CapturedAsset> {
        Vec::new()
    }
    fn ajax_url(&self) -> String {
        unimplemented!()
    }
    fn number_format(&self) -> (String, String) {
        unimplemented!()
    }
    fn snapshot_globals(&self, names: &[&str]) -> RestoreGlobals {
        log(format!("snapshot {names:?}"));
        Box::new(|| log("globals restored"))
    }
    fn set_screen_exit_answer(&self, answer: Option<ScreenExitAnswer>) {
        self.exit_answers.borrow_mut().push(answer);
    }
    fn sanitize_key(&self, _: &str) -> String {
        unimplemented!()
    }
    fn user_option_name(&self, _: &str) -> String {
        unimplemented!()
    }
    fn post_types(&self) -> Vec<String> {
        vec!["post".into(), "page".into()]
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
        self.admin_init_owed.get()
    }
    fn options_head(&self) -> String {
        String::new()
    }
    /// Tags and the surrounding white space dropped, as far as the tests need.
    fn sanitize_text_field(&self, text: &str) -> String {
        self.php("sanitize_text_field");
        log(format!("sanitize_text_field {text}"));
        text.trim().to_owned()
    }
    fn set_transient(&self, name: &str, value: HookValue, expiration: i64) -> bool {
        self.php("set_transient");
        log(format!("set_transient {name} {expiration}"));
        self.transients.borrow_mut().insert(name.to_owned(), value);
        true
    }
    fn load_default_textdomain(&self, locale: &str) -> bool {
        log(format!("load_default_textdomain {locale}"));
        true
    }
    /// The posted `_wp_http_referer`, as `wp_get_referer()` reads `$_REQUEST`.
    fn wp_get_referer(&self) -> Option<String> {
        self.php("wp_get_referer");
        let world = self.world();
        let request = world.classic.request.borrow();
        let (_, post) = request.as_ref().expect("the screen is entered");
        post.fields
            .iter()
            .rev()
            .find(|(k, _)| k == "_wp_http_referer")
            .map(|(_, v)| self.validate_redirect(v))
            .filter(|v| !v.is_empty())
    }
    fn deprecated_argument(&self, function: &str, version: &str, message: &str) {
        log(format!(
            "_deprecated_argument {function} {version} {message}"
        ));
    }
    fn sanitize_url(&self, url: &str) -> String {
        url.to_owned()
    }
    /// `&` as `&#038;`, as esc_url() writes it.
    fn esc_url(&self, url: &str) -> String {
        url.replace('&', "&#038;")
    }
    fn has_action(&self, hook: &str) -> bool {
        self.php("has_action");
        self.world().classic.hooks.borrow().contains_key(hook)
    }
    fn take_failure(&self) -> Option<ShellFailure> {
        self.failure.borrow_mut().take()
    }
}

struct Unused;

impl MenuSource for Unused {
    fn entries(&self, _: Option<u64>) -> Result<Vec<MenuEntry>, AdminError> {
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
        unimplemented!()
    }
}

pub struct World {
    pub pages: Rc<MemoryPageRegistry>,
    pub classic: FakeClassic,
    pub helpers: Rc<FakeHelpers>,
    pub options: Rc<FakeOptions>,
    /// The `settings` area: the allowed options and the settings errors.
    pub settings: Rc<FakeSettings>,
    pub settings_bound: Cell<bool>,
    pub caps: RefCell<Vec<String>>,
    pub filters: RefCell<HashMap<String, Value>>,
    pub nonces_bound: Cell<bool>,
    pub profiles_bound: Cell<bool>,
    pub multisite: Cell<bool>,
}

impl World {
    pub fn new() -> Rc<World> {
        let world = Rc::new(World {
            pages: Rc::new(MemoryPageRegistry::new()),
            classic: FakeClassic::default(),
            helpers: Rc::new(FakeHelpers {
                world: RefCell::new(None),
                admin_init_owed: Cell::new(true),
                transients: RefCell::new(BTreeMap::new()),
                exit_answers: RefCell::new(Vec::new()),
                failure: RefCell::new(None),
                admin_base: RefCell::new(None),
            }),
            options: Rc::new(FakeOptions::default()),
            settings: Rc::new(FakeSettings {
                allowed: RefCell::new(vec![
                    ("acme".into(), vec!["acme_color".into(), "acme_list".into()]),
                    ("options".into(), Vec::new()),
                ]),
                fails: Cell::new(false),
                errors: RefCell::new(Vec::new()),
            }),
            settings_bound: Cell::new(true),
            caps: RefCell::new(vec!["manage_options".into()]),
            filters: RefCell::new(HashMap::new()),
            nonces_bound: Cell::new(true),
            profiles_bound: Cell::new(false),
            multisite: Cell::new(false),
        });
        *world.helpers.world.borrow_mut() = Some(Rc::downgrade(&world));
        take_log();
        world
    }

    pub fn on(&self, hook: &str, callbacks: Vec<Callback>) {
        self.classic
            .hooks
            .borrow_mut()
            .insert(hook.to_owned(), callbacks);
    }

    pub fn ports(self: &Rc<Self>) -> ShellPorts {
        ShellPorts {
            identity: Rc::new(FakeIdentity(self.clone())),
            pages: self.pages.clone(),
            routes: Rc::new(MemoryRouteRegistry::new()),
            menu: Rc::new(Unused),
            options: self.options.clone(),
            meta: Rc::new(meta_support::UnusedMeta),
            users: None,
            profiles: self
                .profiles_bound
                .get()
                .then(|| Rc::new(FakeProfiles(self.options.clone())) as Rc<dyn UserProfiles>),
            capabilities: None,
            user_sites: None,
            auth: None,
            tokens: None,
            changes: None,
            nonces: self
                .nonces_bound
                .get()
                .then(|| Rc::new(FakeNonces) as Rc<dyn Nonces>),
            sites: None,
            settings_allowed: self
                .settings_bound
                .get()
                .then(|| self.settings.clone() as Rc<dyn AllowedOptions>),
            settings_errors: self
                .settings_bound
                .get()
                .then(|| self.settings.clone() as Rc<dyn SettingsErrors>),
            text_domains: None,
            translation_files: Rc::new(i18n_support::UnusedFiles),
            screens: (!self.classic.unbound.get()).then(|| Rc::new(FakeScreens) as Rc<dyn Screens>),
            scripts: None,
            styles: None,
            modules: None,
            classic: Rc::new(Environment(self.clone())),
            classic_admin: Rc::new(FakeClassicAdmin),
            cookies: Rc::new(Unused),
            helpers: self.helpers.clone(),
            hooks: Rc::new(FakeHooks(self.clone())),
            multisite: self.multisite.get(),
            runtime_version: "0.0.0-test",
            database: Rc::new(Unused),
            members: None,
            token_scopes: None,
            read_only: Rc::new(|| false),
        }
    }

    /// `POST screens/{page}` with `action_url` (none for `None`) and the form-encoded `body`, as `user`, through the
    /// route the registrar registers and its operation's handler.
    pub fn post(
        self: &Rc<Self>,
        page: &str,
        user: Option<u64>,
        action_url: Option<&str>,
        query: &[(&str, &str)],
        body: &str,
    ) -> AdminReply {
        let routes = MemoryRouteRegistry::new();
        let world = self.clone();
        shell_registrar(Rc::new(move || world.ports()))(self.pages.as_ref(), &routes);
        let route: AdminRoute = routes
            .routes()
            .into_iter()
            .find(|r| r.name.as_str() == SCREENS_POST)
            .expect("the route");
        assert_eq!(route.methods, [RestMethod::Post]);
        let RouteHandler::Operation(operation_name) = &route.handler else {
            panic!("an operation route");
        };
        let world = self.clone();
        let operation = shell_operations(Rc::new(move || world.ports()))
            .into_iter()
            .find(|o| o.spec.name.as_str() == operation_name)
            .expect("the operation");
        let mut query: BTreeMap<String, Value> = query
            .iter()
            .map(|(k, v)| ((*k).to_owned(), Value::from(*v)))
            .collect();
        if let Some(url) = action_url {
            query.insert("action_url".into(), Value::from(url));
        }
        let call = AdminCall {
            route: RouteName::new(SCREENS_POST).unwrap(),
            method: RestMethod::Post,
            path_params: BTreeMap::from([("page".to_owned(), Value::from(page))]),
            query,
            body: Value::Map(Default::default()),
            user,
            headers: BTreeMap::from([(
                "content_type".to_owned(),
                vec!["application/x-www-form-urlencoded".to_owned()],
            )]),
            raw_body: body.as_bytes().to_vec(),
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
            Err(AdminError::Unavailable { area }) => {
                speedyspec_admin_contracts::unavailable_reply(&area)
            }
            Err(other) => panic!("{other:?}"),
        }
    }

    /// The exit answer the route set, built as the shutdown function builds it.
    pub fn exit_body(&self) -> (u16, Value) {
        let answer = self
            .helpers
            .exit_answers
            .borrow()
            .iter()
            .flatten()
            .next()
            .cloned()
            .expect("an exit answer was set");
        self.classic.ending.set(false);
        answer(&[])
    }

    /// The hooks fired, in order.
    pub fn fired(log: &[String]) -> Vec<String> {
        log.iter()
            .filter_map(|l| l.strip_prefix("fire "))
            .map(|l| l.split(' ').next().unwrap().to_owned())
            .collect()
    }
}

pub fn text<'a>(value: &'a Value, key: &str) -> &'a str {
    match value.get(key) {
        Some(Value::String(s)) => s,
        other => panic!("{key}: {other:?} in {value:?}"),
    }
}

/// A PHP list of strings.
pub fn list(items: &[&str]) -> HookValue {
    HookValue::Array(
        items
            .iter()
            .enumerate()
            .map(|(i, s)| (Key::Int(i as i64), HookValue::Str((*s).to_owned())))
            .collect(),
    )
}

//! The notices and screen assets routes over fakes for every port: the page lookup (`_wp_admin_native_page_screen()`:
//! 404, 403, classic screens), the notice actions per context, each callback on its own, the baseline scripts, the
//! excluded handles, the frame's stylesheets, the screen's globals, and unbound areas.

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
    CapturedAsset, CapturedAssets, CapturedOutput, ClassicAdmin, ClassicEnvironment, ComponentId,
    FormPost, Interrupted, MenuEntry, MenuSource, PageData, PageRegistry, RouteHandler, RouteName,
    RouteRegistry, ScreenCallback, ScreenEntry, ScreenScope,
};
use speedyspec_admin_shell::{
    DataExitAnswer, DatabaseHealth, NOTICES, ResponseCookies, RestoreGlobals, SCREEN_ASSETS,
    ShellFailure, ShellHelpers, ShellHooks, ShellPorts, shell_operations, shell_registrar,
};
use speedyspec_operation_contracts::{Identity, Kind, Value};
use speedyspec_rest_contracts::RestMethod;
use speedyspec_wp_hooks_contracts::HookValue;
use speedyspec_wp_options_contracts::{Options, OptionsError};
use speedyspec_wp_screen_contracts::{ScreenInfo, Screens};
use speedyspec_wp_scripts_contracts::{Dependencies, Dependency, DependencyKind};
use speedyspec_wp_users_contracts::UserId;

thread_local! {
    /// What the routes ran, in order.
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

struct FakeMenu;

impl MenuSource for FakeMenu {
    fn entries(&self, _: Option<u64>) -> Result<Vec<MenuEntry>, AdminError> {
        log("classic menu");
        Ok(Vec::new())
    }
}

/// A script or style registry: what is registered and what is queued.
struct FakeRegistry {
    kind: DependencyKind,
    registered: RefCell<Vec<Dependency>>,
    queue: RefCell<Vec<String>>,
}

impl FakeRegistry {
    fn new(kind: DependencyKind) -> Rc<Self> {
        Rc::new(FakeRegistry {
            kind,
            registered: RefCell::new(Vec::new()),
            queue: RefCell::new(Vec::new()),
        })
    }

    fn add(&self, handle: &str, src: &str, deps: &[&str]) {
        self.registered.borrow_mut().push(Dependency {
            handle: handle.into(),
            src: src.into(),
            deps: deps.iter().map(|d| (*d).to_owned()).collect(),
            ver: None,
            media: String::new(),
            data: String::new(),
            before: Vec::new(),
            after: Vec::new(),
            translations_path: String::new(),
            conditional: String::new(),
            rtl_src: None,
            rtl_replace: false,
        });
    }

    fn enqueue(&self, handle: &str) {
        let mut queue = self.queue.borrow_mut();
        if !queue.iter().any(|h| h == handle) {
            queue.push(handle.to_owned());
        }
    }

    fn add_inline(&self, handle: &str, code: &str) {
        if let Some(dep) = self
            .registered
            .borrow_mut()
            .iter_mut()
            .find(|d| d.handle == handle)
        {
            dep.after.push(code.into());
        }
    }

    /// `_wp_admin_captured_assets()` as far as the tests read it: dependencies first; a handle without a file is
    /// left out.
    fn captured(&self, handles: &[String]) -> Vec<CapturedAsset> {
        let mut ordered: Vec<String> = Vec::new();
        fn visit(registry: &FakeRegistry, handle: &str, ordered: &mut Vec<String>) {
            if ordered.iter().any(|h| h == handle) {
                return;
            }
            let Some(dep) = registry.registered(handle) else {
                return;
            };
            for d in &dep.deps {
                visit(registry, d, ordered);
            }
            ordered.push(handle.to_owned());
        }
        for handle in handles {
            visit(self, handle, &mut ordered);
        }
        ordered
            .into_iter()
            .filter_map(|handle| {
                let dep = self.registered(&handle)?;
                (!dep.src.is_empty()).then(|| asset(&handle, &dep.src, self.kind))
            })
            .collect()
    }
}

fn asset(handle: &str, src: &str, kind: DependencyKind) -> CapturedAsset {
    CapturedAsset {
        handle: handle.into(),
        src: src.into(),
        same_origin: true,
        data: String::new(),
        before: String::new(),
        after: String::new(),
        translations: String::new(),
        media: match kind {
            DependencyKind::Scripts => String::new(),
            DependencyKind::Styles => "all".into(),
        },
    }
}

impl Dependencies for FakeRegistry {
    fn kind(&self) -> DependencyKind {
        self.kind
    }
    fn queue(&self) -> Vec<String> {
        self.queue.borrow().clone()
    }
    fn registered(&self, handle: &str) -> Option<Dependency> {
        self.registered
            .borrow()
            .iter()
            .find(|d| d.handle == handle)
            .cloned()
    }
    fn load_order(&self, _: &[String]) -> Vec<String> {
        unimplemented!()
    }
    fn base_url(&self) -> String {
        unimplemented!()
    }
    fn content_url(&self) -> String {
        unimplemented!()
    }
    fn translations(&self, _: &str) -> Option<String> {
        unimplemented!()
    }
}

/// The current screen, as the environment sets it.
#[derive(Default)]
struct FakeScreens {
    current: RefCell<Option<ScreenInfo>>,
}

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
        self.current.borrow().clone()
    }
    fn restore(&self, _: Option<ScreenInfo>) {
        unimplemented!()
    }
    fn id_for_hook(&self, _: &str) -> String {
        unimplemented!()
    }
}

/// What a hook's callback does: prints (or fails), and queues scripts and styles.
#[derive(Clone)]
struct Callback {
    output: CapturedOutput,
    scripts: Vec<&'static str>,
    styles: Vec<&'static str>,
    /// Inline CSS added to a style: `(handle, code)`.
    inline: Vec<(&'static str, &'static str)>,
    /// Calls `exit`: the request is ending.
    exits: bool,
}

fn prints(html: &str) -> Callback {
    Callback {
        output: CapturedOutput {
            html: html.into(),
            error: false,
        },
        scripts: Vec::new(),
        styles: Vec::new(),
        inline: Vec::new(),
        exits: false,
    }
}

fn fails() -> Callback {
    Callback {
        output: CapturedOutput {
            html: String::new(),
            error: true,
        },
        scripts: Vec::new(),
        styles: Vec::new(),
        inline: Vec::new(),
        exits: false,
    }
}

fn queues(scripts: &[&'static str], styles: &[&'static str]) -> Callback {
    Callback {
        scripts: scripts.to_vec(),
        styles: styles.to_vec(),
        ..prints("")
    }
}

/// How entering a screen goes.
#[derive(Clone, Copy, Default, PartialEq)]
enum Entering {
    #[default]
    Enters,
    Unbound,
    Fails,
}

/// The classic screen environment: the callbacks of each hook, and what was entered and fired.
#[derive(Default)]
struct FakeClassic {
    entering: Cell<Entering>,
    hooks: RefCell<HashMap<String, Vec<Callback>>>,
    entered: RefCell<Vec<ScreenEntry>>,
    fired: RefCell<Vec<(String, Vec<Value>)>>,
    /// The callbacks each captured action was told to skip.
    skipped: RefCell<Vec<Vec<String>>>,
    /// A callback called `exit`.
    exited: Cell<bool>,
}

struct FakeScope {
    world: Rc<World>,
}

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
    fn do_action(&self, _: &str, _: &[Value]) -> Result<String, Interrupted> {
        unimplemented!()
    }
    fn capture_action(&self, hook: &str, args: &[Value], skip: &[&str]) -> Vec<CapturedOutput> {
        log(format!("capture_action {hook}"));
        let classic = &self.world.classic;
        assert!(!classic.exited.get(), "no PHP after an exit");
        classic
            .fired
            .borrow_mut()
            .push((hook.to_owned(), args.to_vec()));
        classic
            .skipped
            .borrow_mut()
            .push(skip.iter().map(|s| (*s).to_owned()).collect());
        let callbacks = classic
            .hooks
            .borrow()
            .get(hook)
            .cloned()
            .unwrap_or_default();
        let mut captured = Vec::new();
        for callback in callbacks {
            if callback.exits {
                classic.exited.set(true);
                captured.push(CapturedOutput {
                    html: String::new(),
                    error: true,
                });
                break;
            }
            captured.push({
                self.world.queue(&callback.scripts, &callback.styles);
                if let Some(styles) = &self.world.styles {
                    for (handle, code) in &callback.inline {
                        styles.add_inline(handle, code);
                    }
                }
                callback.output
            });
        }
        captured
    }
    fn exited(&self) -> bool {
        self.world.classic.exited.get()
    }
    fn capture_assets(&self, run: &mut dyn FnMut()) -> CapturedAssets {
        let (Some(scripts), Some(styles)) = (&self.world.scripts, &self.world.styles) else {
            run();
            return CapturedAssets {
                scripts: Vec::new(),
                styles: Vec::new(),
                ajaxurl: "/wp-admin/admin-ajax.php".into(),
            };
        };
        let (scripts_before, styles_before) = (scripts.queue(), styles.queue());
        run();
        let added = |registry: &FakeRegistry, before: &[String]| {
            let new: Vec<String> = registry
                .queue()
                .into_iter()
                .filter(|h| !before.contains(h))
                .collect();
            registry.captured(&new)
        };
        CapturedAssets {
            scripts: added(scripts, &scripts_before),
            styles: added(styles, &styles_before),
            ajaxurl: "/wp-admin/admin-ajax.php".into(),
        }
    }
    fn call_page(&self, _: &str) -> Result<String, Interrupted> {
        unimplemented!()
    }
}

impl Drop for FakeScope {
    fn drop(&mut self) {
        log("scope restored");
        self.world.screens.current.borrow_mut().take();
    }
}

struct Environment(Rc<World>);

impl ClassicEnvironment for Environment {
    fn enter(
        &self,
        entry: &ScreenEntry,
        post: Option<&FormPost>,
    ) -> Result<Box<dyn ScreenScope>, AdminError> {
        assert!(post.is_none(), "a GET");
        let world = &self.0;
        match world.classic.entering.get() {
            Entering::Unbound => {
                return Err(AdminError::Unavailable {
                    area: "screen".into(),
                });
            }
            Entering::Fails => {
                return Err(AdminError::Handler {
                    code: "ss_admin_screen_failed".into(),
                    message: "A current_screen callback failed.".into(),
                    status: 500,
                });
            }
            Entering::Enters => {}
        }
        log(format!("enter {}", entry.screen_id));
        world.classic.entered.borrow_mut().push(entry.clone());
        *world.screens.current.borrow_mut() = Some(ScreenInfo {
            id: entry.screen_id.clone(),
            base: entry.screen_id.clone(),
            post_type: entry.typenow.clone().unwrap_or_default(),
            taxonomy: String::new(),
        });
        Ok(Box::new(FakeScope {
            world: world.clone(),
        }))
    }
}

/// Classic screens by path.
#[derive(Default)]
struct FakeClassicAdmin {
    legacy: RefCell<HashMap<String, Value>>,
}

impl ClassicAdmin for FakeClassicAdmin {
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
    fn resolve_legacy(&self, path: &str, user: Option<u64>) -> Option<Value> {
        assert_eq!(user, Some(7));
        self.legacy.borrow().get(path).cloned()
    }
    fn importer_screen(&self, _: &str) -> Option<Value> {
        panic!("never an importer screen")
    }
}

/// A page's `screen_setup` or `screen_scripts`: logged, with its screen and query, and what it queues.
struct FakeScreenHook {
    name: &'static str,
    /// Calls `exit`.
    exits: bool,
    world: RefCell<Option<Rc<World>>>,
    scripts: Vec<&'static str>,
    styles: Vec<&'static str>,
}

impl ScreenCallback for FakeScreenHook {
    fn call(&self, screen_id: &str, query: &BTreeMap<String, String>) -> Result<(), AdminError> {
        log(format!("{} {screen_id} {query:?}", self.name));
        if let Some(world) = &*self.world.borrow() {
            assert!(!world.classic.exited.get(), "no PHP after an exit");
            world.queue(&self.scripts, &self.styles);
            if self.exits {
                world.classic.exited.set(true);
            }
        }
        Err(AdminError::Handler {
            code: "ignored".into(),
            message: "a failing screen hook fails alone".into(),
            status: 500,
        })
    }
}

#[derive(Default)]
struct FakeHelpers {
    exit_answers: RefCell<Vec<Option<speedyspec_admin_shell::ScreenExitAnswer>>>,
    /// The shutdown function is building the exit answer: PHP runs again.
    at_shutdown: Cell<bool>,
    failure: RefCell<Option<ShellFailure>>,
    captured_calls: RefCell<Vec<(DependencyKind, Vec<String>)>>,
    world: RefCell<Option<std::rc::Weak<World>>>,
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
    fn strip_tags(&self, _: &str) -> String {
        unimplemented!()
    }
    fn home_url(&self, _: &str) -> String {
        unimplemented!()
    }
    fn is_rtl(&self) -> bool {
        true
    }
    fn timezone_string(&self) -> String {
        unimplemented!()
    }
    fn add_query_arg(&self, _: &str, _: &str, _: &str) -> String {
        unimplemented!()
    }
    fn remove_query_args(&self, _: &[&str], _: &str) -> String {
        unimplemented!()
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
        unimplemented!()
    }
    fn admin_origin(&self) -> Option<String> {
        unimplemented!()
    }
    fn uuid4(&self) -> String {
        unimplemented!()
    }
    /// A plugin page (`admin.php?page=acme`) is `toplevel_page_acme`; any other file its name, with the context's
    /// suffix.
    fn page_screen(&self, lookup: &str, context: AdminContext) -> ScreenEntry {
        let (file, query) = lookup.split_once('?').unwrap_or((lookup, ""));
        let query: BTreeMap<String, String> = query
            .split('&')
            .filter(|p| !p.is_empty())
            .map(|p| {
                let (k, v) = p.split_once('=').unwrap_or((p, ""));
                (k.to_owned(), v.to_owned())
            })
            .collect();
        let (id, hook_suffix) = match query.get("page") {
            Some(page) => (
                format!("toplevel_page_{page}"),
                format!("toplevel_page_{page}"),
            ),
            None => {
                let file = file.rsplit('/').next().unwrap_or(file);
                let id = match file {
                    "index.php" => "dashboard".to_owned(),
                    other => other.trim_end_matches(".php").to_owned(),
                };
                let id = match context {
                    AdminContext::Site => id,
                    other => format!("{id}-{}", other.as_str()),
                };
                (id, file.to_owned())
            }
        };
        ScreenEntry {
            screen_id: id,
            query,
            pagenow: Some(file.into()),
            hook_suffix: Some(hook_suffix),
            plugin_page: None,
            title: None,
            parent_file: None,
            submenu_file: None,
            typenow: Some("post".into()),
            page_hook: None,
        }
    }
    fn menu_refuses_screen(&self, _: &str, _: AdminContext) -> bool {
        unimplemented!()
    }
    fn set_data_exit_answer(&self, _: Option<DataExitAnswer>) {
        unimplemented!()
    }
    fn captured_assets(&self, kind: DependencyKind, handles: &[String]) -> Vec<CapturedAsset> {
        log(format!("captured_assets {kind:?} {handles:?}"));
        if let Some(world) = self.world.borrow().as_ref().and_then(|w| w.upgrade()) {
            assert!(
                !world.classic.exited.get() || self.at_shutdown.get(),
                "no PHP after an exit"
            );
        }
        self.captured_calls
            .borrow_mut()
            .push((kind, handles.to_vec()));
        let world = self.world.borrow().as_ref().and_then(|w| w.upgrade());
        let Some(world) = world else {
            return Vec::new();
        };
        let registry = match kind {
            DependencyKind::Scripts => &world.scripts,
            DependencyKind::Styles => &world.styles,
        };
        registry
            .as_ref()
            .map_or_else(Vec::new, |r| r.captured(handles))
    }
    fn ajax_url(&self) -> String {
        "/wp-admin/admin-ajax.php".into()
    }
    fn number_format(&self) -> (String, String) {
        (".".into(), ",".into())
    }
    fn snapshot_globals(&self, names: &[&str]) -> RestoreGlobals {
        log(format!("snapshot {names:?}"));
        Box::new(|| log("globals restored"))
    }
    fn set_screen_exit_answer(&self, answer: Option<speedyspec_admin_shell::ScreenExitAnswer>) {
        log(format!("exit answer set: {}", answer.is_some()));
        self.exit_answers.borrow_mut().push(answer);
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

struct World {
    identity: Rc<FakeIdentity>,
    pages: Rc<MemoryPageRegistry>,
    classic: FakeClassic,
    classic_admin: Rc<FakeClassicAdmin>,
    helpers: Rc<FakeHelpers>,
    screens: Rc<FakeScreens>,
    scripts: Option<Rc<FakeRegistry>>,
    styles: Option<Rc<FakeRegistry>>,
    multisite: bool,
}

/// The baseline scripts, with jQuery's parts and wp-a11y's dependency, and the frame's stylesheets.
fn registries() -> (Rc<FakeRegistry>, Rc<FakeRegistry>) {
    let scripts = FakeRegistry::new(DependencyKind::Scripts);
    scripts.add("jquery-core", "/wp-includes/js/jquery/jquery.js", &[]);
    scripts.add(
        "jquery-migrate",
        "/wp-includes/js/jquery/jquery-migrate.js",
        &[],
    );
    scripts.add("jquery", "", &["jquery-core", "jquery-migrate"]);
    scripts.add("hoverIntent", "/wp-includes/js/hoverIntent.js", &["jquery"]);
    scripts.add("utils", "/wp-includes/js/utils.js", &[]);
    scripts.add("wp-dom-ready", "/wp-includes/js/dist/dom-ready.js", &[]);
    scripts.add("wp-a11y", "/wp-includes/js/dist/a11y.js", &["wp-dom-ready"]);
    scripts.add("acme", "/wp-content/plugins/acme/acme.js", &["jquery"]);
    scripts.add("acme-setup", "/wp-content/plugins/acme/setup.js", &[]);
    scripts.add("acme-notice", "/wp-content/plugins/acme/notice.js", &[]);
    scripts.add("core-only", "/wp-admin/js/core-only.js", &[]);
    for handle in ["inline-edit-post", "plugin-install", "privacy-tools"] {
        scripts.add(handle, &format!("/wp-admin/js/{handle}.js"), &[]);
    }
    let styles = FakeRegistry::new(DependencyKind::Styles);
    for handle in [
        "dashicons",
        "buttons",
        "common",
        "forms",
        "edit",
        "admin-menu",
    ] {
        styles.add(handle, &format!("/wp-admin/css/{handle}.css"), &[]);
    }
    styles.add("common-rtl", "/wp-admin/css/common-rtl.css", &[]);
    styles.add(
        "acme-style",
        "/wp-content/plugins/acme/acme.css",
        &["common"],
    );
    (scripts, styles)
}

impl World {
    fn new() -> Rc<World> {
        Self::build(true, false)
    }

    fn build(scripts_bound: bool, multisite: bool) -> Rc<World> {
        let identity = Rc::new(FakeIdentity::default());
        identity
            .caps
            .borrow_mut()
            .extend(["read".to_owned(), "manage_options".to_owned()]);
        let (scripts, styles) = registries();
        let world = Rc::new(World {
            identity,
            pages: Rc::new(MemoryPageRegistry::new()),
            classic: FakeClassic::default(),
            classic_admin: Rc::new(FakeClassicAdmin::default()),
            helpers: Rc::new(FakeHelpers::default()),
            screens: Rc::new(FakeScreens::default()),
            scripts: scripts_bound.then_some(scripts),
            styles: scripts_bound.then_some(styles),
            multisite,
        });
        *world.helpers.world.borrow_mut() = Some(Rc::downgrade(&world));
        take_log();
        world
    }

    fn queue(&self, scripts: &[&str], styles: &[&str]) {
        if let (Some(s), Some(st)) = (&self.scripts, &self.styles) {
            scripts.iter().for_each(|h| s.enqueue(h));
            styles.iter().for_each(|h| st.enqueue(h));
        }
    }

    fn on(&self, hook: &str, callbacks: Vec<Callback>) {
        self.classic
            .hooks
            .borrow_mut()
            .insert(hook.to_owned(), callbacks);
    }

    fn ports(self: &Rc<Self>) -> ShellPorts {
        ShellPorts {
            identity: self.identity.clone(),
            pages: self.pages.clone(),
            routes: Rc::new(MemoryRouteRegistry::new()),
            menu: Rc::new(FakeMenu),
            options: Rc::new(Unused),
            meta: Rc::new(meta_support::UnusedMeta),
            users: None,
            capabilities: None,
            user_sites: None,
            auth: None,
            tokens: None,
            changes: None,
            nonces: None,
            sites: None,
            text_domains: None,
            translation_files: Rc::new(i18n_support::UnusedFiles),
            screens: Some(self.screens.clone()),
            scripts: self.scripts.clone().map(|r| r as Rc<dyn Dependencies>),
            styles: self.styles.clone().map(|r| r as Rc<dyn Dependencies>),
            modules: None,
            classic: Rc::new(Environment(self.clone())),
            classic_admin: self.classic_admin.clone(),
            cookies: Rc::new(Unused),
            helpers: self.helpers.clone(),
            hooks: Rc::new(Unused),
            multisite: self.multisite,
            runtime_version: "0.0.0-test",
            database: Rc::new(Unused),
        }
    }

    /// `GET {route}` with `query`, as `user`, through the route the registrar registers and the operation's handler.
    fn get(self: &Rc<Self>, name: &str, user: Option<u64>, query: &[(&str, &str)]) -> AdminReply {
        let routes = MemoryRouteRegistry::new();
        let world = self.clone();
        shell_registrar(Rc::new(move || world.ports()))(self.pages.as_ref(), &routes);
        let route: AdminRoute = routes
            .routes()
            .into_iter()
            .find(|r| r.name.as_str() == name)
            .expect("the route");
        assert_eq!(route.methods, vec![RestMethod::Get]);
        let RouteHandler::Operation(operation_name) = &route.handler else {
            panic!("an operation route");
        };
        let world = self.clone();
        let operation = shell_operations(Rc::new(move || world.ports()))
            .into_iter()
            .find(|o| o.spec.name.as_str() == operation_name)
            .expect("the operation");
        assert_eq!(operation.spec.kind, Kind::Query);
        assert!(operation.spec.exposed_on("rest"));
        assert!(!operation.spec.exposed_on("abilities"));
        let call = AdminCall {
            route: RouteName::new(name).unwrap(),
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

    fn notices(self: &Rc<Self>, query: &[(&str, &str)]) -> AdminReply {
        self.get(NOTICES, Some(7), query)
    }

    fn assets(self: &Rc<Self>, query: &[(&str, &str)]) -> AdminReply {
        self.get(SCREEN_ASSETS, Some(7), query)
    }

    /// Registers a page at `path` with `capability`, and its screen hooks (each queuing what it is given).
    fn register(
        self: &Rc<Self>,
        path: &str,
        capability: &str,
        setup: Option<(&[&'static str], &[&'static str])>,
        scripts: Option<(&[&'static str], &[&'static str])>,
    ) {
        let hook = |name: &'static str, queued: Option<(&[&'static str], &[&'static str])>| {
            queued.map(|(scripts, styles)| {
                Rc::new(FakeScreenHook {
                    name,
                    exits: false,
                    world: RefCell::new(Some(self.clone())),
                    scripts: scripts.to_vec(),
                    styles: styles.to_vec(),
                }) as Rc<dyn ScreenCallback>
            })
        };
        self.pages
            .register(AdminPage {
                path: AdminPath::new(path).unwrap(),
                title: path.into(),
                capability: capability.into(),
                capability_filter: None,
                component: ComponentId::new("acme/page").unwrap(),
                module: Some("acme".into()),
                menu: None,
                text_domains: vec![],
                script_translations: vec![],
                parts: vec![],
                data: PageData::None,
                writes: vec![],
                legacy_queries: vec![],
                screen_setup: hook("screen_setup", setup),
                screen_scripts: hook("screen_scripts", scripts),
                screen_render: None,
            })
            .unwrap();
    }

    /// Gives the page at `path` a `screen_setup` or `screen_render` that queues `scripts` (and exits, when told).
    fn set_hook(
        self: &Rc<Self>,
        path: &str,
        name: &'static str,
        scripts: &[&'static str],
        exits: bool,
    ) {
        let mut page = self.pages.get(&AdminPath::new(path).unwrap()).unwrap();
        let hook = Some(Rc::new(FakeScreenHook {
            name,
            exits,
            world: RefCell::new(Some(self.clone())),
            scripts: scripts.to_vec(),
            styles: Vec::new(),
        }) as Rc<dyn ScreenCallback>);
        match name {
            "screen_setup" => page.screen_setup = hook,
            "screen_render" => page.screen_render = hook,
            other => panic!("{other}"),
        }
        self.pages.register(page).unwrap();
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

fn keys(value: &Value) -> Vec<String> {
    let Value::Map(map) = value else {
        panic!("not a map: {}", json(value))
    };
    map.keys().cloned().collect()
}

fn handles(list: &Value) -> Vec<String> {
    let Value::List(items) = list else {
        panic!("not a list: {}", json(list))
    };
    items
        .iter()
        .map(|item| match get(item, &["handle"]) {
            Value::String(h) => h.clone(),
            other => panic!("{other:?}"),
        })
        .collect()
}

fn notice(html: &str, error: bool) -> Value {
    Value::map([("html", Value::from(html)), ("error", Value::Bool(error))])
}

/// The baseline as `_wp_admin_with_baseline_scripts()` lists it here: with its dependencies, in load order
/// (`jquery` has no file).
fn baseline() -> Vec<String> {
    [
        "jquery-core",
        "jquery-migrate",
        "hoverIntent",
        "utils",
        "wp-dom-ready",
        "wp-a11y",
    ]
    .iter()
    .map(|h| (*h).to_owned())
    .collect()
}

fn strings(list: &[&str]) -> Value {
    Value::List(list.iter().map(|s| Value::from(*s)).collect())
}

// ---- Notices -----------------------------------------------------------------------------------------------------

#[test]
fn notices_per_callback_in_order() {
    let world = World::new();
    world.register(
        "admin.php?page=acme",
        "manage_options",
        Some((&["acme-setup"], &[])),
        None,
    );
    world.on(
        "admin_notices",
        vec![
            prints("<div class=\"notice\">A</div>"),
            Callback {
                scripts: vec!["acme-notice"],
                ..prints("<div>B</div>")
            },
        ],
    );
    world.on("all_admin_notices", vec![prints("<div>C</div>")]);
    let reply = world.notices(&[("path", "admin.php?page=acme")]);
    assert_eq!(reply.status, 200, "{}", json(&reply.body));
    assert_eq!(keys(&reply.body), ["notices", "assets"]);
    assert_eq!(
        get(&reply.body, &["notices"]),
        &Value::List(vec![
            notice("<div class=\"notice\">A</div>", false),
            notice("<div>B</div>", false),
            notice("<div>C</div>", false),
        ])
    );
    let assets = get(&reply.body, &["assets"]);
    assert_eq!(keys(assets), ["scripts", "styles", "ajaxurl", "baseline"]);
    // What the callbacks queued, after the baseline; what the screen's setup queued is not theirs.
    let mut expected = baseline();
    expected.push("acme-notice".into());
    assert_eq!(handles(get(assets, &["scripts"])), expected);
    assert_eq!(
        get(assets, &["baseline"]),
        &Value::List(baseline().into_iter().map(Value::from).collect())
    );
    assert_eq!(
        get(assets, &["ajaxurl"]),
        &Value::from("/wp-admin/admin-ajax.php")
    );
    // A script as `_wp_admin_captured_assets()` lists it.
    let Value::List(scripts) = get(assets, &["scripts"]) else {
        panic!()
    };
    assert_eq!(
        keys(&scripts[0]),
        [
            "handle",
            "src",
            "sameOrigin",
            "data",
            "before",
            "after",
            "translations"
        ]
    );
    // The page's classic screen, entered as its GET; the setup before the notices, the globals put back after.
    let entered = world.classic.entered.borrow();
    assert_eq!(entered.len(), 1);
    assert_eq!(entered[0].screen_id, "toplevel_page_acme");
    assert_eq!(
        take_log(),
        [
            "classic menu",
            "exit answer set: true",
            "enter toplevel_page_acme",
            "snapshot [\"wp_meta_boxes\", \"wp_dashboard_control_callbacks\"]",
            "screen_setup toplevel_page_acme {\"page\": \"acme\"}",
            "capture_action admin_notices",
            "capture_action all_admin_notices",
            "scope restored",
            "globals restored",
            "captured_assets Scripts [\"jquery\", \"hoverIntent\", \"utils\", \"wp-a11y\"]",
            // The guard unsets the exit answer when the route returns.
            "exit answer set: false",
        ]
    );
    // The notice actions are given no argument.
    assert!(
        world
            .classic
            .fired
            .borrow()
            .iter()
            .all(|(_, args)| args.is_empty())
    );
}

#[test]
fn notices_whitespace_dropped() {
    let world = World::new();
    world.register("index.php", "read", None, None);
    world.on(
        "admin_notices",
        vec![
            prints(" \n\t\r"),
            prints(""),
            prints("\u{a0}"),
            prints("  <p>kept</p>\n"),
        ],
    );
    let reply = world.notices(&[]);
    assert_eq!(reply.status, 200, "{}", json(&reply.body));
    // Only PHP's trim() white space counts: a no-break space is printed text.
    assert_eq!(
        get(&reply.body, &["notices"]),
        &Value::List(vec![
            notice("\u{a0}", false),
            notice("  <p>kept</p>\n", false)
        ])
    );
    // The empty path is the dashboard.
    assert_eq!(world.classic.entered.borrow()[0].screen_id, "dashboard");
}

#[test]
fn notices_failed_callback_flagged() {
    let world = World::new();
    world.register("index.php", "read", None, None);
    world.on(
        "admin_notices",
        vec![prints("<p>before</p>"), fails(), prints("<p>after</p>")],
    );
    world.on("all_admin_notices", vec![fails()]);
    let reply = world.notices(&[("path", "index.php")]);
    assert_eq!(
        get(&reply.body, &["notices"]),
        &Value::List(vec![
            notice("<p>before</p>", false),
            notice("", true),
            notice("<p>after</p>", false),
            notice("", true),
        ])
    );
}

#[test]
fn notices_classic_screen_empty() {
    let world = World::new();
    world.classic_admin.legacy.borrow_mut().insert(
        "options-general.php".into(),
        Value::map([("component", Value::from("core/legacy"))]),
    );
    let reply = world.notices(&[("path", "options-general.php")]);
    assert_eq!(reply.status, 200, "{}", json(&reply.body));
    assert_eq!(
        reply.body,
        Value::map([
            ("notices", Value::List(vec![])),
            (
                "assets",
                Value::map([
                    ("scripts", Value::List(vec![])),
                    ("styles", Value::List(vec![])),
                    ("ajaxurl", Value::from("/wp-admin/admin-ajax.php")),
                    ("baseline", Value::List(vec![])),
                ])
            ),
        ])
    );
    assert!(
        world.classic.entered.borrow().is_empty(),
        "no screen entered"
    );
    assert!(world.helpers.captured_calls.borrow().is_empty());
}

#[test]
fn notices_network_hook_in_network_context() {
    let world = World::build(true, true);
    world.register("network/index.php", "read", None, None);
    world.register("user/index.php", "read", None, None);
    world.register("index.php", "read", None, None);
    world.on("network_admin_notices", vec![prints("<p>network</p>")]);
    world.on("user_admin_notices", vec![prints("<p>user</p>")]);
    world.on("admin_notices", vec![prints("<p>site</p>")]);
    world.on("all_admin_notices", vec![prints("<p>all</p>")]);
    for (context, first) in [
        ("network", "network_admin_notices"),
        ("user", "user_admin_notices"),
        ("site", "admin_notices"),
    ] {
        world.classic.fired.borrow_mut().clear();
        let reply = world.notices(&[("path", ""), ("context", context)]);
        assert_eq!(reply.status, 200, "{}", json(&reply.body));
        let fired: Vec<String> = world
            .classic
            .fired
            .borrow()
            .iter()
            .map(|(hook, _)| hook.clone())
            .collect();
        assert_eq!(fired, [first, "all_admin_notices"]);
        let Value::List(notices) = get(&reply.body, &["notices"]) else {
            panic!()
        };
        assert_eq!(notices.len(), 2);
    }
    let entered: Vec<String> = world
        .classic
        .entered
        .borrow()
        .iter()
        .map(|e| e.screen_id.clone())
        .collect();
    assert_eq!(
        entered,
        ["dashboard-network", "dashboard-user", "dashboard"]
    );

    // On a single site the network admin does not exist.
    let single = World::new();
    single.register("network/index.php", "read", None, None);
    let reply = single.notices(&[("context", "network")]);
    assert_eq!(reply.status, 404);
    assert_eq!(
        get(&reply.body, &["code"]),
        &Value::from("rest_admin_page_not_found")
    );
}

#[test]
fn notices_screen_failed_has_baseline_only() {
    let world = World::new();
    world.register("index.php", "read", None, None);
    world.classic.entering.set(Entering::Fails);
    let reply = world.notices(&[]);
    assert_eq!(reply.status, 200, "{}", json(&reply.body));
    assert_eq!(get(&reply.body, &["notices"]), &Value::List(vec![]));
    assert_eq!(
        handles(get(&reply.body, &["assets", "scripts"])),
        baseline()
    );
    assert!(reply.body.get("unavailable").is_none());
}

#[test]
fn notices_excluded_handles() {
    let world = World::new();
    world.register("index.php", "read", None, None);
    world.on(
        "admin_notices",
        vec![queues(&["inline-edit-post", "acme-notice"], &[])],
    );
    let reply = world.notices(&[]);
    let scripts = handles(get(&reply.body, &["assets", "scripts"]));
    assert!(!scripts.contains(&"inline-edit-post".to_owned()));
    assert!(scripts.contains(&"acme-notice".to_owned()));
}

// ---- Screen assets -----------------------------------------------------------------------------------------------

#[test]
fn assets_baseline_first() {
    let world = World::new();
    world.register(
        "admin.php?page=acme",
        "manage_options",
        Some((&["acme-setup"], &[])),
        Some((&["utils", "acme"], &[])),
    );
    world.on(
        "admin_enqueue_scripts",
        vec![queues(&["core-only"], &["acme-style"])],
    );
    let reply = world.assets(&[("path", "admin.php?page=acme")]);
    assert_eq!(reply.status, 200, "{}", json(&reply.body));
    assert_eq!(
        keys(&reply.body),
        [
            "scripts",
            "styles",
            "ajaxurl",
            "globals",
            "baseline",
            "pluginScripts"
        ]
    );
    // The baseline first, with its dependencies; `utils` once; then the screen's scripts in load order. What the
    // setup queued is not listed.
    let mut expected = baseline();
    expected.extend(["acme".to_owned(), "core-only".to_owned()]);
    assert_eq!(handles(get(&reply.body, &["scripts"])), expected);
    assert_eq!(
        get(&reply.body, &["baseline"]),
        &Value::List(baseline().into_iter().map(Value::from).collect())
    );
    // A style as `_wp_admin_captured_assets()` lists it; `common`, a frame stylesheet it depends on, is left out.
    assert_eq!(handles(get(&reply.body, &["styles"])), ["acme-style"]);
    let Value::List(styles) = get(&reply.body, &["styles"]) else {
        panic!()
    };
    assert_eq!(
        keys(&styles[0]),
        ["handle", "src", "sameOrigin", "media", "after"]
    );
    assert_eq!(get(&reply.body, &["pluginScripts"]), &Value::Bool(true));
    assert_eq!(
        get(&reply.body, &["globals"]),
        &Value::map([
            ("pagenow", Value::from("toplevel_page_acme")),
            ("typenow", Value::from("post")),
            ("adminpage", Value::from("toplevel_page_acme")),
            ("thousandsSeparator", Value::from(".")),
            ("decimalPoint", Value::from(",")),
            ("isRtl", Value::Int(1)),
        ])
    );
    // The action is given the screen's hook suffix; the screen hooks run in the classic screen's order.
    assert_eq!(
        world.classic.fired.borrow().clone(),
        [(
            "admin_enqueue_scripts".to_owned(),
            vec![Value::from("toplevel_page_acme")]
        )]
    );
    let log = take_log();
    let at = |what: &str| {
        log.iter()
            .position(|l| l.starts_with(what))
            .unwrap_or_else(|| panic!("{what} not in {log:?}"))
    };
    assert!(at("exit answer set: true") < at("enter "));
    assert!(at("enter ") < at("snapshot"));
    assert!(at("snapshot") < at("screen_setup"));
    assert!(at("screen_setup") < at("screen_scripts"));
    assert!(at("screen_scripts") < at("capture_action admin_enqueue_scripts"));
    assert!(at("capture_action admin_enqueue_scripts") < at("scope restored"));
    assert!(at("scope restored") < at("globals restored"));
    assert!(at("globals restored") < at("exit answer set: false"));
}

#[test]
fn assets_plugin_scripts_from_the_setup_too() {
    let world = World::new();
    // Only the setup queues a plugin file: it is not listed, but the page has plugin scripts.
    world.register("index.php", "read", Some((&["acme-setup"], &[])), None);
    world.on("admin_enqueue_scripts", vec![queues(&["core-only"], &[])]);
    let reply = world.assets(&[]);
    let mut expected = baseline();
    expected.push("core-only".into());
    assert_eq!(handles(get(&reply.body, &["scripts"])), expected);
    assert_eq!(get(&reply.body, &["pluginScripts"]), &Value::Bool(true));

    // WordPress's own files only.
    let world = World::new();
    world.register("index.php", "read", None, None);
    world.on("admin_enqueue_scripts", vec![queues(&["core-only"], &[])]);
    let reply = world.assets(&[]);
    assert_eq!(get(&reply.body, &["pluginScripts"]), &Value::Bool(false));
    assert_eq!(
        get(&reply.body, &["globals", "adminpage"]),
        &Value::from("index-php")
    );
}

#[test]
fn assets_excluded_handles() {
    for (path, kept) in [("plugins.php", false), ("index.php", true)] {
        let world = World::new();
        world.register(path, "read", None, None);
        world.on(
            "admin_enqueue_scripts",
            vec![queues(&["inline-edit-post", "plugin-install", "acme"], &[])],
        );
        let reply = world.assets(&[("path", path)]);
        let scripts = handles(get(&reply.body, &["scripts"]));
        assert!(!scripts.contains(&"inline-edit-post".to_owned()), "{path}");
        assert_eq!(
            scripts.contains(&"plugin-install".to_owned()),
            kept,
            "{path}"
        );
        assert!(scripts.contains(&"acme".to_owned()), "{path}");
    }
}

#[test]
fn assets_frame_stylesheets_left_out_their_inline_css_listed() {
    let world = World::new();
    world
        .styles
        .as_ref()
        .unwrap()
        .add_inline("common", "/* before the screen */");
    world.register("index.php", "read", None, None);
    world.on(
        "admin_enqueue_scripts",
        vec![Callback {
            inline: vec![("common", ".x{}"), ("common", ".y{}"), ("forms", ".f{}")],
            ..queues(&[], &["common", "common-rtl", "acme-style"])
        }],
    );
    let reply = world.assets(&[]);
    assert_eq!(reply.status, 200, "{}", json(&reply.body));
    // The frame's own files (and their right-to-left files) are left out; inline CSS a callback added to them is
    // listed as a style without a file, only what it added.
    assert_eq!(
        handles(get(&reply.body, &["styles"])),
        ["acme-style", "common", "forms"]
    );
    let Value::List(styles) = get(&reply.body, &["styles"]) else {
        panic!()
    };
    assert_eq!(
        styles[1],
        Value::map([
            ("handle", Value::from("common")),
            ("src", Value::from("")),
            ("sameOrigin", Value::Bool(true)),
            ("media", Value::from("all")),
            ("after", Value::from(".x{}\n.y{}")),
        ])
    );
}

#[test]
fn screen_unbound_unavailable() {
    for route in [NOTICES, SCREEN_ASSETS] {
        let world = World::new();
        world.register("index.php", "read", None, None);
        world.classic.entering.set(Entering::Unbound);
        let reply = world.get(route, Some(7), &[]);
        assert_eq!(reply.status, 200, "{}", json(&reply.body));
        assert_eq!(
            get(&reply.body, &["unavailable"]),
            &strings(&["screen"]),
            "{route}"
        );
        // The empty answer: no baseline, nothing captured.
        assert!(world.helpers.captured_calls.borrow().is_empty(), "{route}");
        let scripts = if route == NOTICES {
            get(&reply.body, &["assets", "scripts"])
        } else {
            get(&reply.body, &["scripts"])
        };
        assert_eq!(scripts, &Value::List(vec![]));
    }
}

#[test]
fn scripts_unbound_unavailable() {
    for route in [NOTICES, SCREEN_ASSETS] {
        let world = World::build(false, false);
        world.register("index.php", "read", Some((&["acme-setup"], &[])), None);
        world.on("admin_notices", vec![prints("<p>still here</p>")]);
        world.on(
            "admin_enqueue_scripts",
            vec![queues(&["acme"], &["acme-style"])],
        );
        let reply = world.get(route, Some(7), &[]);
        assert_eq!(reply.status, 200, "{}", json(&reply.body));
        assert_eq!(
            get(&reply.body, &["unavailable"]),
            &strings(&["scripts"]),
            "{route}"
        );
        let assets = if route == NOTICES {
            assert_eq!(
                get(&reply.body, &["notices"]),
                &Value::List(vec![notice("<p>still here</p>", false)])
            );
            get(&reply.body, &["assets"])
        } else {
            assert_eq!(get(&reply.body, &["pluginScripts"]), &Value::Bool(false));
            &reply.body
        };
        assert_eq!(get(assets, &["scripts"]), &Value::List(vec![]), "{route}");
        assert_eq!(get(assets, &["styles"]), &Value::List(vec![]), "{route}");
        assert_eq!(get(assets, &["baseline"]), &Value::List(vec![]), "{route}");
    }
}

#[test]
fn forbidden_403() {
    for route in [NOTICES, SCREEN_ASSETS] {
        let world = World::new();
        world.register("admin.php?page=acme", "manage_network", None, None);
        let reply = world.get(route, Some(7), &[("path", "admin.php?page=acme")]);
        assert_eq!(reply.status, 403, "{route}");
        assert_eq!(get(&reply.body, &["code"]), &Value::from("rest_forbidden"));
        assert_eq!(
            get(&reply.body, &["message"]),
            &Value::from("Sorry, you are not allowed to access this page.")
        );
        assert!(
            world.classic.entered.borrow().is_empty(),
            "no screen entered"
        );
    }
}

#[test]
fn unknown_404() {
    for route in [NOTICES, SCREEN_ASSETS] {
        let world = World::new();
        let reply = world.get(route, Some(7), &[("path", "nowhere.php")]);
        assert_eq!(reply.status, 404, "{route}");
        assert_eq!(
            get(&reply.body, &["code"]),
            &Value::from("rest_admin_page_not_found")
        );
        assert_eq!(
            get(&reply.body, &["message"]),
            &Value::from("The admin page does not exist.")
        );
    }
}

#[test]
fn signed_out_401_and_invalid_context_400() {
    for route in [NOTICES, SCREEN_ASSETS] {
        let world = World::new();
        let reply = world.get(route, None, &[]);
        assert_eq!(reply.status, 401, "{route}");
        assert_eq!(
            get(&reply.body, &["code"]),
            &Value::from("rest_not_logged_in")
        );
        let reply = world.get(route, Some(7), &[("context", "galaxy")]);
        assert_eq!(reply.status, 400, "{route}");
        assert_eq!(
            get(&reply.body, &["code"]),
            &Value::from("rest_invalid_param")
        );
    }
}

#[test]
fn routes_and_their_hooks() {
    let world = World::new();
    let routes = MemoryRouteRegistry::new();
    let w = world.clone();
    shell_registrar(Rc::new(move || w.ports()))(world.pages.as_ref(), &routes);
    let route = |name: &str| {
        routes
            .routes()
            .into_iter()
            .find(|r| r.name.as_str() == name)
            .unwrap()
    };
    assert_eq!(route(NOTICES).route, "/notices");
    assert_eq!(
        route(NOTICES).hooks,
        [
            "admin_notices",
            "network_admin_notices",
            "user_admin_notices",
            "all_admin_notices"
        ]
    );
    assert_eq!(route(SCREEN_ASSETS).route, "/screen-assets");
    assert_eq!(route(SCREEN_ASSETS).hooks, ["admin_enqueue_scripts"]);
}

#[test]
fn exit_answer_is_the_routes_shape() {
    let world = World::new();
    world.register("index.php", "read", None, None);
    world.notices(&[]);
    world.assets(&[]);
    let answers = world.helpers.exit_answers.borrow();
    assert_eq!(answers.len(), 4, "set then unset, per route");
    let (status, body) = answers[0].as_ref().expect("set")(&[]);
    assert_eq!(status, 200);
    assert_eq!(keys(&body), ["notices", "assets"]);
    assert_eq!(handles(get(&body, &["assets", "scripts"])), baseline());
    assert!(answers[1].is_none());
    let (_, body) = answers[2].as_ref().expect("set")(&[]);
    assert_eq!(
        keys(&body),
        [
            "scripts",
            "styles",
            "ajaxurl",
            "globals",
            "baseline",
            "pluginScripts"
        ]
    );
    assert_eq!(get(&body, &["globals"]), &Value::Null);
    assert!(answers[3].is_none());
}

// ---- Fix round 1: screen_render, the skip list, exits ---------------------------------------------------------------

#[test]
fn assets_render_runs_last_and_core_callbacks_skipped() {
    let world = World::new();
    world.register("index.php", "read", None, None);
    world.set_hook("index.php", "screen_render", &["acme"], false);
    world.on("admin_enqueue_scripts", vec![queues(&["core-only"], &[])]);
    let reply = world.assets(&[]);
    assert_eq!(reply.status, 200, "{}", json(&reply.body));
    // What the render queued is listed, after what the action queued.
    let mut expected = baseline();
    expected.extend(["core-only".to_owned(), "acme".to_owned()]);
    assert_eq!(handles(get(&reply.body, &["scripts"])), expected);
    let log = take_log();
    let at = |what: &str| log.iter().position(|l| l.starts_with(what)).unwrap();
    assert!(at("capture_action admin_enqueue_scripts") < at("screen_render"));
    assert!(at("screen_render") < at("scope restored"));
    assert_eq!(
        world.classic.skipped.borrow().clone(),
        [vec![
            "wp_auth_check_load".to_owned(),
            "wp_enqueue_command_palette_assets".to_owned(),
            "wp_enqueue_emoji_styles".to_owned(),
            "WP_Internal_Pointers::enqueue_scripts".to_owned(),
            "WP_Site_Health::enqueue_scripts".to_owned(),
            "wp_color_scheme_menu_icon_styles".to_owned(),
        ]]
    );
    // The notice actions skip nothing.
    world.classic.skipped.borrow_mut().clear();
    world.notices(&[]);
    assert!(world.classic.skipped.borrow().iter().all(Vec::is_empty));
}

/// The exit answer the guard set, built as the shutdown function builds it.
fn exit_body(world: &World) -> (u16, Value) {
    let answer = world
        .helpers
        .exit_answers
        .borrow()
        .iter()
        .flatten()
        .next()
        .cloned()
        .expect("an exit answer was set");
    world.helpers.at_shutdown.set(true);
    answer(&[])
}

#[test]
fn notices_exit_stops_and_keeps_the_notices_captured() {
    let world = World::build(false, false);
    world.register("index.php", "read", None, None);
    world.on(
        "admin_notices",
        vec![
            prints("<p>first</p>"),
            Callback {
                exits: true,
                ..prints("")
            },
            prints("<p>never</p>"),
        ],
    );
    world.on("all_admin_notices", vec![prints("<p>never</p>")]);
    world.notices(&[]);
    let log = take_log();
    // Nothing runs after the exit: no other action, no globals restored, no assets listed.
    assert!(
        !log.iter().any(|l| l == "capture_action all_admin_notices"),
        "{log:?}"
    );
    assert!(!log.iter().any(|l| l == "globals restored"), "{log:?}");
    assert!(
        !log.iter().any(|l| l.starts_with("captured_assets")),
        "{log:?}"
    );
    let (status, body) = exit_body(&world);
    assert_eq!(status, 200);
    assert_eq!(
        get(&body, &["notices"]),
        &Value::List(vec![notice("<p>first</p>", false), notice("", true)])
    );
    // The same shape as the normal path: unbound registries are named.
    assert_eq!(get(&body, &["unavailable"]), &strings(&["scripts"]));
    // Unset once the route returned.
    assert!(
        world
            .helpers
            .exit_answers
            .borrow()
            .last()
            .unwrap()
            .is_none()
    );
}

#[test]
fn assets_exit_in_the_setup_stops() {
    let world = World::new();
    world.register("index.php", "read", None, None);
    world.set_hook("index.php", "screen_setup", &[], true);
    world.on("admin_enqueue_scripts", vec![queues(&["core-only"], &[])]);
    world.assets(&[]);
    let log = take_log();
    assert!(
        !log.iter().any(|l| l.starts_with("capture_action")),
        "{log:?}"
    );
    assert!(
        !log.iter().any(|l| l.starts_with("captured_assets")),
        "{log:?}"
    );
    let (status, body) = exit_body(&world);
    assert_eq!(status, 200);
    assert_eq!(handles(get(&body, &["scripts"])), baseline());
    assert_eq!(get(&body, &["globals"]), &Value::Null);
}

#[test]
fn exit_answer_answers_a_helper_failure() {
    let world = World::new();
    world.register("index.php", "read", None, None);
    world.on(
        "admin_notices",
        vec![Callback {
            exits: true,
            ..prints("")
        }],
    );
    world.notices(&[]);
    *world.helpers.failure.borrow_mut() = Some(ShellFailure::Died {
        message: "no scripts".into(),
        status: 500,
    });
    let (status, body) = exit_body(&world);
    assert_eq!(status, 500);
    assert_eq!(get(&body, &["code"]), &Value::from("wp_die"));
}

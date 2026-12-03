//! The plugin screens route (`GET screens/{page}`) over fakes for every port: `wp-admin/admin.php`'s steps for a
//! classic plugin page in its order, each part kept on its own, the page's lookup and access check, and what a page that
//! redirects, dies or exits answers. The same steps on real PHP are in `speedyspec-admin-php`'s `tests/classic.rs`.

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
    RouteRegistry, ScreenEntry, ScreenScope,
};
use speedyspec_admin_shell::{
    DataExitAnswer, DatabaseHealth, ResponseCookies, RestoreGlobals, SCREENS_RENDER,
    ScreenExitAnswer, ScreenOutcome, ScreenRun, ShellFailure, ShellHelpers, ShellHooks, ShellPorts,
    shell_operations, shell_registrar,
};
use speedyspec_operation_contracts::{Identity, Kind, Value};
use speedyspec_rest_contracts::RestMethod;
use speedyspec_wp_hooks_contracts::HookValue;
use speedyspec_wp_options_contracts::{Options, OptionsError};
use speedyspec_wp_screen_contracts::{ScreenInfo, Screens};
use speedyspec_wp_scripts_contracts::{Dependencies, Dependency, DependencyKind};
use speedyspec_wp_users_contracts::UserId;

thread_local! {
    /// What the route did, in order.
    static LOG: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
}

fn log(what: impl Into<String>) {
    LOG.with(|l| l.borrow_mut().push(what.into()));
}

fn take_log() -> Vec<String> {
    LOG.with(|l| std::mem::take(&mut *l.borrow_mut()))
}

const HOOK: &str = "toplevel_page_acme";

// ---- Fakes -------------------------------------------------------------------------------------------------------

/// What a hook's callback does.
#[derive(Clone)]
enum Callback {
    Prints(&'static str),
    /// Prints nothing but queues these scripts and styles.
    Queues(&'static [&'static str], &'static [&'static str]),
    /// `wp_redirect( $location, $status ); exit;`.
    Redirects(&'static str, u16),
    /// `wp_die( $message, '', [ 'response' => $status ] )`.
    Dies(&'static str, u16),
    /// Prints, then `exit`. `ending`: under a native callback, so the script is ending (the exit cannot come back).
    Exits {
        printed: &'static str,
        ending: bool,
    },
}

/// The classic screen environment: each hook's callbacks, what was entered, and the parts printed so far.
#[derive(Default)]
struct FakeClassic {
    /// `None`: no screen is bound.
    unbound: Cell<bool>,
    /// A `current_screen` callback fails.
    screen_fails: Cell<bool>,
    hooks: RefCell<HashMap<String, Vec<Callback>>>,
    entered: RefCell<Vec<ScreenEntry>>,
    /// `(hook, html)` as the real environment keeps them for its exit answer, the interrupted hook's partial output
    /// last.
    parts: RefCell<Vec<(String, String)>>,
    /// A callback called `exit` and the script is ending.
    ending: Cell<bool>,
    /// Whether a scope is open.
    open: Cell<bool>,
}

struct FakeScope {
    world: Rc<World>,
}

impl FakeScope {
    fn run(&self, hook: &str, args: &[Value]) -> Result<String, Interrupted> {
        let classic = &self.world.classic;
        assert!(!classic.ending.get(), "no PHP after an exit: {hook}");
        log(format!("fire {hook} {args:?}"));
        let callbacks = classic
            .hooks
            .borrow()
            .get(hook)
            .cloned()
            .unwrap_or_default();
        let mut html = String::new();
        for callback in callbacks {
            match callback {
                Callback::Prints(text) => html.push_str(text),
                Callback::Queues(scripts, styles) => self.world.queue(scripts, styles),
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
                Callback::Exits { printed, ending } => {
                    if ending {
                        html.push_str(printed);
                        classic.ending.set(true);
                        classic.parts.borrow_mut().push((hook.to_owned(), html));
                    }
                    return Err(Interrupted::Exited);
                }
            }
        }
        classic
            .parts
            .borrow_mut()
            .push((hook.to_owned(), html.clone()));
        Ok(html)
    }
}

impl ScreenScope for FakeScope {
    fn set_screen(&self) -> Result<(), AdminError> {
        let classic = &self.world.classic;
        assert!(!classic.ending.get(), "no PHP after an exit: set_screen");
        log("fire current_screen");
        if classic.screen_fails.get() {
            return Err(AdminError::Handler {
                code: "ss_admin_screen_failed".into(),
                message: "A current_screen callback failed.".into(),
                status: 500,
            });
        }
        Ok(())
    }
    fn do_action(&self, hook: &str, args: &[Value]) -> Result<String, Interrupted> {
        self.run(hook, args)
    }
    fn capture_action(&self, _: &str, _: &[Value], _: &[&str]) -> Vec<CapturedOutput> {
        unimplemented!("a plugin screen's notices stop at a die, a redirect or an exit")
    }
    fn capture_action_stopping(
        &self,
        hook: &str,
        args: &[Value],
    ) -> (Vec<CapturedOutput>, Option<Interrupted>) {
        let classic = &self.world.classic;
        assert!(!classic.ending.get(), "no PHP after an exit: {hook}");
        log(format!("capture {hook} {args:?}"));
        let callbacks = classic
            .hooks
            .borrow()
            .get(hook)
            .cloned()
            .unwrap_or_default();
        let mut captured: Vec<CapturedOutput> = Vec::new();
        let joined = |captured: &[CapturedOutput]| -> String {
            captured.iter().map(|c| c.html.as_str()).collect()
        };
        for callback in callbacks {
            match callback {
                Callback::Prints(text) => captured.push(CapturedOutput {
                    html: text.into(),
                    error: false,
                }),
                Callback::Queues(scripts, styles) => self.world.queue(scripts, styles),
                Callback::Exits { printed, ending } => {
                    if ending {
                        classic.ending.set(true);
                        classic
                            .parts
                            .borrow_mut()
                            .push((hook.to_owned(), joined(&captured) + printed));
                    }
                    return (captured, Some(Interrupted::Exited));
                }
                Callback::Redirects(location, status) => {
                    return (
                        captured,
                        Some(Interrupted::Redirect {
                            location: location.into(),
                            status,
                        }),
                    );
                }
                Callback::Dies(message, status) => {
                    return (
                        captured,
                        Some(Interrupted::Died {
                            message: message.into(),
                            status,
                        }),
                    );
                }
            }
        }
        classic
            .parts
            .borrow_mut()
            .push((hook.to_owned(), joined(&captured)));
        (captured, None)
    }
    fn capture_assets(&self, run: &mut dyn FnMut()) -> CapturedAssets {
        let world = &self.world;
        let (Some(scripts), Some(styles)) = (&world.scripts, &world.styles) else {
            run();
            return CapturedAssets {
                scripts: Vec::new(),
                styles: Vec::new(),
                ajaxurl: String::new(),
            };
        };
        let (scripts_before, styles_before) = (scripts.queue(), styles.queue());
        run();
        if world.classic.ending.get() {
            return CapturedAssets {
                scripts: Vec::new(),
                styles: Vec::new(),
                ajaxurl: String::new(),
            };
        }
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
        self.world.classic.open.set(false);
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
        if world.classic.unbound.get() {
            return Err(AdminError::Unavailable {
                area: "screen".into(),
            });
        }
        log(format!("enter {}", entry.screen_id));
        world.classic.entered.borrow_mut().push(entry.clone());
        world.classic.open.set(true);
        Ok(Box::new(FakeScope {
            world: world.clone(),
        }))
    }
}

/// The classic plugin pages: `acme` (`toplevel_page_acme`) and `acme/settings.php`
/// (`settings_page_acme/settings`); user 7 may open those in `allowed`.
struct FakeClassicAdmin {
    allowed: RefCell<Vec<String>>,
    /// `get_admin_page_parent()`.
    parent: RefCell<Option<String>>,
    title: RefCell<String>,
}

impl ClassicAdmin for FakeClassicAdmin {
    fn plugin_page_hook(&self, page: &str, typenow: &str) -> Option<String> {
        log(format!("plugin_page_hook {page} typenow={typenow}"));
        match page {
            "acme" => Some(HOOK.into()),
            "acme/settings.php" => Some("settings_page_acme/settings".into()),
            _ => None,
        }
    }
    fn user_can_access(&self, page: &AdminPath, user: Option<u64>) -> bool {
        log(format!("user_can_access {page}"));
        user == Some(7) && self.allowed.borrow().iter().any(|p| p == page.as_str())
    }
    fn page_title(&self) -> String {
        log("page_title");
        self.title.borrow().clone()
    }
    fn page_parent(&self) -> Option<String> {
        log("page_parent");
        self.parent.borrow().clone()
    }
    fn resolve_legacy(&self, _: &str, _: Option<u64>) -> Option<Value> {
        unimplemented!()
    }
    fn importer_screen(&self, _: &str) -> Option<Value> {
        unimplemented!()
    }
}

/// The screen ids: a plugin page's is its hook suffix.
struct FakeScreens;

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

/// A script or style registry: what is registered and what is queued.
struct FakeRegistry {
    kind: DependencyKind,
    registered: Vec<(&'static str, &'static str, &'static [&'static str])>,
    queue: RefCell<Vec<String>>,
}

impl FakeRegistry {
    fn enqueue(&self, handle: &str) {
        let mut queue = self.queue.borrow_mut();
        if !queue.iter().any(|h| h == handle) {
            queue.push(handle.to_owned());
        }
    }

    /// Dependencies first; a handle without a file left out.
    fn captured(&self, handles: &[String]) -> Vec<CapturedAsset> {
        fn visit(registry: &FakeRegistry, handle: &str, ordered: &mut Vec<String>) {
            if ordered.iter().any(|h| h == handle) {
                return;
            }
            let Some((_, _, deps)) = registry.registered.iter().find(|r| r.0 == handle) else {
                return;
            };
            for d in *deps {
                visit(registry, d, ordered);
            }
            ordered.push(handle.to_owned());
        }
        let mut ordered = Vec::new();
        for handle in handles {
            visit(self, handle, &mut ordered);
        }
        ordered
            .into_iter()
            .filter_map(|handle| {
                let (_, src, _) = self.registered.iter().find(|r| r.0 == handle)?;
                (!src.is_empty()).then(|| CapturedAsset {
                    handle: handle.clone(),
                    src: (*src).into(),
                    same_origin: true,
                    data: String::new(),
                    before: String::new(),
                    after: String::new(),
                    translations: String::new(),
                    media: match self.kind {
                        DependencyKind::Scripts => String::new(),
                        DependencyKind::Styles => "all".into(),
                    },
                })
            })
            .collect()
    }
}

impl Dependencies for FakeRegistry {
    fn kind(&self) -> DependencyKind {
        self.kind
    }
    fn queue(&self) -> Vec<String> {
        self.queue.borrow().clone()
    }
    fn registered(&self, _: &str) -> Option<Dependency> {
        unimplemented!()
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

struct FakeHelpers {
    /// What `options-head.php` prints.
    settings: RefCell<String>,
    /// Whether `admin_init` has not fired in the request yet.
    admin_init_owed: Cell<bool>,
    exit_answers: RefCell<Vec<Option<ScreenExitAnswer>>>,
    failure: RefCell<Option<ShellFailure>>,
    world: RefCell<Option<std::rc::Weak<World>>>,
}

impl FakeHelpers {
    fn world(&self) -> Option<Rc<World>> {
        self.world.borrow().as_ref().and_then(|w| w.upgrade())
    }

    /// No helper runs PHP while an exit ends the script.
    fn php(&self, what: &str) {
        if let Some(world) = self.world() {
            assert!(!world.classic.ending.get(), "no PHP after an exit: {what}");
        }
    }
}

impl RedirectHelpers for FakeHelpers {
    fn admin_url(&self) -> String {
        self.php("admin_url");
        "https://site.test/wp-admin/".into()
    }
    fn validate_redirect(&self, url: &str) -> String {
        if url.starts_with("https://site.test/") {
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
    /// Tags dropped, as far as the tests need.
    fn strip_tags(&self, html: &str) -> String {
        self.php("strip_tags");
        let mut out = String::new();
        let mut in_tag = false;
        for c in html.chars() {
            match c {
                '<' => in_tag = true,
                '>' => in_tag = false,
                c if !in_tag => out.push(c),
                _ => {}
            }
        }
        out.trim().to_owned()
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
    fn add_query_arg(&self, _: &str, _: &str, _: &str) -> String {
        unimplemented!()
    }
    fn remove_query_args(&self, _: &[&str], _: &str) -> String {
        unimplemented!()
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
        unimplemented!()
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
    fn captured_assets(&self, kind: DependencyKind, handles: &[String]) -> Vec<CapturedAsset> {
        self.php("captured_assets");
        let Some(world) = self.world() else {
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
        self.php("post_types");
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
        log("defer admin_init");
        self.admin_init_owed.get()
    }
    /// `settings_errors()` printing what `settings` holds.
    fn options_head(&self) -> String {
        self.php("options_head");
        log("options_head");
        self.settings.borrow().clone()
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

impl Identity for Unused {
    fn can(&self, _: Option<u64>, _: &str, _: &[Value]) -> bool {
        unimplemented!("access is the classic menu's")
    }
}

impl MenuSource for Unused {
    fn entries(&self, _: Option<u64>) -> Result<Vec<MenuEntry>, AdminError> {
        unimplemented!()
    }
}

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
        unimplemented!()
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
    pages: Rc<MemoryPageRegistry>,
    classic: FakeClassic,
    classic_admin: Rc<FakeClassicAdmin>,
    helpers: Rc<FakeHelpers>,
    screens_bound: bool,
    scripts: Option<Rc<FakeRegistry>>,
    styles: Option<Rc<FakeRegistry>>,
}

impl World {
    fn new() -> Rc<World> {
        Self::build(true, true)
    }

    fn build(screens_bound: bool, scripts_bound: bool) -> Rc<World> {
        let scripts = Rc::new(FakeRegistry {
            kind: DependencyKind::Scripts,
            registered: vec![
                ("jquery", "/wp-includes/js/jquery.js", &[]),
                ("hoverIntent", "/wp-includes/js/hoverIntent.js", &["jquery"]),
                ("utils", "/wp-includes/js/utils.js", &[]),
                ("wp-a11y", "/wp-includes/js/dist/a11y.js", &[]),
                ("acme-load", "/wp-content/plugins/acme/load.js", &[]),
                ("acme", "/wp-content/plugins/acme/acme.js", &["jquery"]),
                ("acme-body", "/wp-content/plugins/acme/body.js", &[]),
            ],
            queue: RefCell::new(Vec::new()),
        });
        let styles = Rc::new(FakeRegistry {
            kind: DependencyKind::Styles,
            registered: vec![("acme-style", "/wp-content/plugins/acme/acme.css", &[])],
            queue: RefCell::new(Vec::new()),
        });
        let world = Rc::new(World {
            pages: Rc::new(MemoryPageRegistry::new()),
            classic: FakeClassic::default(),
            classic_admin: Rc::new(FakeClassicAdmin {
                allowed: RefCell::new(vec![
                    "admin.php?page=acme".into(),
                    "admin.php?page=acme&post_type=page".into(),
                    "admin.php?page=acme%2Fsettings.php".into(),
                ]),
                parent: RefCell::new(None),
                title: RefCell::new("Acme <span class=\"count\">3</span>".into()),
            }),
            helpers: Rc::new(FakeHelpers {
                settings: RefCell::new(String::new()),
                admin_init_owed: Cell::new(true),
                exit_answers: RefCell::new(Vec::new()),
                failure: RefCell::new(None),
                world: RefCell::new(None),
            }),
            screens_bound,
            scripts: scripts_bound.then_some(scripts),
            styles: scripts_bound.then_some(styles),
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
            identity: Rc::new(Unused),
            pages: self.pages.clone(),
            routes: Rc::new(MemoryRouteRegistry::new()),
            menu: Rc::new(Unused),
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
            screens: self
                .screens_bound
                .then(|| Rc::new(FakeScreens) as Rc<dyn Screens>),
            scripts: self.scripts.clone().map(|r| r as Rc<dyn Dependencies>),
            styles: self.styles.clone().map(|r| r as Rc<dyn Dependencies>),
            modules: None,
            classic: Rc::new(Environment(self.clone())),
            classic_admin: self.classic_admin.clone(),
            cookies: Rc::new(Unused),
            helpers: self.helpers.clone(),
            hooks: Rc::new(Unused),
            multisite: false,
            runtime_version: "0.0.0-test",
            database: Rc::new(Unused),
        }
    }

    /// `GET screens/{segment}` with `query`, as `user`, through the route the registrar registers and its operation's
    /// handler.
    fn get(
        self: &Rc<Self>,
        segment: &str,
        user: Option<u64>,
        query: &[(&str, &str)],
    ) -> AdminReply {
        let routes = MemoryRouteRegistry::new();
        let world = self.clone();
        shell_registrar(Rc::new(move || world.ports()))(self.pages.as_ref(), &routes);
        let route: AdminRoute = routes
            .routes()
            .into_iter()
            .find(|r| r.name.as_str() == SCREENS_RENDER)
            .expect("the route");
        let RouteHandler::Operation(operation_name) = &route.handler else {
            panic!("an operation route");
        };
        let world = self.clone();
        let operation = shell_operations(Rc::new(move || world.ports()))
            .into_iter()
            .find(|o| o.spec.name.as_str() == operation_name)
            .expect("the operation");
        let call = AdminCall {
            route: RouteName::new(SCREENS_RENDER).unwrap(),
            method: RestMethod::Get,
            path_params: BTreeMap::from([("page".to_owned(), Value::from(segment))]),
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

    fn render(self: &Rc<Self>, query: &[(&str, &str)]) -> AdminReply {
        self.get("acme", Some(7), query)
    }

    /// The exit answer the route set, built as the shutdown function builds it, from the parts the environment kept.
    fn exit_body(&self) -> (u16, Value) {
        let answer = self
            .helpers
            .exit_answers
            .borrow()
            .iter()
            .flatten()
            .next()
            .cloned()
            .expect("an exit answer was set");
        // PHP runs again in the shutdown function.
        self.classic.ending.set(false);
        answer(&self.classic.parts.borrow())
    }

    /// Every hook the page's run fired, in order.
    fn fired(log: &[String]) -> Vec<String> {
        log.iter()
            .filter_map(|l| {
                l.strip_prefix("fire ")
                    .or_else(|| l.strip_prefix("capture "))
            })
            .map(|l| l.split(' ').next().unwrap().to_owned())
            .collect()
    }
}

fn text<'a>(value: &'a Value, key: &str) -> &'a str {
    match value.get(key) {
        Some(Value::String(s)) => s,
        other => panic!("{key}: {other:?} in {value:?}"),
    }
}

fn keys(value: &Value) -> Vec<String> {
    let Value::Map(map) = value else {
        panic!("not a map: {value:?}")
    };
    map.keys().cloned().collect()
}

fn handles(value: &Value, key: &str) -> Vec<String> {
    let Some(Value::List(items)) = value.get(key) else {
        panic!("{key} in {value:?}")
    };
    items
        .iter()
        .map(|item| text(item, "handle").to_owned())
        .collect()
}

fn notice(html: &str, error: bool) -> Value {
    Value::map([("html", Value::from(html)), ("error", Value::Bool(error))])
}

/// A logging callback on every hook admin.php fires for the page.
fn every_hook(world: &World) {
    for hook in [
        "admin_init".to_owned(),
        format!("load-{HOOK}"),
        "admin_enqueue_scripts".to_owned(),
        format!("admin_print_styles-{HOOK}"),
        "admin_print_styles".to_owned(),
        format!("admin_print_scripts-{HOOK}"),
        "admin_print_scripts".to_owned(),
        format!("admin_head-{HOOK}"),
        "admin_head".to_owned(),
        "admin_notices".to_owned(),
        "all_admin_notices".to_owned(),
        HOOK.to_owned(),
        "admin_footer".to_owned(),
        format!("admin_print_footer_scripts-{HOOK}"),
        "admin_print_footer_scripts".to_owned(),
        format!("admin_footer-{HOOK}"),
    ] {
        world.on(&hook, vec![Callback::Prints("")]);
    }
}

// ---- Tests -------------------------------------------------------------------------------------------------------

#[test]
fn hook_order_matches_admin_php() {
    let world = World::new();
    every_hook(&world);
    let reply = world.render(&[]);
    assert_eq!(reply.status, 200, "{:?}", reply.body);
    let log = take_log();
    // As wp-admin/admin.php, admin-header.php and admin-footer.php fire them: admin_init before the screen is set.
    assert_eq!(
        World::fired(&log),
        [
            "admin_init",
            "current_screen",
            "load-toplevel_page_acme",
            "admin_enqueue_scripts",
            "admin_print_styles-toplevel_page_acme",
            "admin_print_styles",
            "admin_print_scripts-toplevel_page_acme",
            "admin_print_scripts",
            "admin_head-toplevel_page_acme",
            "admin_head",
            "admin_notices",
            "all_admin_notices",
            "toplevel_page_acme",
            "admin_footer",
            "admin_print_footer_scripts-toplevel_page_acme",
            "admin_print_footer_scripts",
            "admin_footer-toplevel_page_acme",
        ]
    );
    let at = |what: &str| {
        log.iter()
            .position(|l| l.starts_with(what))
            .unwrap_or_else(|| panic!("{what} in {log:?}"))
    };
    // admin_init is left to the page; the page's hook and access come first, the title where admin-header.php reads
    // it, the parent where menu-header.php does.
    assert!(at("defer admin_init") < at("plugin_page_hook acme"));
    assert!(at("plugin_page_hook acme") < at("user_can_access admin.php?page=acme"));
    assert!(at("user_can_access") < at("exit answer set: true"));
    assert!(at("exit answer set: true") < at("enter toplevel_page_acme"));
    assert!(at("fire load-toplevel_page_acme") < at("page_title"));
    assert!(at("page_title") < at("fire admin_enqueue_scripts"));
    let last = |what: &str| log.iter().rposition(|l| l.starts_with(what)).unwrap();
    // menu.php's access check sets `$parent_file` before admin_init; menu-header.php sets it again before the notices.
    assert!(at("enter toplevel_page_acme") < at("page_parent"));
    assert!(at("page_parent") < at("fire admin_init"));
    assert!(at("fire admin_head ") < last("page_parent"));
    assert!(last("page_parent") < at("capture admin_notices"));
    assert!(at("scope restored") < at("globals restored"));
    assert!(at("globals restored") < at("exit answer set: false"));
    // The actions' arguments, as the reference passes them.
    assert!(log.contains(&format!("fire admin_enqueue_scripts [String(\"{HOOK}\")]")));
    assert!(log.contains(&"fire admin_footer [String(\"\")]".to_owned()));
}

#[test]
fn admin_init_fired_once_per_request() {
    let world = World::new();
    every_hook(&world);
    world.helpers.admin_init_owed.set(false);
    world.render(&[]);
    let fired = World::fired(&take_log());
    assert!(!fired.contains(&"admin_init".to_owned()), "{fired:?}");
    assert_eq!(fired[..2], ["current_screen", "load-toplevel_page_acme"]);
}

#[test]
fn parts_split() {
    let world = World::new();
    world.on("admin_init", vec![Callback::Prints("<p>init</p>")]);
    world.on(
        &format!("load-{HOOK}"),
        vec![Callback::Prints("<p>load</p>")],
    );
    world.on(
        "admin_print_styles",
        vec![Callback::Prints("<style>s</style>")],
    );
    world.on(
        &format!("admin_print_scripts-{HOOK}"),
        vec![Callback::Prints("<script>p</script>")],
    );
    world.on("admin_head", vec![Callback::Prints("<meta name=\"acme\">")]);
    world.on("admin_notices", vec![Callback::Prints("<div>notice</div>")]);
    world.on(
        HOOK,
        vec![
            Callback::Prints("<h1>Acme</h1>"),
            Callback::Prints("<form></form>"),
        ],
    );
    world.on("admin_footer", vec![Callback::Prints("<div>foot</div>")]);
    world.on(
        "admin_print_footer_scripts",
        vec![Callback::Prints("<script>f</script>")],
    );
    world.on(
        &format!("admin_footer-{HOOK}"),
        vec![Callback::Prints("<script>page</script>")],
    );
    let reply = world.render(&[]);
    assert_eq!(reply.status, 200, "{:?}", reply.body);
    let body = &reply.body;
    assert_eq!(
        keys(body),
        [
            "title", "body", "head", "footer", "notices", "scripts", "styles", "screen"
        ]
    );
    assert_eq!(text(body, "body"), "<h1>Acme</h1><form></form>");
    assert_eq!(
        text(body, "head"),
        "<style>s</style><script>p</script><meta name=\"acme\">"
    );
    assert_eq!(
        text(body, "footer"),
        "<div>foot</div><script>f</script><script>page</script>"
    );
    assert_eq!(
        body.get("notices"),
        Some(&Value::List(vec![notice("<div>notice</div>", false)]))
    );
    // What admin_init and load-{hook} print goes before the document: in no part.
    for part in ["body", "head", "footer"] {
        assert!(!text(body, part).contains("init") && !text(body, part).contains("load"));
    }
}

#[test]
fn notices_captured() {
    let world = World::new();
    world.on(
        "admin_notices",
        vec![
            Callback::Prints("<div class=\"notice\">one</div>"),
            Callback::Prints(" \n\t"),
        ],
    );
    world.on(
        "all_admin_notices",
        vec![Callback::Prints("<div>all</div>")],
    );
    let reply = world.render(&[]);
    assert_eq!(
        reply.body.get("notices"),
        Some(&Value::List(vec![
            notice("<div class=\"notice\">one</div>", false),
            notice("<div>all</div>", false),
        ]))
    );
    let log = take_log();
    assert!(log.contains(&"capture admin_notices []".to_owned()));
    assert!(log.contains(&"capture all_admin_notices []".to_owned()));
}

#[test]
fn assets_listed() {
    let world = World::new();
    world.on(
        &format!("load-{HOOK}"),
        vec![Callback::Queues(&["acme-load"], &[])],
    );
    world.on(
        "admin_enqueue_scripts",
        vec![Callback::Queues(&["acme"], &["acme-style"])],
    );
    world.on(HOOK, vec![Callback::Queues(&["acme-body"], &[])]);
    let reply = world.render(&[]);
    assert_eq!(reply.status, 200, "{:?}", reply.body);
    // The classic admin's baseline first, then what the page queued while it ran, its dependencies first.
    assert_eq!(
        handles(&reply.body, "scripts"),
        [
            "jquery",
            "hoverIntent",
            "utils",
            "wp-a11y",
            "acme-load",
            "acme",
            "acme-body"
        ]
    );
    assert_eq!(handles(&reply.body, "styles"), ["acme-style"]);
    let Some(Value::List(scripts)) = reply.body.get("scripts") else {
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
    let Some(Value::List(styles)) = reply.body.get("styles") else {
        panic!()
    };
    assert_eq!(
        keys(&styles[0]),
        ["handle", "src", "sameOrigin", "media", "after"]
    );
    assert!(reply.body.get("unavailable").is_none());
}

#[test]
fn title_and_screen_id() {
    let world = World::new();
    let reply = world.render(&[]);
    assert_eq!(text(&reply.body, "title"), "Acme 3");
    assert_eq!(text(&reply.body, "screen"), "toplevel_page_acme");
    let entered = world.classic.entered.borrow();
    let entry = &entered[0];
    assert_eq!(entry.screen_id, "toplevel_page_acme");
    assert_eq!(entry.pagenow.as_deref(), Some("admin.php"));
    // admin.php's `plugin_basename( $_GET['page'] )`, which the environment computes.
    assert_eq!(entry.plugin_page, None);
    assert_eq!(entry.page_hook.as_deref(), Some(HOOK));
    assert_eq!(entry.hook_suffix.as_deref(), Some(HOOK));
    // As a fresh admin.php request has them; get_admin_page_title() and get_admin_page_parent() set them.
    assert_eq!(entry.title.as_deref(), Some(""));
    assert_eq!(entry.parent_file.as_deref(), Some(""));
    assert_eq!(entry.submenu_file.as_deref(), Some(""));
    assert_eq!(entry.typenow.as_deref(), Some(""));
}

#[test]
fn query_passes_as_get() {
    let world = World::new();
    world.render(&[
        ("tab", "2"),
        ("rest_route", "/ss-admin-api/v1/screens/acme"),
        ("page", "other"),
        ("post_type", "page"),
    ]);
    let entered = world.classic.entered.borrow();
    assert_eq!(
        entered[0].query,
        BTreeMap::from([
            ("page".to_owned(), "acme".to_owned()),
            ("post_type".to_owned(), "page".to_owned()),
            ("tab".to_owned(), "2".to_owned()),
        ])
    );
    assert_eq!(entered[0].typenow.as_deref(), Some("page"));
    drop(entered);
    // The page's hook and its access check are found with the request's `$typenow`, as admin.php finds them.
    let log = take_log();
    assert!(
        log.contains(&"plugin_page_hook acme typenow=page".to_owned()),
        "{log:?}"
    );
    assert!(
        log.contains(&"user_can_access admin.php?page=acme&post_type=page".to_owned()),
        "{log:?}"
    );
    // A post_type that is no post type: `$typenow` stays empty.
    let world = World::new();
    world.render(&[("post_type", "nope")]);
    assert_eq!(
        world.classic.entered.borrow()[0].typenow.as_deref(),
        Some("")
    );
}

#[test]
fn page_with_a_slash_is_decoded() {
    let world = World::new();
    let reply = world.get("acme%2Fsettings.php", Some(7), &[]);
    assert_eq!(reply.status, 200, "{:?}", reply.body);
    assert_eq!(text(&reply.body, "screen"), "settings_page_acme/settings");
    let log = take_log();
    assert!(log.contains(&"plugin_page_hook acme/settings.php typenow=".to_owned()));
    assert!(log.contains(&"user_can_access admin.php?page=acme%2Fsettings.php".to_owned()));
    assert_eq!(
        world.classic.entered.borrow()[0]
            .query
            .get("page")
            .map(String::as_str),
        Some("acme/settings.php")
    );
}

#[test]
fn redirect_in_load_hook() {
    let world = World::new();
    every_hook(&world);
    world.on(
        &format!("load-{HOOK}"),
        vec![Callback::Redirects("admin.php?page=acme&updated=1", 302)],
    );
    let reply = world.render(&[]);
    assert_eq!(reply.status, 200);
    assert_eq!(
        reply.body,
        Value::map([
            ("redirect", Value::from("admin.php?page=acme&updated=1")),
            ("location", Value::Null),
        ])
    );
    let log = take_log();
    assert_eq!(
        World::fired(&log).last().unwrap(),
        "load-toplevel_page_acme"
    );
    assert!(log.contains(&"scope restored".to_owned()));
    assert!(log.contains(&"globals restored".to_owned()));

    // A redirect off the site goes to the admin instead.
    let world = World::new();
    world.on(
        "admin_init",
        vec![Callback::Redirects("https://evil.test/", 302)],
    );
    let reply = world.render(&[]);
    assert_eq!(reply.body.get("location"), Some(&Value::Null));
    assert!(matches!(reply.body.get("redirect"), Some(Value::String(_))));
}

#[test]
fn wp_die_in_callback() {
    let world = World::new();
    world.on(
        HOOK,
        vec![
            Callback::Prints("<p>before</p>"),
            Callback::Dies("<p>No.</p><script>steal()</script>", 403),
        ],
    );
    let reply = world.render(&[]);
    assert_eq!(reply.status, 403);
    assert_eq!(text(&reply.body, "code"), "wp_die");
    // The message as wp_kses_post() leaves it.
    assert_eq!(text(&reply.body, "message"), "<p>No.</p>");
    let log = take_log();
    assert!(log.contains(&"scope restored".to_owned()));
    assert!(!World::fired(&log).contains(&"admin_footer".to_owned()));
}

#[test]
fn exit_in_callback_keeps_parts() {
    // An exit that comes back: the parts printed before it.
    let world = World::new();
    world.on("admin_head", vec![Callback::Prints("<style>h</style>")]);
    world.on("admin_notices", vec![Callback::Prints("<div>n</div>")]);
    world.on(
        HOOK,
        vec![Callback::Exits {
            printed: "<p>half",
            ending: false,
        }],
    );
    world.on("admin_footer", vec![Callback::Prints("never")]);
    let reply = world.render(&[]);
    assert_eq!(reply.status, 200);
    assert_eq!(text(&reply.body, "head"), "<style>h</style>");
    assert_eq!(text(&reply.body, "body"), "");
    assert_eq!(text(&reply.body, "footer"), "");
    assert_eq!(text(&reply.body, "title"), "Acme 3");
    assert_eq!(
        reply.body.get("notices"),
        Some(&Value::List(vec![notice("<div>n</div>", false)]))
    );

    // An exit that ends the script (under the REST server's native callback): nothing runs into PHP after it, and the
    // shutdown function answers with the parts printed before it, the page's partial output included.
    let world = World::new();
    world.on(
        "admin_print_styles",
        vec![Callback::Prints("<style>h</style>")],
    );
    world.on("admin_notices", vec![Callback::Prints("<div>n</div>")]);
    world.on(
        HOOK,
        vec![
            Callback::Prints("<h1>Acme</h1>"),
            Callback::Exits {
                printed: "<p>half",
                ending: true,
            },
        ],
    );
    world.on("admin_footer", vec![Callback::Prints("never")]);
    world.render(&[]);
    let log = take_log();
    assert!(!World::fired(&log).contains(&"admin_footer".to_owned()));
    assert!(!log.contains(&"globals restored".to_owned()), "{log:?}");
    let (status, body) = world.exit_body();
    assert_eq!(status, 200);
    assert_eq!(
        keys(&body),
        [
            "title", "body", "head", "footer", "notices", "scripts", "styles", "screen"
        ]
    );
    assert_eq!(text(&body, "title"), "Acme 3");
    assert_eq!(text(&body, "head"), "<style>h</style>");
    assert_eq!(text(&body, "body"), "<h1>Acme</h1><p>half");
    assert_eq!(text(&body, "footer"), "");
    assert_eq!(
        body.get("notices"),
        Some(&Value::List(vec![notice("<div>n</div>", false)]))
    );
    assert_eq!(text(&body, "screen"), "toplevel_page_acme");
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
fn exit_in_a_notice_ends_the_notices() {
    let world = World::new();
    world.on(
        "admin_notices",
        vec![
            Callback::Prints("<div>first</div>"),
            Callback::Exits {
                printed: "<div>half",
                ending: true,
            },
        ],
    );
    world.on("all_admin_notices", vec![Callback::Prints("never")]);
    world.render(&[]);
    assert!(!World::fired(&take_log()).contains(&"all_admin_notices".to_owned()));
    let (_, body) = world.exit_body();
    assert_eq!(
        body.get("notices"),
        Some(&Value::List(vec![notice("<div>first</div>", false)]))
    );
    assert_eq!(text(&body, "body"), "");
}

#[test]
fn forbidden_without_cap() {
    let world = World::new();
    world.classic_admin.allowed.borrow_mut().clear();
    every_hook(&world);
    let reply = world.render(&[]);
    assert_eq!(reply.status, 403);
    assert_eq!(text(&reply.body, "code"), "rest_forbidden");
    assert_eq!(
        text(&reply.body, "message"),
        "Sorry, you are not allowed to access this page."
    );
    let log = take_log();
    assert!(World::fired(&log).is_empty(), "{log:?}");
    assert!(world.classic.entered.borrow().is_empty());

    // Signed out.
    let reply = world.get("acme", None, &[]);
    assert_eq!(reply.status, 401);
    assert_eq!(text(&reply.body, "code"), "rest_not_logged_in");
}

#[test]
fn registered_page_is_not_a_screen() {
    let world = World::new();
    world
        .pages
        .register(AdminPage {
            path: AdminPath::new("admin.php?page=acme").unwrap(),
            title: "Acme".into(),
            capability: "read".into(),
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
            screen_setup: None,
            screen_scripts: None,
            screen_render: None,
        })
        .unwrap();
    let reply = world.render(&[]);
    assert_eq!(reply.status, 404);
    assert_eq!(text(&reply.body, "code"), "rest_admin_page_not_found");
    assert!(world.classic.entered.borrow().is_empty());

    // No classic plugin page by that name.
    let world = World::new();
    let reply = world.get("nope", Some(7), &[]);
    assert_eq!(reply.status, 404);
    assert_eq!(text(&reply.body, "code"), "rest_admin_page_not_found");
}

#[test]
fn globals_clean_after() {
    // Whichever way the page ends, the scope (globals, superglobals, screen, buffers) and the meta box globals are put
    // back, and the exit answer is unset.
    let ends: Vec<(&str, Callback)> = vec![
        ("rendered", Callback::Prints("ok")),
        ("redirect", Callback::Redirects("admin.php?page=acme", 302)),
        ("die", Callback::Dies("no", 500)),
        (
            "exit",
            Callback::Exits {
                printed: "x",
                ending: false,
            },
        ),
    ];
    for (name, end) in ends {
        let world = World::new();
        world.on(HOOK, vec![end]);
        world.render(&[]);
        let log = take_log();
        let at = |what: &str| log.iter().position(|l| l == what);
        assert!(
            at("snapshot [\"wp_meta_boxes\", \"wp_dashboard_control_callbacks\", \"action\", \"wp_settings_errors\"]").is_some(),
            "{name}: {log:?}"
        );
        assert!(
            at("scope restored") < at("globals restored"),
            "{name}: {log:?}"
        );
        assert!(at("globals restored").is_some(), "{name}: {log:?}");
        assert!(!world.classic.open.get(), "{name}");
        assert!(
            world
                .helpers
                .exit_answers
                .borrow()
                .last()
                .unwrap()
                .is_none(),
            "{name}"
        );
    }
}

#[test]
fn current_screen_failure_answers_500() {
    let world = World::new();
    world.classic.screen_fails.set(true);
    let reply = world.render(&[]);
    assert_eq!(reply.status, 500);
    assert_eq!(text(&reply.body, "code"), "ss_admin_screen_failed");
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
fn screen_unbound_unavailable() {
    let world = World::build(false, true);
    every_hook(&world);
    let reply = world.render(&[]);
    assert_eq!(reply.status, 200);
    assert_eq!(
        reply.body.get("unavailable"),
        Some(&Value::List(vec![Value::from("screen")]))
    );
    assert_eq!(text(&reply.body, "body"), "");
    // Nothing of the page ran.
    assert!(World::fired(&take_log()).is_empty());
}

#[test]
fn scripts_unbound_unavailable() {
    let world = World::build(true, false);
    world.on(HOOK, vec![Callback::Prints("<p>page</p>")]);
    let reply = world.render(&[]);
    assert_eq!(reply.status, 200);
    assert_eq!(text(&reply.body, "body"), "<p>page</p>");
    assert_eq!(
        reply.body.get("unavailable"),
        Some(&Value::List(vec![Value::from("scripts")]))
    );
    assert_eq!(reply.body.get("scripts"), Some(&Value::List(vec![])));
}

#[test]
fn route_and_operation() {
    let world = World::new();
    let routes = MemoryRouteRegistry::new();
    let ports = world.clone();
    shell_registrar(Rc::new(move || ports.ports()))(world.pages.as_ref(), &routes);
    let route = routes
        .routes()
        .into_iter()
        .find(|r| r.name.as_str() == SCREENS_RENDER)
        .expect("the route");
    assert_eq!(route.route, "/screens/(?P<page>[^/]+)");
    assert_eq!(route.methods, vec![RestMethod::Get]);
    assert_eq!(
        route.hooks,
        [
            "admin_init",
            "current_screen",
            "load-{hook}",
            "admin_enqueue_scripts",
            "admin_print_styles-{hook}",
            "admin_print_styles",
            "admin_print_scripts-{hook}",
            "admin_print_scripts",
            "admin_head-{hook}",
            "admin_head",
            "admin_notices",
            "all_admin_notices",
            "{hook}",
            "admin_footer",
            "admin_print_footer_scripts-{hook}",
            "admin_print_footer_scripts",
            "admin_footer-{hook}",
        ]
    );
    let ports = world.clone();
    let operation = shell_operations(Rc::new(move || ports.ports()))
        .into_iter()
        .find(|o| o.spec.name.as_str() == SCREENS_RENDER)
        .expect("the operation");
    assert_eq!(operation.spec.kind, Kind::Query);
    assert!(operation.spec.exposed_on("rest"));
    assert!(!operation.spec.exposed_on("abilities"));
    let speedyspec_operation_contracts::SchemaKind::Object { properties, .. } =
        &operation.spec.input.schema.kind
    else {
        panic!("an object input");
    };
    assert!(properties.contains_key("page"));
}

#[test]
fn screen_run_is_the_template() {
    // ScreenRun on its own, as the post route runs it: a redirect is an outcome, not an answer.
    let world = World::new();
    world.on(HOOK, vec![Callback::Redirects("admin.php?page=acme", 303)]);
    let ports = world.ports();
    let outcome = ScreenRun::new(&ports, Some(7))
        .render("acme", BTreeMap::new(), None)
        .unwrap();
    assert_eq!(
        outcome,
        ScreenOutcome::Redirect {
            location: "admin.php?page=acme".into(),
            status: 303
        }
    );
}

#[test]
fn die_in_a_notice_ends_the_run() {
    let world = World::new();
    every_hook(&world);
    world.on(
        "admin_notices",
        vec![
            Callback::Prints("<div>first</div>"),
            Callback::Dies("<p>Stop.</p>", 403),
        ],
    );
    let reply = world.render(&[]);
    assert_eq!(reply.status, 403);
    assert_eq!(text(&reply.body, "code"), "wp_die");
    assert_eq!(text(&reply.body, "message"), "<p>Stop.</p>");
    let fired = World::fired(&take_log());
    assert_eq!(fired.last().unwrap(), "admin_notices", "{fired:?}");
}

#[test]
fn redirect_in_a_notice_ends_the_run() {
    let world = World::new();
    every_hook(&world);
    world.on(
        "all_admin_notices",
        vec![Callback::Redirects("admin.php?page=acme&welcome=1", 302)],
    );
    let reply = world.render(&[]);
    assert_eq!(
        reply.body,
        Value::map([
            ("redirect", Value::from("admin.php?page=acme&welcome=1")),
            ("location", Value::Null),
        ])
    );
    let fired = World::fired(&take_log());
    assert_eq!(fired.last().unwrap(), "all_admin_notices", "{fired:?}");
}

#[test]
fn settings_errors_under_settings() {
    // A page under Settings: options-head.php's settings errors after the notices, as admin-header.php includes it.
    let world = World::new();
    world.on(
        "all_admin_notices",
        vec![Callback::Prints("<div>all</div>")],
    );
    *world.classic_admin.parent.borrow_mut() = Some("options-general.php".into());
    *world.helpers.settings.borrow_mut() =
        "<div class=\"notice\"><p>Settings saved.</p></div>".into();
    let reply = world.render(&[("settings-updated", "true")]);
    assert_eq!(
        reply.body.get("notices"),
        Some(&Value::List(vec![
            notice("<div>all</div>", false),
            notice("<div class=\"notice\"><p>Settings saved.</p></div>", false),
        ]))
    );
    let log = take_log();
    let at = |what: &str| log.iter().position(|l| l.starts_with(what)).unwrap();
    assert!(at("capture all_admin_notices") < at("options_head"));
    assert!(at("options_head") < at(&format!("fire {HOOK}")));
    // The globals it sets are put back.
    assert!(log.contains(
        &"snapshot [\"wp_meta_boxes\", \"wp_dashboard_control_callbacks\", \"action\", \"wp_settings_errors\"]"
            .to_owned()
    ));

    // Elsewhere it is not run.
    let world = World::new();
    *world.helpers.settings.borrow_mut() = "never".into();
    let reply = world.render(&[]);
    assert_eq!(reply.body.get("notices"), Some(&Value::List(vec![])));
    assert!(!take_log().contains(&"options_head".to_owned()));
}

#[test]
fn a_php_error_answers_the_generic_message() {
    let world = World::new();
    world.on(HOOK, vec![Callback::Dies("", 500)]);
    let reply = world.render(&[]);
    assert_eq!(reply.status, 500);
    assert_eq!(text(&reply.body, "code"), "internal_server_error");
    assert_eq!(
        text(&reply.body, "message"),
        "There has been a critical error on this website."
    );
}

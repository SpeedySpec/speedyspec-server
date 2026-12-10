//! The admin shell's PHP edge: [`PhpShellHelpers`] (the WordPress helpers with no Rust port yet), [`PhpShellHooks`]
//! (WordPress's hooks), [`PhpResponseCookies`] (`Set-Cookie` through PHP's `header()`, one line each, never replacing
//! another), [`PhpOptions`] and [`PhpNetworkOptions`] (the options and network options through `get_option()`,
//! `get_network_option()` and friends, for a worker without a database) and the `rest_endpoints` callback that keeps
//! every `ss-admin-api/v1` route out of `/batch/v1`.

use speedyspec_admin::RedirectHelpers;
use speedyspec_admin_contracts::NAMESPACE;
use std::cell::RefCell;
use std::rc::Rc;

use speedyspec_admin_contracts::{AdminContext, CapturedAsset, Interrupted, ScreenEntry};
use speedyspec_admin_shell::{
    MemberNetwork, MemberNetworkRoot, ResponseCookies, RestoreGlobals, ScreenExitAnswer,
    ShellFailure, ShellHelpers, ShellHooks,
};
use speedyspec_hooks::{Key, Value as Php};
use speedyspec_operation_contracts::Value;
use speedyspec_php::native::NativeError;
use speedyspec_wp_options_contracts::{NetworkOptions, Options, OptionsError};
use speedyspec_wp_scripts_contracts::{Dependencies, DependencyKind};
use speedyspec_wp_users_contracts::UserId;

use crate::classic::assets::{Origins, ajax_url, captured};
use crate::classic::die::Interception;
use crate::classic_admin::PhpClassicAdmin;
use crate::convert::{from_php, to_php};
use crate::hosting::{AdminHosting, server_var};
use crate::php_array::{key_of_str, key_text};
use crate::wp::{call, constant, object_vars, prop, text_of, truthy};
use speedyspec_front_wire::{
    HUB_REST_ORIGIN_PARAM, MEMBER_BLOG_PARAM, MEMBER_ROOT_PARAM, rest_origin,
};

/// The `rest_endpoints` callback.
pub(crate) const NO_BATCH_FILTER: &str = "_ss_admin_no_batch";

/// The `pre_determine_locale` callback that answers the locale [`ShellHelpers::script_textdomain`] reads for.
pub(crate) const FORCED_LOCALE_FILTER: &str = "_ss_admin_forced_locale";

thread_local! {
    /// The locale `determine_locale()` answers while a script's translations are read for the translations route.
    static FORCED_LOCALE: RefCell<Option<String>> = const { RefCell::new(None) };
}

/// The request ended: no locale is forced.
pub(crate) fn request_end() {
    FORCED_LOCALE.with(|forced| *forced.borrow_mut() = None);
}

/// `_ss_admin_forced_locale( $locale )`: the locale being read for, else the value passed on.
pub(crate) fn forced_locale(args: &[Php]) -> Result<Php, NativeError> {
    Ok(FORCED_LOCALE.with(|forced| match &*forced.borrow() {
        Some(locale) => s(locale),
        None => args.first().cloned().unwrap_or(Php::Null),
    }))
}

/// `name( args… )` with `wp_die()` intercepted: a die is [`ShellFailure::Died`] (its message and status, as the
/// route answers it), any other exception [`ShellFailure::Thrown`] (logged; the route answers WordPress's fatal error).
/// Either is also reported to the write, die capture or privacy step running it ([`crate::write_scope::report`]),
/// a die with the response it gave as the reference reads it, for `_wp_admin_die_as_error()`'s status.
pub(crate) fn guarded(name: &str, args: &[Php]) -> Result<Php, ShellFailure> {
    match intercepted_with_response(&format!("{name}()"), || call(name, args)) {
        (Ok(value), None) => Ok(value),
        (_, failure) => {
            let (failure, response) =
                failure.unwrap_or_else(|| (thrown(format!("{name}() failed")), 0));
            crate::write_scope::report(&failure, response);
            Err(failure)
        }
    }
}

/// `run` with `wp_die()` intercepted: its answer, and the failure it met (a die as [`ShellFailure::Died`], an
/// interruption or an error as [`ShellFailure::Thrown`], logged). `what` names `run` for the log.
pub(crate) fn intercepted<T, E: std::fmt::Debug>(
    what: &str,
    run: impl FnOnce() -> Result<T, E>,
) -> (Result<T, E>, Option<ShellFailure>) {
    let (result, failure) = intercepted_with_response(what, run);
    (result, failure.map(|(failure, _)| failure))
}

/// [`intercepted`], with the response a die gave as `_wp_admin_die_as_error()` reads it (0 for none, and for
/// anything that is not a die).
pub(crate) fn intercepted_with_response<T, E: std::fmt::Debug>(
    what: &str,
    run: impl FnOnce() -> Result<T, E>,
) -> (Result<T, E>, Option<(ShellFailure, i64)>) {
    let die = Interception::begin(false).ok();
    let result = run();
    let died = die.as_ref().and_then(Interception::take_with_response);
    drop(die);
    let failure = match (&result, died) {
        (Ok(_), None) => None,
        (_, Some((Interrupted::Died { message, status }, response))) => {
            Some((ShellFailure::Died { message, status }, response))
        }
        (_, Some((other, _))) => Some((thrown(format!("{what} was interrupted: {other:?}")), 0)),
        (Err(err), None) => Some((thrown(format!("{what} failed: {err:?}")), 0)),
    };
    (result, failure)
}

/// A failure that was not a die, logged: the route answers WordPress's fatal error.
pub(crate) fn thrown(detail: String) -> ShellFailure {
    crate::wp::error_log(&format!("speedyspec admin shell: {detail}"));
    ShellFailure::Thrown { detail }
}

/// `name( args… )` with no plugin code in it (PHP built-ins and existence checks): truthy, false when it fails.
fn yes(name: &str, args: &[Php]) -> bool {
    call(name, args).is_ok_and(|v| truthy(&v))
}

fn s(text: &str) -> Php {
    Php::Str(text.to_owned())
}

/// The WordPress helpers the shell calls, in PHP. A helper whose filters throw or die answers empty (or false) and
/// keeps the first failure for [`ShellHelpers::take_failure`].
pub struct PhpShellHelpers {
    hosting: AdminHosting,
    classic: Option<PhpClassicAdmin>,
    scripts: Option<Rc<dyn Dependencies>>,
    styles: Option<Rc<dyn Dependencies>>,
    failure: RefCell<Option<ShellFailure>>,
    clock: Option<Rc<dyn speedyspec_admin_journal_contracts::AdminClock>>,
}

impl PhpShellHelpers {
    /// Helpers telling the admin's origins apart by `hosting`'s allow list.
    pub fn new(hosting: AdminHosting) -> Self {
        PhpShellHelpers {
            hosting,
            classic: None,
            scripts: None,
            styles: None,
            failure: RefCell::new(None),
            clock: None,
        }
    }

    /// The same, telling the time by `clock` (the admin clock: inside a journal replay, the entry's as-of time);
    /// without one, PHP's `time()`.
    pub fn with_clock(
        mut self,
        clock: Rc<dyn speedyspec_admin_journal_contracts::AdminClock>,
    ) -> Self {
        self.clock = Some(clock);
        self
    }

    /// The same, listing scripts and styles from these registries (`None`: not bound, nothing listed).
    pub fn with_dependencies(
        mut self,
        scripts: Option<Rc<dyn Dependencies>>,
        styles: Option<Rc<dyn Dependencies>>,
    ) -> Self {
        self.scripts = scripts;
        self.styles = styles;
        self
    }

    /// `run` with `wp_die()` intercepted (the loader filters and URL helpers it calls are plugin code): a die is kept
    /// for [`ShellHelpers::take_failure`], and `run`'s answer is still given.
    fn die_guarded<T>(&self, run: impl FnOnce() -> T) -> T {
        let die = Interception::begin(false).ok();
        let answer = run();
        if let Some(Interrupted::Died { message, status }) =
            die.as_ref().and_then(Interception::take)
        {
            self.failure
                .borrow_mut()
                .get_or_insert(ShellFailure::Died { message, status });
        }
        answer
    }

    /// The same, reading the classic admin's menu globals through `classic` (a page's classic screen, the menu's
    /// refusal); without it, the menu refuses nothing.
    pub fn with_classic_admin(mut self, classic: PhpClassicAdmin) -> Self {
        self.classic = Some(classic);
        self
    }

    /// A port call whose plugin code (filters run through the Hook API) may die or throw, guarded as the helpers'
    /// own calls are (Decorator support): a die or a failure is kept for [`ShellHelpers::take_failure`], and `run`'s
    /// answer is still given. While the script is ending (an `exit` answered), nothing runs: `ending()` is the answer.
    pub(crate) fn guard_port<T, E: std::fmt::Debug>(
        &self,
        what: &str,
        ending: impl FnOnce() -> E,
        run: impl FnOnce() -> Result<T, E>,
    ) -> Result<T, E> {
        if crate::exit_answer::exiting() {
            return Err(ending());
        }
        let (result, failure) = intercepted(what, run);
        if let Some(failure) = failure {
            self.failure.borrow_mut().get_or_insert(failure);
        }
        result
    }

    /// Keeps `failure` for [`ShellHelpers::take_failure`], unless one is kept already (the first wins).
    pub(crate) fn keep_failure(&self, failure: ShellFailure) {
        self.failure.borrow_mut().get_or_insert(failure);
    }

    /// `name( args… )` with `wp_die()` intercepted: its answer, or `None` with the failure kept.
    pub(crate) fn run(&self, name: &str, args: &[Php]) -> Option<Php> {
        match guarded(name, args) {
            Ok(value) => Some(value),
            Err(failure) => {
                self.failure.borrow_mut().get_or_insert(failure);
                None
            }
        }
    }

    pub(crate) fn text(&self, name: &str, args: &[Php]) -> String {
        self.run(name, args)
            .map(|v| text_of(&v))
            .unwrap_or_default()
    }

    pub(crate) fn yes(&self, name: &str, args: &[Php]) -> bool {
        self.run(name, args).is_some_and(|v| truthy(&v))
    }

    /// The keys of the array `name()` answers (`get_post_types()`, `get_taxonomies()`: names keyed by name).
    fn names(&self, name: &str) -> Vec<String> {
        match self.run(name, &[]).map(|v| v.read().into_owned()) {
            Some(Php::Array(items)) => items.iter().map(|(k, _)| key_text(k)).collect(),
            _ => Vec::new(),
        }
    }
}

/// The text helpers' WordPress functions, failing as the other helpers do (empty, the first failure kept).
impl speedyspec_admin::text::TextHelpers for PhpShellHelpers {
    fn kses_inline(&self, html: &str) -> String {
        ShellHelpers::kses(
            self,
            html,
            &[
                ("a", &["href"]),
                ("code", &[]),
                ("strong", &[]),
                ("em", &[]),
            ],
        )
    }

    fn strip_all_tags(&self, s: &str) -> String {
        ShellHelpers::strip_tags(self, s)
    }

    fn entity_decode(&self, s: &str) -> String {
        // ENT_QUOTES | ENT_HTML5, as `_wp_admin_list_table_text()`.
        self.text(
            "html_entity_decode",
            &[self::s(s), Php::Int(3 | 48), self::s("UTF-8")],
        )
    }

    fn admin_url(&self, path: &str) -> String {
        self.text("admin_url", &[self::s(path)])
    }

    fn validate_redirect(&self, url: &str, fallback: &str) -> String {
        self.text("wp_validate_redirect", &[self::s(url), self::s(fallback)])
    }
}

impl RedirectHelpers for PhpShellHelpers {
    fn admin_url(&self) -> String {
        self.text("admin_url", &[])
    }

    fn validate_redirect(&self, url: &str) -> String {
        self.text("wp_validate_redirect", &[s(url), s("")])
    }
}

impl ShellHelpers for PhpShellHelpers {
    fn translate(&self, text: &str) -> String {
        crate::wp::translate(text).unwrap_or_else(|_| text.to_owned())
    }

    fn strip_tags(&self, html: &str) -> String {
        self.text("wp_strip_all_tags", &[s(html)])
    }

    fn home_url(&self, path: &str) -> String {
        self.text("home_url", &[s(path)])
    }

    fn is_rtl(&self) -> bool {
        self.yes("is_rtl", &[])
    }

    fn timezone_string(&self) -> String {
        self.text("wp_timezone_string", &[])
    }

    fn add_query_arg(&self, key: &str, value: &str, url: &str) -> String {
        self.text("add_query_arg", &[s(key), s(value), s(url)])
    }

    fn remove_query_args(&self, keys: &[&str], url: &str) -> String {
        let keys = crate::php_array::list(keys.iter().map(|k| s(k)).collect());
        self.text("remove_query_arg", &[keys, s(url)])
    }

    fn kses_post(&self, html: &str) -> String {
        self.text("wp_kses_post", &[s(html)])
    }

    fn kses(&self, html: &str, allowed: &[(&str, &[&str])]) -> String {
        let allowed = Php::Array(
            allowed
                .iter()
                .map(|(element, attributes)| {
                    let attributes = attributes
                        .iter()
                        .map(|a| (key_of_str(a), Php::Bool(true)))
                        .collect();
                    (key_of_str(element), Php::Array(attributes))
                })
                .collect(),
        );
        self.text("wp_kses", &[s(html), allowed])
    }

    fn cookie_hash(&self) -> String {
        constant("COOKIEHASH").unwrap_or_default()
    }

    fn cookie_path(&self) -> String {
        constant("COOKIEPATH").unwrap_or_else(|| "/".to_owned())
    }

    fn is_ssl(&self) -> bool {
        self.yes("is_ssl", &[])
    }

    fn post_type_meta_caps(&self) -> Vec<String> {
        match speedyspec_php::eval(
            "speedyspec://admin/shell",
            "return array_map( 'strval', array_keys( (array) ( $GLOBALS['post_type_meta_caps'] ?? array() ) ) );",
        ) {
            Ok(Php::Array(items)) => items.iter().map(|(_, v)| text_of(v)).collect(),
            _ => Vec::new(),
        }
    }

    fn html_entity_decode(&self, html: &str) -> String {
        // ENT_QUOTES, as the reference decodes a failure's message.
        self.text("html_entity_decode", &[s(html), Php::Int(3), s("UTF-8")])
    }

    fn admin_url_to(&self, path: &str) -> String {
        self.text("admin_url", &[s(path)])
    }

    fn user_admin_url(&self) -> String {
        self.text("user_admin_url", &[])
    }

    fn dashboard_url(&self, user: UserId) -> String {
        self.text("get_dashboard_url", &[Php::Int(user.0)])
    }

    fn has_active_blog(&self, user: UserId) -> bool {
        self.yes("get_active_blog_for_user", &[Php::Int(user.0)])
    }

    fn is_allowed_http_origin(&self, origin: &str) -> bool {
        self.yes("is_allowed_http_origin", &[s(origin)])
    }

    fn is_admin_origin(&self, origin: &str) -> bool {
        self.hosting.allows(origin)
    }

    fn request_cookie(&self, name: &str) -> Option<String> {
        let Ok(Php::Array(cookies)) =
            speedyspec_php::eval("speedyspec://admin/shell", "return $_COOKIE;")
        else {
            return None;
        };
        cookies
            .iter()
            .find(|(k, _)| key_text(k) == name)
            .and_then(|(_, v)| match &*v.read() {
                Php::Str(value) => Some(value.clone()),
                _ => None,
            })
    }

    fn set_current_user(&self, user: UserId) {
        self.run("wp_set_current_user", &[Php::Int(user.0)]);
    }

    fn authenticated_app_password(&self) -> Option<String> {
        if !yes(
            "function_exists",
            &[s("rest_get_authenticated_app_password")],
        ) {
            return None;
        }
        match self
            .run("rest_get_authenticated_app_password", &[])?
            .read()
            .into_owned()
        {
            Php::Str(uuid) if !uuid.is_empty() => Some(uuid),
            _ => None,
        }
    }

    fn admin_email_verification(&self, redirect_to: &str) -> Value {
        if !yes("function_exists", &[s("wp_admin_admin_email_verification")]) {
            return Value::Null;
        }
        self.run("wp_admin_admin_email_verification", &[s(redirect_to)])
            .map_or(Value::Null, |v| from_php(&v))
    }

    fn now(&self) -> i64 {
        match &self.clock {
            Some(clock) => clock.now(),
            None => crate::wp::php_int(&call("time", &[]).unwrap_or(Php::Int(0))),
        }
    }

    fn maintenance_started(&self) -> Option<i64> {
        // As `wp_is_maintenance_mode()` reads it: the file sets the `$upgrading` global.
        const UPGRADING: &str = "if ( ! defined( 'ABSPATH' ) || ! file_exists( ABSPATH . '.maintenance' ) || ( function_exists( 'wp_installing' ) && wp_installing() ) ) { return null; } global $upgrading; require ABSPATH . '.maintenance'; return (int) $upgrading;";
        match speedyspec_php::eval("speedyspec://admin/maintenance", UPGRADING) {
            Ok(Php::Int(upgrading)) => Some(upgrading),
            Ok(_) => None,
            Err(err) => {
                let detail = format!("reading .maintenance failed: {err}");
                crate::wp::error_log(&format!("speedyspec admin shell: {detail}"));
                self.failure
                    .borrow_mut()
                    .get_or_insert(ShellFailure::Thrown { detail });
                None
            }
        }
    }

    fn site_url(&self) -> String {
        self.text("site_url", &[])
    }

    fn admin_origin(&self) -> Option<String> {
        crate::hosting::request_admin_origin()
    }

    fn uuid4(&self) -> String {
        self.text("wp_generate_uuid4", &[])
    }

    fn page_screen(&self, lookup: &str, context: AdminContext) -> ScreenEntry {
        match &self.classic {
            Some(classic) => classic.page_screen(lookup, context),
            None => PhpClassicAdmin::bare_screen(lookup),
        }
    }

    fn menu_refuses_screen(&self, lookup: &str, context: AdminContext) -> bool {
        self.classic
            .as_ref()
            .is_some_and(|classic| classic.menu_refuses_screen(lookup, context))
    }

    fn set_data_exit_answer(&self, answer: Option<speedyspec_admin_shell::DataExitAnswer>) {
        crate::exit_answer::set_data_answer(answer);
    }

    fn captured_assets(&self, kind: DependencyKind, handles: &[String]) -> Vec<CapturedAsset> {
        let registry = match kind {
            DependencyKind::Scripts => &self.scripts,
            DependencyKind::Styles => &self.styles,
        };
        // The script is ending (plugin code exited): PHP is not called into until the shutdown function runs.
        let Some(registry) = registry.as_ref().filter(|_| !crate::exit_answer::exiting()) else {
            return Vec::new();
        };
        self.die_guarded(|| {
            let origins = Origins::new(self.admin_origin().as_deref());
            captured(registry.as_ref(), &origins, handles)
        })
    }

    fn ajax_url(&self) -> String {
        if crate::exit_answer::exiting() {
            return String::new();
        }
        self.die_guarded(|| ajax_url(&Origins::new(self.admin_origin().as_deref())))
    }

    fn number_format(&self) -> (String, String) {
        if crate::exit_answer::exiting() {
            return Default::default();
        }
        let format = speedyspec_php::global("wp_locale")
            .and_then(|locale| object_vars(&locale).ok())
            .map(|vars| prop(&vars, "number_format"))
            .and_then(|format| match format.read().into_owned() {
                Php::Array(items) => Some(items),
                _ => None,
            })
            .unwrap_or_default();
        let entry = |name: &str| {
            crate::php_array::get(&format, &Key::Str(name.to_owned()))
                .map(text_of)
                .unwrap_or_default()
        };
        (entry("thousands_sep"), entry("decimal_point"))
    }

    fn snapshot_globals(&self, names: &[&str]) -> RestoreGlobals {
        let kept: Vec<(String, Option<Php>)> = names
            .iter()
            .map(|name| ((*name).to_owned(), speedyspec_php::global(name)))
            .collect();
        Box::new(move || {
            if crate::exit_answer::exiting() {
                return;
            }
            // A global that was not set comes back as `null` (`isset()` false), as the screen snapshot does.
            for (name, value) in kept {
                let _ = speedyspec_php::set_global(&name, &value.unwrap_or(Php::Null));
            }
        })
    }

    fn set_screen_exit_answer(&self, answer: Option<ScreenExitAnswer>) {
        crate::exit_answer::set_screen_answer(answer);
    }

    fn sanitize_key(&self, key: &str) -> String {
        self.text("sanitize_key", &[s(key)])
    }

    fn user_option_name(&self, option: &str) -> String {
        const PREFIX: &str = "global $wpdb; return $wpdb->get_blog_prefix();";
        match speedyspec_php::eval("speedyspec://admin/blog-prefix", PREFIX) {
            Ok(prefix) => format!("{}{option}", text_of(&prefix)),
            Err(err) => {
                let detail = format!("reading the blog prefix failed: {err}");
                crate::wp::error_log(&format!("speedyspec admin shell: {detail}"));
                self.failure
                    .borrow_mut()
                    .get_or_insert(ShellFailure::Thrown { detail });
                String::new()
            }
        }
    }

    fn post_types(&self) -> Vec<String> {
        self.names("get_post_types")
    }

    fn taxonomies(&self) -> Vec<String> {
        self.names("get_taxonomies")
    }

    fn lang_dir(&self) -> String {
        constant("WP_LANG_DIR").unwrap_or_default()
    }

    fn template_directory(&self) -> String {
        if crate::exit_answer::exiting() {
            return String::new();
        }
        self.text("get_template_directory", &[])
    }

    fn stylesheet_directory(&self) -> String {
        if crate::exit_answer::exiting() {
            return String::new();
        }
        self.text("get_stylesheet_directory", &[])
    }

    fn script_textdomain(
        &self,
        handle: &str,
        src: &str,
        domain: &str,
        path: &str,
        locale: &str,
    ) -> Option<String> {
        if crate::exit_answer::exiting() {
            return None;
        }
        // As the reference: `determine_locale()` answers the requested locale (its `pre_determine_locale` filter,
        // last) while `_load_script_textdomain_from_src()` and its filters run.
        let filter = [
            s("pre_determine_locale"),
            s(FORCED_LOCALE_FILTER),
            Php::Int(i64::MAX),
        ];
        FORCED_LOCALE.with(|forced| *forced.borrow_mut() = Some(locale.to_owned()));
        let added = yes("add_filter", &filter);
        let json = self.run(
            "_load_script_textdomain_from_src",
            &[s(handle), s(src), s(domain), s(path), Php::Bool(false)],
        );
        if added && !crate::exit_answer::exiting() {
            let _ = call("remove_filter", &filter);
        }
        FORCED_LOCALE.with(|forced| *forced.borrow_mut() = None);
        match json?.read().into_owned() {
            Php::Str(json) => Some(json),
            Php::Bytes(bytes) => String::from_utf8(bytes).ok(),
            _ => None,
        }
    }

    fn rest_url(&self) -> String {
        if crate::exit_answer::exiting() {
            return String::new();
        }
        self.text("rest_url", &[])
    }

    fn defer_admin_init(&self) -> bool {
        if crate::exit_answer::exiting() {
            return false;
        }
        match crate::classic_menu::defer_admin_init() {
            Ok(owed) => owed,
            Err(err) => {
                let detail = format!("did_action( 'admin_init' ) failed: {err:?}");
                crate::wp::error_log(&format!("speedyspec admin shell: {detail}"));
                self.failure
                    .borrow_mut()
                    .get_or_insert(ShellFailure::Thrown { detail });
                false
            }
        }
    }

    fn options_head(&self) -> String {
        if crate::exit_answer::exiting() {
            return String::new();
        }
        let exists = |name: &str| yes("function_exists", &[s(name)]);
        let request_text = |global: &str, key: &str| -> Option<Php> {
            match speedyspec_php::global(global) {
                Some(Php::Array(items)) => crate::php_array::get(&items, &key_of_str(key)).cloned(),
                _ => None,
            }
        };
        // $action = ! empty( $_REQUEST['action'] ) ? sanitize_text_field( $_REQUEST['action'] ) : '';
        let action = match request_text("_REQUEST", "action").filter(truthy) {
            Some(action) => self.run("sanitize_text_field", &[action]).unwrap_or(s("")),
            None => s(""),
        };
        let _ = speedyspec_php::set_global("action", &action);
        if request_text("_GET", "updated").is_some()
            && request_text("_GET", "page").is_some()
            && exists("add_settings_error")
        {
            // For back-compat with plugins that don't use the Settings API and just set updated=1 in the redirect.
            let saved = self.translate("Settings saved.");
            self.run(
                "add_settings_error",
                &[s("general"), s("settings_updated"), s(&saved), s("success")],
            );
        }
        if !exists("settings_errors") {
            return String::new();
        }
        let Some(level) = crate::classic::capture::ob_level() else {
            return String::new();
        };
        if call("ob_start", &[]).is_err() {
            return String::new();
        }
        let printed = self.run("settings_errors", &[]).is_some();
        let html = call("ob_get_clean", &[])
            .map(|v| crate::wp::php_bytes(&v))
            .unwrap_or_default();
        crate::classic::capture::unwind_to(level);
        if printed {
            String::from_utf8_lossy(&html).into_owned()
        } else {
            String::new()
        }
    }

    fn sanitize_text_field(&self, text: &str) -> String {
        if crate::exit_answer::exiting() {
            return String::new();
        }
        self.text("sanitize_text_field", &[s(text)])
    }

    fn set_transient(&self, name: &str, value: Php, expiration: i64) -> bool {
        if crate::exit_answer::exiting() {
            return false;
        }
        self.yes("set_transient", &[s(name), value, Php::Int(expiration)])
    }

    fn load_default_textdomain(&self, locale: &str) -> bool {
        if crate::exit_answer::exiting() {
            return false;
        }
        self.yes("load_default_textdomain", &[s(locale)])
    }

    fn wp_get_referer(&self) -> Option<String> {
        if crate::exit_answer::exiting() {
            return None;
        }
        match self.run("wp_get_referer", &[]) {
            Some(referer) if truthy(&referer) => Some(text_of(&referer)),
            _ => None,
        }
    }

    fn deprecated_argument(&self, function: &str, version: &str, message: &str) {
        if crate::exit_answer::exiting() {
            return;
        }
        self.run(
            "_deprecated_argument",
            &[s(function), s(version), s(message)],
        );
    }

    fn has_action(&self, hook: &str) -> bool {
        if crate::exit_answer::exiting() {
            return false;
        }
        self.yes("has_action", &[s(hook)])
    }

    fn sanitize_url(&self, url: &str) -> String {
        if crate::exit_answer::exiting() {
            return String::new();
        }
        self.text("sanitize_url", &[s(url)])
    }

    fn esc_url(&self, url: &str) -> String {
        if crate::exit_answer::exiting() {
            return String::new();
        }
        self.text("esc_url", &[s(url)])
    }

    fn take_failure(&self) -> Option<ShellFailure> {
        self.failure.borrow_mut().take()
    }

    fn member_network(&self) -> MemberNetwork {
        if !self.hosting.is_member() || !self.yes("is_multisite", &[]) {
            return MemberNetwork::NotNetwork;
        }
        let root = server_var(MEMBER_ROOT_PARAM)
            .and_then(|root| network_root(&root, server_var(MEMBER_BLOG_PARAM).as_deref()));
        // The origin is the hub's own REST origin, stamped on its admit decision and passed by the front: never the
        // client's Host, nor the static admin's base, which may be another host.
        let origin = server_var(HUB_REST_ORIGIN_PARAM)
            .filter(|origin| rest_origin(origin).as_deref() == Some(origin.as_str()));
        let (Some(root), Some(origin)) = (root, origin) else {
            crate::wp::error_log(UNROOTED_LOG);
            return MemberNetwork::Unrooted;
        };
        let main_blog = constant("BLOG_ID_CURRENT_SITE")
            .and_then(|id| id.parse::<u64>().ok())
            .filter(|id| *id > 0)
            .unwrap_or(1);
        MemberNetwork::Rooted(MemberNetworkRoot {
            root: format!("{origin}{root}"),
            main_blog,
        })
    }
}

/// The one line a network member's worker logs when it cannot say where the hub serves its blogs.
const UNROOTED_LOG: &str = "ss-admin-api: the hub's REST origin is missing; the network's blogs are listed without adminRoot";

/// The member root of the network's main blog: the front's `root` without the `sites/{blog}/` it ends with when the
/// request addressed `blog`. `None` when `root` is not a path from `/` ending in `/` (a path route) or in a
/// `rest_route` ending in `/` (a query route), or does not end with the addressed blog.
fn network_root(root: &str, blog: Option<&str>) -> Option<String> {
    if !root.starts_with('/') || !root.ends_with('/') {
        return None;
    }
    match blog {
        None => Some(root.to_owned()),
        Some(blog) => root
            .strip_suffix(&format!("sites/{blog}/"))
            .map(str::to_owned),
    }
}

/// WordPress's hooks, in PHP.
pub struct PhpShellHooks;

impl PhpShellHooks {
    fn fire(
        function: &str,
        hook: &str,
        args: &[Value],
        extra: Option<Php>,
    ) -> Result<Value, ShellFailure> {
        let mut all = vec![s(hook)];
        all.extend(args.iter().map(to_php));
        all.extend(extra);
        guarded(function, &all).map(|value| from_php(&value))
    }
}

impl ShellHooks for PhpShellHooks {
    fn apply_filters(&self, hook: &str, args: &[Value]) -> Result<Value, ShellFailure> {
        Self::fire("apply_filters", hook, args, None)
    }

    fn do_action(&self, hook: &str, args: &[Value]) -> Result<(), ShellFailure> {
        Self::fire("do_action", hook, args, None).map(drop)
    }

    fn apply_filters_with_user(
        &self,
        hook: &str,
        args: &[Value],
        user: UserId,
    ) -> Result<Value, ShellFailure> {
        let user = call("get_userdata", &[Php::Int(user.0)]).unwrap_or(Php::Bool(false));
        Self::fire("apply_filters", hook, args, Some(user))
    }
}

/// `Set-Cookie` through PHP: `header( 'Set-Cookie: …', false )`, so several cookies are all sent.
pub struct PhpResponseCookies;

impl ResponseCookies for PhpResponseCookies {
    fn set_cookie(&self, set_cookie_line: &str) {
        // A line with a CR or LF would be another header: never sent.
        if set_cookie_line.contains(['\r', '\n']) {
            return;
        }
        let _ = call(
            "header",
            &[
                s(&format!("Set-Cookie: {set_cookie_line}")),
                Php::Bool(false),
            ],
        );
    }
}

/// Whether WordPress's own `$wpdb` reaches the database (`$wpdb->check_connection( false )`), for a worker without a
/// native database: WordPress's `get_option()` swallows database errors, so it can't tell. No `$wpdb`, or a check
/// that throws, does not answer.
pub struct PhpDatabaseHealth;

impl speedyspec_admin_shell::DatabaseHealth for PhpDatabaseHealth {
    fn answers(&self) -> bool {
        const CHECK: &str = "global $wpdb; try { return isset( $wpdb ) && is_object( $wpdb ) && method_exists( $wpdb, 'check_connection' ) && (bool) $wpdb->check_connection( false ); } catch ( \\Throwable $e ) { return false; }";
        speedyspec_php::eval("speedyspec://admin/database", CHECK).is_ok_and(|v| truthy(&v))
    }
}

/// The options through WordPress's own functions, for a worker without a database (the database's options API
/// replaces it wherever there is one).
pub struct PhpOptions;

/// A PHP exception is kept whole, to be rethrown; anything else failed below PHP.
fn options_error(error: NativeError) -> OptionsError {
    match error {
        NativeError::Rethrow(exception) => OptionsError::Php(exception),
        other => OptionsError::Db(format!("{other:?}")),
    }
}

impl Options for PhpOptions {
    fn get_option(&self, name: &str, default: Option<Php>) -> Result<Php, OptionsError> {
        let mut args = vec![s(name)];
        args.extend(default);
        call("get_option", &args).map_err(options_error)
    }

    fn add_option(
        &self,
        name: &str,
        value: Php,
        deprecated: Php,
        autoload: Php,
    ) -> Result<bool, OptionsError> {
        call("add_option", &[s(name), value, deprecated, autoload])
            .map(|v| truthy(&v))
            .map_err(options_error)
    }

    fn update_option(&self, name: &str, value: Php, autoload: Php) -> Result<bool, OptionsError> {
        call("update_option", &[s(name), value, autoload])
            .map(|v| truthy(&v))
            .map_err(options_error)
    }

    fn delete_option(&self, name: &str) -> Result<bool, OptionsError> {
        call("delete_option", &[s(name)])
            .map(|v| truthy(&v))
            .map_err(options_error)
    }
}

/// The network options through WordPress's own functions (`get_network_option()` and friends, which
/// `get_site_option()` calls with no network), for a worker without a database, as [`PhpOptions`] is for the options.
pub struct PhpNetworkOptions;

fn network(network_id: Option<u64>) -> Php {
    network_id.map_or(Php::Null, |id| {
        Php::Int(i64::try_from(id).unwrap_or(i64::MAX))
    })
}

impl NetworkOptions for PhpNetworkOptions {
    fn get_network_option(
        &self,
        network_id: Option<u64>,
        name: &str,
        default: Option<Php>,
    ) -> Result<Php, OptionsError> {
        let mut args = vec![network(network_id), s(name)];
        args.extend(default);
        call("get_network_option", &args).map_err(options_error)
    }

    fn add_network_option(
        &self,
        network_id: Option<u64>,
        name: &str,
        value: Php,
    ) -> Result<bool, OptionsError> {
        call("add_network_option", &[network(network_id), s(name), value])
            .map(|v| truthy(&v))
            .map_err(options_error)
    }

    fn update_network_option(
        &self,
        network_id: Option<u64>,
        name: &str,
        value: Php,
    ) -> Result<bool, OptionsError> {
        call(
            "update_network_option",
            &[network(network_id), s(name), value],
        )
        .map(|v| truthy(&v))
        .map_err(options_error)
    }

    fn delete_network_option(
        &self,
        network_id: Option<u64>,
        name: &str,
    ) -> Result<bool, OptionsError> {
        call("delete_network_option", &[network(network_id), s(name)])
            .map(|v| truthy(&v))
            .map_err(options_error)
    }
}

/// `_ss_admin_no_batch( $endpoints )`: every route of the `ss-admin-api/v1` namespace without `allow_batch`, on the
/// route and on each of its handlers, so `/batch/v1` refuses them whatever registered them (Task 9's ruling: admin
/// routes are never batchable).
pub(crate) fn no_batch(args: &[Php]) -> Result<Php, NativeError> {
    let endpoints = args.first().cloned().unwrap_or(Php::Null);
    let Php::Array(routes) = endpoints.read().into_owned() else {
        return Ok(endpoints);
    };
    let prefix = format!("/{NAMESPACE}");
    let routes = routes
        .into_iter()
        .map(|(route, handlers)| {
            let path = key_text(&route);
            let admin = path == prefix || path.starts_with(&format!("{prefix}/"));
            let namespaced = matches!(
                &*handlers.read(),
                Php::Array(items) if items.iter().any(|(k, v)| key_text(k) == "namespace" && text_of(v) == NAMESPACE)
            );
            if admin || namespaced {
                (route, without_batch(handlers))
            } else {
                (route, handlers)
            }
        })
        .collect();
    Ok(Php::Array(routes))
}

/// `handlers` (a route's options and its handlers, or one handler) with no `allow_batch` anywhere.
fn without_batch(handlers: Php) -> Php {
    let Php::Array(items) = handlers.read().into_owned() else {
        return handlers;
    };
    Php::Array(
        items
            .into_iter()
            .filter(|(k, _)| *k != Key::Str("allow_batch".into()))
            .map(|(k, v)| match k {
                Key::Int(_) => (k, without_batch(v)),
                _ => (k, v),
            })
            .collect(),
    )
}

/// Adds the `rest_endpoints` callback, last, so nothing after it gives a route `allow_batch` back.
pub(crate) fn request_start() {
    if !yes("function_exists", &[s("add_filter")]) {
        return;
    }
    let _ = call(
        "add_filter",
        &[
            s("rest_endpoints"),
            s(NO_BATCH_FILTER),
            Php::Int(i64::MAX),
            Php::Int(1),
        ],
    );
}

/// Test only: see `auth::soil`.
#[cfg(test)]
pub(crate) fn soil(dirty: bool) -> bool {
    if dirty {
        FORCED_LOCALE.with(|forced| *forced.borrow_mut() = Some("de_DE".into()));
    }
    FORCED_LOCALE.with(|forced| forced.borrow().is_none())
}

#[cfg(test)]
mod tests {
    use super::network_root;

    #[test]
    fn the_network_root_drops_the_addressed_blog() {
        let path = "/wp-json/ss-admin-api/v1/sites/12/";
        assert_eq!(network_root(path, None).as_deref(), Some(path));
        assert_eq!(
            network_root("/wp-json/ss-admin-api/v1/sites/12/sites/3/", Some("3")).as_deref(),
            Some(path)
        );
        let query = "/index.php?rest_route=/ss-admin-api/v1/sites/12/";
        assert_eq!(
            network_root(&format!("{query}sites/3/"), Some("3")).as_deref(),
            Some(query)
        );
        // Not the addressed blog, or not a root at all.
        assert_eq!(
            network_root("/wp-json/ss-admin-api/v1/sites/12/sites/4/", Some("3")),
            None
        );
        assert_eq!(network_root("https://x/sites/12/", None), None);
        assert_eq!(
            network_root("/wp-json/ss-admin-api/v1/sites/12", None),
            None
        );
    }
}

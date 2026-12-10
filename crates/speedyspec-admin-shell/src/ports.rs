//! What the shell reads through: the area ports (contracts; `None` is an area not converted yet), and the WordPress
//! helpers and hooks it still calls in PHP (Ports and Adapters: `speedyspec-admin-php` adapts PHP to these).

use std::rc::Rc;

use speedyspec_admin::RedirectHelpers;
use speedyspec_admin_contracts::{
    AdminContext, CapturedAsset, ClassicAdmin, ClassicEnvironment, MenuSource, PageRegistry,
    RouteRegistry, ScreenEntry,
};
use speedyspec_operation_contracts::{Identity, Value};
use speedyspec_wp_hooks_contracts::HookValue;
use speedyspec_wp_i18n_contracts::{TextDomainDirectories, TranslationFileReader};
use speedyspec_wp_meta_contracts::Metadata;
use speedyspec_wp_options_contracts::Options;
use speedyspec_wp_screen_contracts::Screens;
use speedyspec_wp_scripts_contracts::{Dependencies, DependencyKind, ScriptModules};
use speedyspec_wp_settings_contracts::{AllowedOptions, SettingsErrors};
use speedyspec_wp_sites_contracts::MySites;
use speedyspec_wp_tokens_contracts::TokenScope;
use speedyspec_wp_users_contracts::{
    Authentication, Capabilities, Nonces, SessionChanges, SessionTokens, Sites, UserId,
    UserProfiles, Users,
};

/// Everything a shell route reads through, resolved for one request.
#[derive(Clone)]
pub struct ShellPorts {
    pub identity: Rc<dyn Identity>,
    pub pages: Rc<dyn PageRegistry>,
    /// The admin routes: a page whose data is a plain route's answer is answered through it.
    pub routes: Rc<dyn RouteRegistry>,
    /// The classic menu (`$menu`, `$submenu` after `admin_menu`), the tree the router merges the registered pages
    /// into.
    pub menu: Rc<dyn MenuSource>,
    /// Always bound: the admin API app requires a database (P21).
    pub options: Rc<dyn Options>,
    /// The metadata API (`update_user_meta()` and friends, as `Metadata` with the `user` type); always bound, as the
    /// options are.
    pub meta: Rc<dyn Metadata>,
    /// The users lane's read surface: a user's `wp_users` row (the display name).
    pub users: Option<Rc<dyn Users>>,
    /// A user's locale, avatar and `wp_user_settings`.
    pub profiles: Option<Rc<dyn UserProfiles>>,
    pub capabilities: Option<Rc<dyn Capabilities>>,
    /// The users contracts' `Sites`: `current_blog_id`.
    pub user_sites: Option<Rc<dyn Sites>>,
    pub auth: Option<Rc<dyn Authentication>>,
    pub tokens: Option<Rc<dyn SessionTokens>>,
    pub changes: Option<Rc<dyn SessionChanges>>,
    pub nonces: Option<Rc<dyn Nonces>>,
    pub sites: Option<Rc<dyn MySites>>,
    /// The `settings` area's allowed options (`wp_get_allowed_options()`): with it or [`Self::settings_errors`]
    /// unbound, a Settings API save (`options.php`) answers 501.
    pub settings_allowed: Option<Rc<dyn AllowedOptions>>,
    /// The `settings` area's settings errors (`add_settings_error()`, `get_settings_errors()`).
    pub settings_errors: Option<Rc<dyn SettingsErrors>>,
    /// `$wp_textdomain_registry`: where plugin and theme text domains keep their files.
    pub text_domains: Option<Rc<dyn TextDomainDirectories>>,
    /// Reads translation files (`WP_Translation_File::create()`); always bound.
    pub translation_files: Rc<dyn TranslationFileReader>,
    pub screens: Option<Rc<dyn Screens>>,
    pub scripts: Option<Rc<dyn Dependencies>>,
    pub styles: Option<Rc<dyn Dependencies>>,
    pub modules: Option<Rc<dyn ScriptModules>>,
    pub classic: Rc<dyn ClassicEnvironment>,
    pub classic_admin: Rc<dyn ClassicAdmin>,
    pub cookies: Rc<dyn ResponseCookies>,
    pub helpers: Rc<dyn ShellHelpers>,
    pub hooks: Rc<dyn ShellHooks>,
    pub multisite: bool,
    /// `speedyspec-php-runtime`'s `CARGO_PKG_VERSION`, injected by the runtime.
    pub runtime_version: &'static str,
    /// Whether the database answers, for `/readyz`.
    pub database: Rc<dyn DatabaseHealth>,
    /// The connected installations `My Sites` lists; `None` when the members area is unbound.
    pub members: Option<Rc<dyn MemberSites>>,
    /// The scopes of the API token the request authenticated with; `None` when it did not authenticate with one.
    /// `sites` lists only the blogs they reach.
    pub token_scopes: Option<Vec<TokenScope>>,
    /// Whether the request being served may only read (a read-only member's connection or request): the shell then
    /// writes nothing it would only cache (the router's version).
    pub read_only: ReadOnlyRequest,
}

/// Asked during the request: whether it may only read. Always `false` outside a connected installation's worker.
pub type ReadOnlyRequest = Rc<dyn Fn() -> bool>;

/// Builds the answer of a request whose page data callback (or a classic screen's hook) exited: the HTTP status and
/// the JSON body.
pub type DataExitAnswer = Rc<dyn Fn() -> (u16, Value)>;

/// Builds the answer of a request whose classic screen's hook exited, from what the screen's hooks printed so far
/// (`(hook, html)` in the order they ran, the interrupted hook's partial output last): the HTTP status and the JSON
/// body.
pub type ScreenExitAnswer = Rc<dyn Fn(&[(String, String)]) -> (u16, Value)>;

/// Puts back the globals a [`ShellHelpers::snapshot_globals`] call kept.
pub type RestoreGlobals = Box<dyn FnOnce()>;

/// One connected installation as `My Sites` lists it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MemberSite {
    /// The hub's id for the member.
    pub id: u64,
    /// Its display name.
    pub name: String,
    /// Its home URL.
    pub home: String,
    /// Its own REST root, for information only.
    pub rest_root: String,
    /// `installation`, `network` or `token`.
    pub kind: &'static str,
    /// `read-write`, `read-only` or `token`.
    pub access: &'static str,
    /// Where the hub serves the member's admin API.
    pub admin_root: String,
}

/// Why the member listing failed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MemberSitesError {
    /// The area behind the listing is not bound; the answer names it in `X-SS-Admin-Unavailable`.
    Unavailable {
        /// The area.
        area: &'static str,
    },
    /// Anything else; the caller answers 500 without saying what.
    Failed,
}

/// The connected installations a hub user may enter (a port owned by the shell, implemented where the members area
/// is composed).
pub trait MemberSites {
    /// The members visible to `user`, ascending by id: all of them for a super admin, else those they hold a grant
    /// for. `admin_base` is the hub's `{rest url}ss-admin-api/v1/`, which each row's `admin_root` extends.
    ///
    /// # Errors
    ///
    /// [`MemberSitesError::Unavailable`] when the member area is not bound, else [`MemberSitesError::Failed`].
    fn visible_to(
        &self,
        user: u64,
        super_admin: bool,
        admin_base: &str,
    ) -> Result<Vec<MemberSite>, MemberSitesError>;
}

/// Whether the database answers right now: a trivial query on the connection, never a cached value (`/readyz`).
pub trait DatabaseHealth {
    fn answers(&self) -> bool;
}

/// The WordPress helpers with no Rust port yet, called in PHP. Each task adds the ones it uses (P15).
pub trait ShellHelpers: RedirectHelpers {
    /// `__( $text )`.
    fn translate(&self, text: &str) -> String;
    /// `wp_strip_all_tags( $s )`.
    fn strip_tags(&self, s: &str) -> String;
    /// `home_url( $path )`.
    fn home_url(&self, path: &str) -> String;
    /// `is_rtl()`.
    fn is_rtl(&self) -> bool;
    /// `wp_timezone_string()`.
    fn timezone_string(&self) -> String;
    /// `add_query_arg( $key, $value, $url )`.
    fn add_query_arg(&self, key: &str, value: &str, url: &str) -> String;
    /// `remove_query_arg( $keys, $url )`.
    fn remove_query_args(&self, keys: &[&str], url: &str) -> String;
    /// `wp_kses_post( $html )`.
    fn kses_post(&self, html: &str) -> String;
    /// `wp_kses( $html, $allowed )`: each element with its allowed attributes.
    fn kses(&self, html: &str, allowed: &[(&str, &[&str])]) -> String;
    /// `COOKIEHASH`.
    fn cookie_hash(&self) -> String;
    /// `COOKIEPATH`.
    fn cookie_path(&self) -> String;
    /// `is_ssl()`.
    fn is_ssl(&self) -> bool;
    /// The keys of the `$post_type_meta_caps` global.
    fn post_type_meta_caps(&self) -> Vec<String>;

    // The session routes (Task 10).
    /// `html_entity_decode( $s, ENT_QUOTES, 'UTF-8' )`.
    fn html_entity_decode(&self, s: &str) -> String;
    /// `admin_url( $path )`.
    fn admin_url_to(&self, path: &str) -> String;
    /// `user_admin_url()`.
    fn user_admin_url(&self) -> String;
    /// `get_dashboard_url( $user )`.
    fn dashboard_url(&self, user: UserId) -> String;
    /// Whether `get_active_blog_for_user( $user )` finds a site.
    fn has_active_blog(&self, user: UserId) -> bool;
    /// `is_allowed_http_origin( $origin )` is truthy.
    fn is_allowed_http_origin(&self, origin: &str) -> bool;
    /// Whether `origin` is on the admin origin allow list (`SPEEDYSPEC_ADMIN_ORIGINS`).
    fn is_admin_origin(&self, origin: &str) -> bool;
    /// `$_COOKIE[ $name ]`, when it is a string.
    fn request_cookie(&self, name: &str) -> Option<String>;
    /// `wp_set_current_user( $user )`.
    fn set_current_user(&self, user: UserId);
    /// The uuid of the application password WordPress's own `Authorization: Basic` check authenticated this request
    /// with (`rest_get_authenticated_app_password()`), if any.
    fn authenticated_app_password(&self) -> Option<String>;
    /// `wp_admin_admin_email_verification( $redirect_to )`: what the administration email verification shows.
    fn admin_email_verification(&self, redirect_to: &str) -> Value;
    /// `time()`.
    fn now(&self) -> i64;

    // The gate (Task 11).
    /// `$upgrading` as `ABSPATH . '.maintenance'` sets it, when that file exists and `wp_installing()` is false
    /// (the start of `wp_is_maintenance_mode()`); `None` otherwise.
    fn maintenance_started(&self) -> Option<i64>;

    // The router (Task 12).
    /// `site_url()`.
    fn site_url(&self) -> String;
    /// The origin (`scheme://host[:port]`) of this request's accepted `X-SS-Admin-Base`, when it sent one: where the
    /// detached admin is served from (Ruling R5). `None` is the site's own `/wp-admin/`, on the site's origin.
    fn admin_origin(&self) -> Option<String>;
    /// `wp_generate_uuid4()`.
    fn uuid4(&self) -> String;
    /// `_wp_admin_page_screen( $lookup, $context )`: the classic screen of a page (its screen id, query and globals,
    /// as `wp-admin/admin.php` sets them for the path).
    fn page_screen(&self, lookup: &str, context: AdminContext) -> ScreenEntry;
    /// `_wp_admin_menu_refuses_screen( $lookup, $context )`: whether the classic menu refuses the screen to the
    /// current user.
    fn menu_refuses_screen(&self, lookup: &str, context: AdminContext) -> bool;
    /// What the request answers if plugin code exits while a page's data callback runs (`None`: the default, an
    /// empty data map): the router's whole answer, so the client still gets the router's shape. It is built when the
    /// exit happens (PHP still running), so what it reads comes after the callback, as in the reference.
    fn set_data_exit_answer(&self, answer: Option<DataExitAnswer>);

    // The notices and screen assets (Task 13).
    /// `_wp_admin_captured_assets( wp_scripts() or wp_styles(), $handles, … )`: `handles` and their dependencies, in
    /// load order, their URLs resolved as the loaders resolve them (Ruling R5 for root-relative URLs); empty when that
    /// registry is not bound.
    fn captured_assets(&self, kind: DependencyKind, handles: &[String]) -> Vec<CapturedAsset>;
    /// `_wp_admin_root_relative( admin_url( 'admin-ajax.php' ) )['url']` (Ruling R5): the classic `ajaxurl`.
    fn ajax_url(&self) -> String;
    /// `$wp_locale->number_format`: its thousands separator and its decimal point.
    fn number_format(&self) -> (String, String);
    /// `_wp_admin_snapshot_globals( $names )`: the globals as they are now; calling the answer puts them back
    /// (`_wp_admin_restore_globals()`). One that was not set comes back as `null` (`isset()` false, as the reference's
    /// unset; `array_key_exists()` differs), since the PHP runtime cannot unset a global.
    fn snapshot_globals(&self, names: &[&str]) -> RestoreGlobals;
    /// What the request answers if plugin code exits while a route runs a classic screen's hooks (`None`: the
    /// classic environment's own answer): the route's answer, so the client still gets the route's shape. It is
    /// built when the exit happens, from what the screen's hooks printed so far.
    fn set_screen_exit_answer(&self, answer: Option<ScreenExitAnswer>);

    // The screen preferences (Task 14).
    /// `sanitize_key( $key )`, its `sanitize_key` filter included.
    fn sanitize_key(&self, key: &str) -> String;
    /// The user meta key `update_user_option( $user, $option, … )` writes for a site's own option:
    /// `$wpdb->get_blog_prefix() . $option`.
    fn user_option_name(&self, option: &str) -> String;
    /// `get_post_types()`: the registered post types' names.
    fn post_types(&self) -> Vec<String>;
    /// `get_taxonomies()`: the registered taxonomies' names.
    fn taxonomies(&self) -> Vec<String>;

    // The translations and the sites (Task 15).
    /// `WP_LANG_DIR`.
    fn lang_dir(&self) -> String;
    /// `get_template_directory()`.
    fn template_directory(&self) -> String;
    /// `get_stylesheet_directory()`.
    fn stylesheet_directory(&self) -> String;
    /// `_load_script_textdomain_from_src( $handle, $src, $domain, $path, false )` with `determine_locale()` answering
    /// `locale` (its `pre_determine_locale` filter, last): the script translations' JSON, `None` for `false` (or for
    /// anything but a string a filter returned).
    fn script_textdomain(
        &self,
        handle: &str,
        src: &str,
        domain: &str,
        path: &str,
        locale: &str,
    ) -> Option<String>;
    /// `rest_url()`.
    fn rest_url(&self) -> String;

    // The plugin screens (Task 16).
    /// Leaves `admin_init` to the caller when the classic menu is built later in this request: a plugin screen fires
    /// it inside its screen, after `admin_menu`, as `wp-admin/admin.php` does. Whether `admin_init` is still to fire
    /// (false when it already fired in this request).
    fn defer_admin_init(&self) -> bool;
    /// `wp-admin/options-head.php`, which `wp-admin/admin-header.php` runs for a page under Settings: `$action` from
    /// `$_REQUEST['action']`, "Settings saved." for a request with `updated` and `page`, and what `settings_errors()`
    /// prints. The screen must be entered.
    fn options_head(&self) -> String;

    // The plugin screen posts (Task 17).
    /// `sanitize_text_field( $text )`, its `sanitize_text_field` filter included.
    fn sanitize_text_field(&self, text: &str) -> String;
    /// `set_transient( $name, $value, $expiration )`: whether it was set.
    fn set_transient(&self, name: &str, value: HookValue, expiration: i64) -> bool;
    /// `load_default_textdomain( $locale )`: whether the text domain loaded.
    fn load_default_textdomain(&self, locale: &str) -> bool;
    /// `wp_get_referer()`: `$_REQUEST['_wp_http_referer']` (else the `Referer` header) when it is not the request's
    /// own URL and `wp_validate_redirect()` allows it; `None` for `false`. The screen must be entered.
    fn wp_get_referer(&self) -> Option<String>;
    /// `_deprecated_argument( $function_name, $version, $message )`.
    fn deprecated_argument(&self, function: &str, version: &str, message: &str);
    /// `has_action( $hook )` is truthy: a callback is hooked to `hook`.
    fn has_action(&self, hook: &str) -> bool;
    /// `sanitize_url( $url )`, its `clean_url` filter included.
    fn sanitize_url(&self, url: &str) -> String;
    /// `esc_url( $url )`, its `clean_url` filter included.
    fn esc_url(&self, url: &str) -> String;

    /// The first failure a helper met since the last call (its own answer was then empty or false): the route
    /// answers it instead of what it computed.
    fn take_failure(&self) -> Option<ShellFailure>;

    /// Whether this is a connected network's member worker and, if so, where the hub serves the network's admin API.
    /// [`MemberNetwork::NotNetwork`] anywhere else (the default), where each blog's admin API is under its own REST
    /// root. Asked once per listing.
    fn member_network(&self) -> MemberNetwork {
        MemberNetwork::NotNetwork
    }
}

/// Whether a worker serves a connected network's blogs, and where the hub serves them.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum MemberNetwork {
    /// Not a connected network's member worker: each blog's admin API is under its own REST root.
    #[default]
    NotNetwork,
    /// A connected network's member worker that was not told the hub's REST origin: its blogs are listed without
    /// `adminRoot` rather than with a root that does not go through the hub.
    Unrooted,
    /// A connected network's member worker, and where the hub serves its blogs.
    Rooted(MemberNetworkRoot),
}

/// Where the hub serves a connected network's admin API: `root` for the network's main blog (`BLOG_ID_CURRENT_SITE`),
/// `{root}sites/{blog}/` for its other blogs.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MemberNetworkRoot {
    /// The front's member root, made absolute with the hub's REST origin from its admit decision (never the request's
    /// Host, nor the static admin's base), ending in `/`.
    pub root: String,
    /// The network's main blog.
    pub main_blog: u64,
}

impl MemberNetworkRoot {
    /// The admin root of `blog`.
    pub fn admin_root(&self, blog: u64) -> String {
        if blog == self.main_blog {
            self.root.clone()
        } else {
            format!("{}sites/{blog}/", self.root)
        }
    }
}

/// Why plugin code a shell route ran (a hook callback, or a helper's filters) did not return.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ShellFailure {
    /// `wp_die()`: its message (markup kept) and status.
    Died { message: String, status: u16 },
    /// A PHP exception or error; `detail` is for the log, never the client.
    Thrown { detail: String },
}

/// Sends `Set-Cookie` through PHP (`setcookie()`/`header( …, false )`); never through `AdminReply.headers`, which keep
/// one value per name (P12).
pub trait ResponseCookies {
    /// Sends one `Set-Cookie` line (the value after `Set-Cookie: `).
    fn set_cookie(&self, set_cookie_line: &str);
}

/// WordPress's hooks, as a shell route fires them.
/// A callback that throws or dies fails the call: the route answers that, never the unfiltered value.
pub trait ShellHooks {
    /// `apply_filters( $hook, ...$args )`.
    fn apply_filters(&self, hook: &str, args: &[Value]) -> Result<Value, ShellFailure>;
    /// `do_action( $hook, ...$args )`.
    fn do_action(&self, hook: &str, args: &[Value]) -> Result<(), ShellFailure>;
    /// `apply_filters( $hook, ...$args, $user )` with `$user` the `WP_User` of `user`, as filters such as
    /// `login_redirect` are given it.
    fn apply_filters_with_user(
        &self,
        hook: &str,
        args: &[Value],
        user: UserId,
    ) -> Result<Value, ShellFailure>;
}

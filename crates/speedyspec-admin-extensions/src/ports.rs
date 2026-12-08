//! What the extension routes read through: the area ports (contracts; `None` is an area not converted yet), and the
//! WordPress helpers, hooks, writes and uploads they still reach in PHP (Ports and Adapters: `speedyspec-admin-php`
//! adapts PHP to these).

use std::rc::Rc;

use speedyspec_admin::RedirectHelpers;
use speedyspec_admin_contracts::{ClassicEnvironment, ScreenScope};
use speedyspec_admin_shell::{ShellFailure, ShellHooks};
use speedyspec_operation_contracts::{Identity, Value};
use speedyspec_wp_extension_directory_contracts::ExtensionDirectory;
use speedyspec_wp_filesystem_contracts::{FileEditor, Filesystem, LoopbackAuth};
use speedyspec_wp_meta_contracts::Metadata;
use speedyspec_wp_options_contracts::{NetworkOptions, Options};
use speedyspec_wp_plugins_contracts::Plugins;
use speedyspec_wp_screen_contracts::Screens;
use speedyspec_wp_themes_contracts::Themes;
use speedyspec_wp_updates_contracts::{AutoUpdates, UpdateChecks};
use speedyspec_wp_upgrader_contracts::{Upgrader, UploadedFile, UploadedPackages};
use speedyspec_wp_users_contracts::Nonces;

use crate::{AnswerBuilders, ExtError};

/// Builds the ports for one call (they are resolved per request: what is bound can change between requests).
pub type ExtensionPortsFactory = Rc<dyn Fn() -> ExtensionPorts>;

/// Everything an extension route reads through, resolved for one request (Service Locator, optional: an unbound
/// area is `None`, and a route that needs it answers as unavailable).
#[derive(Clone)]
pub struct ExtensionPorts {
    pub identity: Rc<dyn Identity>,
    /// Always bound: the admin API app requires a database.
    pub options: Rc<dyn Options>,
    /// `get_site_option()` and friends; always bound, as the options are.
    pub network_options: Rc<dyn NetworkOptions>,
    /// The metadata API (user meta: `update_user_meta()`, `get_user_option()`); always bound.
    pub meta: Rc<dyn Metadata>,
    pub hooks: Rc<dyn ShellHooks>,
    /// The `wp_admin_{plugin,theme}_answer_builders` filters (always bound, as the hooks are: a PHP callable a plugin
    /// adds cannot travel back through [`ShellHooks::apply_filters`]'s operation values).
    pub builders: Rc<dyn AnswerBuilders>,
    pub helpers: Rc<dyn ExtensionHelpers>,
    pub writes: Rc<dyn WriteRunner>,
    pub guard: Rc<dyn ExtensionGuard>,
    pub files: Rc<dyn RequestFiles>,
    /// The file editor's loopback credential (R7); always bound, as the helpers are.
    pub loopback: Rc<dyn LoopbackCookies>,
    /// Phase 2's classic screen entry (R8: bulk handlers run in it); always bound, as in the shell.
    pub classic: Rc<dyn ClassicEnvironment>,
    /// The plugins' bulk handlers (`handle_bulk_actions-plugins`), run in the classic screen; always bound, as the
    /// hooks are (a filter whose callbacks are each isolated cannot run through [`ShellHooks::apply_filters`]).
    pub bulk: Rc<dyn BulkActions>,
    /// The `screen` area: `None` makes a route that enters a classic screen answer `501` `screen` before entering.
    pub screens: Option<Rc<dyn Screens>>,
    pub nonces: Option<Rc<dyn Nonces>>,
    pub plugins: Option<Rc<dyn Plugins>>,
    pub themes: Option<Rc<dyn Themes>>,
    pub filesystem: Option<Rc<dyn Filesystem>>,
    /// The `file-editor` area.
    pub file_editor: Option<Rc<dyn FileEditor>>,
    pub upgrader: Option<Rc<dyn Upgrader>>,
    /// The private `upgrader` attachments, part of the `upgrader` area.
    pub packages: Option<Rc<dyn UploadedPackages>>,
    /// The `updates` area, with [`ExtensionPorts::auto_updates`].
    pub update_checks: Option<Rc<dyn UpdateChecks>>,
    pub auto_updates: Option<Rc<dyn AutoUpdates>>,
    /// The `extension-directory` area.
    pub directory: Option<Rc<dyn ExtensionDirectory>>,
    pub multisite: bool,
}

/// `wp_kses()`'s allowed list.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KsesList<'a> {
    /// The `$allowedtags` global (`wp_kses( $html, 'data' )`'s list).
    AllowedTags,
    /// Each element with its allowed attributes.
    Tags(&'a [(&'a str, &'a [&'a str])]),
}

/// An item of the classic admin submenu (`$submenu[ $parent ][]`): its label (`[0]`, markup with a bubble), the
/// capability it needs (`[1]`) and its file or plugin page (`[2]`).
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct SubmenuItem {
    pub label: String,
    pub capability: String,
    pub file: String,
}

/// The WordPress helpers with no Rust port yet, called in PHP: one method per function, each with its filters.
/// `admin_url()` and `wp_validate_redirect()` come from [`RedirectHelpers`], so `speedyspec_admin::redirect_target`
/// (`wp_admin_redirect_target()`, Rust) runs over the same helpers.
pub trait ExtensionHelpers: RedirectHelpers {
    /// `__( $text )`, or `_x( $text, $context )` with a context; the `default` text domain.
    fn translate(&self, text: &str, context: Option<&str>) -> String;
    /// `_n( $single, $plural, $number )`, or `_nx( $single, $plural, $number, $context )` with a context; the
    /// `default` text domain.
    fn translate_plural(
        &self,
        single: &str,
        plural: &str,
        number: i64,
        context: Option<&str>,
    ) -> String;
    /// `esc_attr( $text )`.
    fn esc_attr(&self, text: &str) -> String;
    /// `sanitize_title( $title )`.
    fn sanitize_title(&self, title: &str) -> String;
    /// `sanitize_key( $key )`.
    fn sanitize_key(&self, key: &str) -> String;
    /// `sanitize_text_field( $text )`.
    fn sanitize_text_field(&self, text: &str) -> String;
    /// `wp_kses( $html, $allowed )`.
    fn kses(&self, html: &str, allowed: &KsesList) -> String;
    /// `esc_html( $text )`.
    fn esc_html(&self, text: &str) -> String;
    /// `esc_url_raw( $url, $protocols )`; an empty `protocols` is the default list.
    fn esc_url_raw(&self, url: &str, protocols: &[&str]) -> String;
    /// `wp_strip_all_tags( $html )`.
    fn strip_all_tags(&self, html: &str) -> String;
    /// PHP's `strip_tags( $html )`.
    fn strip_tags(&self, html: &str) -> String;
    /// `(int) strtotime( $time )`: 0 when PHP cannot read it.
    fn strtotime(&self, time: &str) -> i64;
    /// `WP_Plugin_Dependencies::get_dependency_data( $slug )`: the `name`, `slug` and `version` of the WordPress.org
    /// data it holds for a required plugin (each empty when missing), or `None` when it answers `false`.
    fn plugin_dependency(&self, slug: &str) -> Option<(String, String, String)>;
    /// `html_entity_decode( $text, ENT_QUOTES | ENT_HTML5, 'UTF-8' )`.
    fn html_entity_decode(&self, text: &str) -> String;
    /// `links_add_base_url( $html, $base )`.
    fn links_add_base_url(&self, html: &str, base: &str) -> String;
    /// `links_add_target( $html, $target )`.
    fn links_add_target(&self, html: &str, target: &str) -> String;
    /// `wp_star_rating( [ 'rating' => $rating, 'type' => $kind, 'number' => $number, 'echo' => false ] )`.
    fn star_rating(&self, rating: f64, kind: &str, number: u64) -> String;
    /// `human_time_diff( $from )`.
    fn human_time_diff(&self, from: i64) -> String;
    /// `wp_customize_url( $stylesheet )`.
    fn customize_url(&self, stylesheet: &str) -> String;
    /// `wp_nonce_url( $url, $action )`.
    fn nonce_url(&self, url: &str, action: &str) -> String;
    /// `admin_url( $path )`, resolved against the request's accepted `X-SS-Admin-Base` as phase 2's helpers are.
    /// It is also `self_admin_url( $path )`: the REST path is never in the network admin (R11).
    fn admin_url_to(&self, path: &str) -> String;
    /// The user meta key `get_user_option( $option )` reads for a site's own option:
    /// `$wpdb->get_blog_prefix() . $option`.
    fn user_option_name(&self, option: &str) -> String;
    /// `(string) get_user_option( $option )` for the current user, its `get_user_option_{$option}` filter fired with
    /// the user.
    fn user_option(&self, option: &str) -> String;
    /// `get_bloginfo( 'version' )`.
    fn wp_version(&self) -> String;
    /// `PHP_VERSION`.
    fn php_version(&self) -> String;
    /// `is_php_version_compatible( $required )`.
    fn php_version_compatible(&self, required: &str) -> bool;
    /// `is_wp_version_compatible( $required )`.
    fn wp_version_compatible(&self, required: &str) -> bool;
    /// `has_filter( $hook )` is truthy: a callback is hooked to `hook`.
    fn has_filter(&self, hook: &str) -> bool;
    /// Whether `hook` has a callback other than `except`, each a named callback (a function name, or
    /// `Class::method` for a method) at its priority.
    fn has_callbacks_except(&self, hook: &str, except: &[(&str, i64)]) -> bool;
    /// `get_current_user_id()`.
    fn current_user(&self) -> u64;
    /// `number_format_i18n( $number )`: no decimals, in the locale's separators.
    fn number_format_i18n(&self, number: f64) -> String;
    /// `set_url_scheme( $url )`: the request's scheme on an absolute or protocol-relative address.
    fn set_url_scheme(&self, url: &str) -> String;
    /// `home_url()`.
    fn home_url(&self) -> String;
    /// `site_url()`.
    fn site_url(&self) -> String;
    /// `esc_url( $url )`.
    fn esc_url(&self, url: &str) -> String;
    /// `wp_get_update_php_url()`.
    fn update_php_url(&self) -> String;
    /// `wp_update_php_annotation( $before, $after, false )`: empty when there is no annotation.
    fn update_php_annotation(&self, before: &str, after: &str) -> String;
    /// `validate_current_theme()`: whether the active theme is usable (when it is not, WordPress switches to the
    /// default theme; its `validate_current_theme` filter can skip the check).
    fn validate_current_theme(&self) -> bool;
    /// `$submenu[ $parent ]` of the classic menu the router loaded (`wp_admin_load_classic_menu()`), its items in
    /// order; `None` when the submenu has no such entry.
    fn classic_submenu(&self, parent: &str) -> Option<Vec<SubmenuItem>>;
    /// `_wp_admin_parse_menu_label( $label )['label']`: a menu label as plain text, without its bubble (the classic
    /// menu's own Rust parser, which lives beside the menu in the adapter).
    fn menu_label(&self, label: &str) -> String;
    /// `get_plugin_page_hook( $page, $parent )`; `None` when it is empty.
    fn plugin_page_hook(&self, page: &str, parent: &str) -> Option<String>;
    /// `file_exists( WP_PLUGIN_DIR . "/$file" )`.
    fn plugin_file_exists(&self, file: &str) -> bool;
    /// `is_file( WP_PLUGIN_DIR . "/$file" )`: a file, not a folder.
    fn plugin_is_file(&self, file: &str) -> bool;
    /// `WP_PLUGIN_DIR`: the plugins folder's absolute path, without a trailing slash.
    fn plugin_dir(&self) -> String;
    /// `file_exists( ABSPATH . "wp-admin/$file" )`.
    fn admin_file_exists(&self, file: &str) -> bool;
    /// `network_admin_url( $path )`.
    fn network_admin_url_to(&self, path: &str) -> String;
    /// `get_theme_feature_list( false )`: the core theme features, translated, without asking WordPress.org; each
    /// group with its `(value, label)` features, in order.
    fn theme_feature_list(&self) -> Vec<(String, Vec<(String, String)>)>;
    /// The first failure a helper met since the last call (its own answer was then empty or false): the route
    /// answers it instead of what it computed.
    fn take_failure(&self) -> Option<ShellFailure>;
}

/// Runs a write as `_wp_admin_rest_write()` does: without the request's posted body, a `wp_die()` answered as
/// `{prefix}_write_died` and a PHP exception as `{prefix}_write_failed`, everything it changed restored. With
/// `record_redirects`, a `wp_redirect()` inside the write is recorded and returns `false` instead of being sent (the
/// package controller's redirect recorder).
pub trait WriteRunner {
    fn run(
        &self,
        prefix: &str,
        record_redirects: bool,
        write: &mut dyn FnMut() -> Result<Value, ExtError>,
    ) -> Result<Value, ExtError>;
}

/// What extension code runs under the guard (Strategy: the route's answers differ by it; the guard itself only lets a
/// PHP `Error` pass on while deactivating, as the reference's `$fatal` is `null` there).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GuardContext {
    /// A plugin's activation (`activate`).
    Activate,
    /// A plugin card's activation (`activate-card`): the card's builder runs next.
    ActivateCard,
    /// One plugin of a bulk activation (`activate-selected`).
    ActivateSelected,
    /// A paused plugin's resume (`resume`).
    Resume,
    /// Deactivation hooks (`deactivate`): an `Error` passes on.
    Deactivate,
    /// A paused theme's resume.
    ThemeResume,
}

/// How guarded extension code ended.
#[derive(Clone, Debug, PartialEq)]
pub enum Guarded<T> {
    /// It returned (an `Exception` it threw included: that passes on as the run's own error).
    Done(T),
    /// It threw a PHP `Error` (outside [`GuardContext::Deactivate`]); the buffers it opened are discarded. `kind` is
    /// the PHP error type an uncaught `Error` ends a request with (`E_ERROR`).
    Fatal { message: String, kind: i32 },
    /// It called `exit` (or ended the script on a fatal error): only a signal. The script is ending, so the route
    /// calls no PHP after it; the request is answered at shutdown by the [`GuardExitAnswer`] the run was given.
    /// `redirected` is the first `wp_redirect()` it made.
    Exited { redirected: Option<String> },
}

/// How a request that guarded extension code ended is ending, as the [`GuardExitAnswer`] is told at shutdown.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum GuardEnding {
    /// On a fatal error (`E_ERROR`, `E_PARSE`, `E_CORE_ERROR`, `E_COMPILE_ERROR`, `E_USER_ERROR`,
    /// `E_RECOVERABLE_ERROR`).
    Fatal,
    /// On an `exit`, after the first `wp_redirect()` it made, if any.
    Exited { redirected: Option<String> },
}

/// The answer to a request that extension code ends while the guard runs it (`_wp_admin_code_guard_shutdown()`'s
/// `$answer`): its status and JSON body, or `None` to leave the request alone. The route computes what it needs
/// before the run (translations, the list location, a nonce); it is called at shutdown, where PHP runs again.
pub type GuardExitAnswer = Rc<dyn Fn(&GuardEnding) -> Option<(u16, Value)>>;

/// Runs extension code (an activation, a resume, a theme switch) under the extension guard
/// (`_wp_admin_code_guarded()`): a redirect it makes is recorded, not sent; a PHP `Error` it throws is
/// [`Guarded::Fatal`]; an `exit` is [`Guarded::Exited`], answered at shutdown.
pub trait ExtensionGuard {
    /// Runs `run` under the guard. `exit_answer` answers the request if the code ends it.
    fn run(
        &self,
        context: GuardContext,
        exit_answer: GuardExitAnswer,
        run: &mut dyn FnMut() -> Result<Value, ExtError>,
    ) -> Guarded<Result<Value, ExtError>>;

    /// The first redirect the last [`ExtensionGuard::run`] recorded.
    fn redirected(&self) -> Option<String>;

    /// The answer guard (`_wp_admin_plugin_answer_guard_answer( $status, $body, true )`): until the REST server is
    /// about to send the route's answer, a request that ends (a fatal error, an uncaught `Error` in a later filter)
    /// answers `status` with `body` as JSON instead, and PHP's own error display is off for the rest of the request. A
    /// later call replaces the answer.
    fn arm_answer(&self, status: u16, body: &Value);
}

/// What the plugins' bulk handlers gave.
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct BulkOutcome {
    /// The filtered location, when the last handler left a string (`$done['result']`); `None` for anything else.
    pub location: Option<String>,
    /// The first location a handler redirected to (`wp_redirect()`, `wp_safe_redirect()`), which stopped it.
    pub redirect: Option<String>,
    /// A handler called `exit` (or ended the script on a fatal error): only a signal. The script is ending, so the
    /// route calls no PHP after it; the request is answered at shutdown by the [`GuardExitAnswer`] the run was given.
    pub exited: bool,
}

/// Runs the plugins' bulk handlers as `wp_admin_bulk_in_screen( 'plugins', … )` runs them, in a classic `plugins`
/// screen the caller entered: `apply_filters( 'handle_bulk_actions-plugins', $location, $action, $plugins )` with
/// each callback isolated. A callback that throws or calls `wp_die()` fails alone (the location passes on unchanged);
/// what the callbacks print is discarded; a callback's `wp_redirect()` stops it and its location is kept as
/// [`BulkOutcome::redirect`] instead of being sent. A callback's `exit` is [`BulkOutcome::exited`], answered at
/// shutdown by `exit_answer`.
pub trait BulkActions {
    fn run(
        &self,
        scope: &dyn ScreenScope,
        location: &str,
        action: &str,
        plugins: &[String],
        exit_answer: GuardExitAnswer,
    ) -> BulkOutcome;
}

/// The multipart files PHP already parsed for this request.
pub trait RequestFiles {
    /// `$_FILES[ $field ]`; `None` when it is missing or not a single file's array.
    fn file(&self, field: &str) -> Option<UploadedFile>;
}

/// The login cookie the file editor's loopback carries (R7): the scrape of an edited PHP file asks the site's own
/// admin URL, which a REST request's own authentication does not reach.
pub trait LoopbackCookies {
    /// `WP_REST_Admin_File_Editor_Controller::session_cookie()`: an auth cookie of about two minutes for the current
    /// user's own WordPress session (the secure one when the admin is HTTPS), or `None` without one: no session
    /// token, a `logged_in` cookie that is not the current user's, or an application password.
    fn mint(&self) -> Option<LoopbackAuth>;
}

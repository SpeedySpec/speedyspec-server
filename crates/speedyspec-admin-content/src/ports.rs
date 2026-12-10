//! What the content routes read through: the area ports (contracts; `None` is an area not converted yet), the
//! write-side ports of the admin contracts, and the WordPress helpers they still call in PHP ([`ContentHelpers`]).
//!
//! Pattern: Ports and Adapters. `speedyspec-admin-php` builds [`ContentPorts`] per request from the container and
//! adapts PHP to [`ContentHelpers`].

use std::collections::BTreeMap;
use std::rc::Rc;

use speedyspec_admin::RedirectHelpers;
use speedyspec_admin::text::TextHelpers;
use speedyspec_admin_contracts::{AdminContext, AdminError};
use speedyspec_admin_contracts::{
    AdminPage, AnswerBuilders, BulkActions, ClassicAdmin, ClassicEnvironment, DieCapture,
    PageRegistry, WriteScope,
};
use speedyspec_admin_shell::{ShellFailure, ShellHooks};
use speedyspec_operation_contracts::{Identity, Value};
use speedyspec_wp_comments_contracts::{CommentTemplates, CommentWrites, Comments};
use speedyspec_wp_dashboard_contracts::{CommunityEvents, DashboardSetup, Feeds, HappyChecks};
use speedyspec_wp_links_contracts::{BookmarkWrites, Bookmarks};
use speedyspec_wp_list_tables_contracts::ListTables;
use speedyspec_wp_media_contracts::{AttachmentWrites, Uploads};
use speedyspec_wp_meta_contracts::Metadata;
use speedyspec_wp_options_contracts::Options;
use speedyspec_wp_posts_contracts::{PostEditing, PostLocks, PostQuery, PostWrites, Posts};
use speedyspec_wp_taxonomy_contracts::{Taxonomies, TermWrites, Terms};
use speedyspec_wp_users_contracts::{Avatars, Nonces, UserProfiles, Users};

/// One argument of a hook a content route fires through [`ContentHelpers`]: a value, or a WordPress object the PHP
/// side loads (`get_post()`, `get_comment()`, `get_term()`, `get_taxonomy()`, `get_post_type_object()`,
/// `get_current_screen()`) and passes in its place.
#[derive(Clone, Debug, PartialEq)]
pub enum HookArg {
    Value(Value),
    Post(u64),
    Comment(u64),
    Term(u64),
    Taxonomy(String),
    PostType(String),
    CurrentScreen,
}

/// What a content route reads of a registered post type (`get_post_type_object()`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PostTypeInfo {
    pub name: String,
    /// `$labels->name`.
    pub label: String,
    /// `$labels->singular_name`.
    pub singular_name: String,
    /// `$labels->view_item`.
    pub view_item: String,
    pub public: bool,
    pub show_ui: bool,
    pub hierarchical: bool,
    /// `$cap`: each meta or primitive capability's name for this type (`edit_post` => `edit_page`, ...).
    pub caps: BTreeMap<String, String>,
    /// `get_all_post_type_supports()`'s features, in order.
    pub supports: Vec<String>,
}

/// One entry of `$_FILES` (an upload's name and error code), as `media/upload` reads it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct UploadedFile {
    /// `$_FILES[ $field ]['name']`.
    pub name: String,
    /// `$_FILES[ $field ]['error']`: `UPLOAD_ERR_OK` (0), or the error PHP met.
    pub error: i64,
}

/// The WordPress helpers the content routes still call in PHP. Each area task adds the methods it uses.
///
/// Only [`TextHelpers`] is a supertrait: `RedirectHelpers` names `admin_url` and `validate_redirect` with other
/// arities, so a redirect target goes through [`TextRedirects`].
pub trait ContentHelpers: TextHelpers {
    /// `apply_filters( $hook, ...$args )`, each [`HookArg`] loaded in order. A callback that throws or dies fails
    /// the call.
    fn apply_filters_with(&self, hook: &str, args: &[HookArg]) -> Result<Value, ShellFailure>;
    /// `do_action( $hook, ...$args )`, each [`HookArg`] loaded in order.
    fn do_action_with(&self, hook: &str, args: &[HookArg]) -> Result<(), ShellFailure>;
    /// `__( $text )`.
    fn translate(&self, text: &str) -> String;
    /// `_x( $text, $context )`.
    fn translate_with_context(&self, text: &str, context: &str) -> String;
    /// `add_query_arg( $args, $url )`: `args` as given (the caller encodes them, as `rawurlencode_deep()` does).
    fn add_query_arg(&self, args: &[(String, String)], url: &str) -> String;
    /// `remove_query_arg( $keys, $url )`.
    fn remove_query_arg(&self, keys: &[&str], url: &str) -> String;
    /// `get_current_user_id()`.
    fn current_user_id(&self) -> u64;
    /// `get_post_type_object( $name )`, `None` when it is not registered.
    fn post_type(&self, name: &str) -> Option<PostTypeInfo>;
    /// `get_post_types( array(), 'objects' )`, in registration order.
    fn post_types(&self) -> Vec<PostTypeInfo>;
    /// `get_post_status_object( $status )` as a boolean: whether the status is registered.
    fn post_status_exists(&self, status: &str) -> bool;
    /// `mysql2date( $format, $date, $translate )`.
    fn mysql2date(&self, format: &str, date: &str, translate: bool) -> String;
    /// `wp_html_excerpt( $text, $length, $more )`.
    fn html_excerpt(&self, text: &str, length: usize, more: &str) -> String;
    /// `get_edit_post_link( $id, $context )`, `None` where WordPress returns `null`.
    fn edit_post_link(&self, post_id: u64, context: &str) -> Option<String>;
    /// `esc_html( $text )`.
    fn esc_html(&self, text: &str) -> String;
    /// `esc_url_raw( $url )`.
    fn esc_url_raw(&self, url: &str) -> String;
    /// `wp_kses_post( $html )`.
    fn kses_post(&self, html: &str) -> String;
    /// `sanitize_key( $key )`.
    fn sanitize_key(&self, key: &str) -> String;
    /// `$_FILES[ $field ]` (`media/upload` alone keeps the multipart `$_FILES`), `None` when it is not set.
    fn uploaded_file(&self, field: &str) -> Option<UploadedFile>;
    /// `_n( $single, $plural, $number )`.
    fn translate_plural(&self, single: &str, plural: &str, n: u64) -> String;
    /// `_nx( $single, $plural, $number, $context )`, as `translate_nooped_plural()` translates an `_nx_noop()`.
    fn translate_plural_with_context(
        &self,
        single: &str,
        plural: &str,
        n: u64,
        context: &str,
    ) -> String;
    /// `number_format_i18n( $number )`.
    fn number_format_i18n(&self, n: u64) -> String;
    /// `esc_url( $url )`.
    fn esc_url(&self, url: &str) -> String;
    /// `sanitize_title( $title )`.
    fn sanitize_title(&self, title: &str) -> String;
    /// `current_time( 'mysql', true )`.
    fn current_time_mysql_gmt(&self) -> String;
    /// `_draft_or_post_title( $post_id )`: the title, escaped, or "(no title)".
    fn draft_or_post_title(&self, post_id: u64) -> String;
    /// `get_the_permalink( $post_id )`, `""` where WordPress answers `false`.
    fn permalink(&self, post_id: u64) -> String;
    /// `wp_create_nonce( $action )`.
    fn create_nonce(&self, action: &str) -> String;
    /// `wp_is_internal_link( $url )`.
    fn is_internal_link(&self, url: &str) -> bool;
    /// `post_password_required( $post_id )`.
    fn post_password_required(&self, post_id: u64) -> bool;
    /// `_wp_admin_hook_has_other_callbacks( $hook )` (no core callbacks named): whether anything is hooked.
    fn hook_has_other_callbacks(&self, hook: &str) -> bool;
    /// `EMPTY_TRASH_DAYS`, 0 when the trash is off.
    fn empty_trash_days(&self) -> u64;
    /// `wp_admin_quicktags_settings( $id, $buttons )`: the settings of a Quicktags editor.
    fn quicktags_settings(&self, id: &str, buttons: &str) -> Value;
    /// `get_user_option( $name )`, `None` where WordPress answers `false`.
    fn user_option(&self, name: &str) -> Option<String>;
    /// `_wp_admin_comment_in_dashboard( $build )` generalised: `build` runs in the classic screen `screen_id`
    /// (`wp_admin_enter_screen()`, so `current_screen` fires), what it prints is discarded, and the screen and the
    /// request are restored after. A screen that cannot be entered (a `current_screen` callback failed) runs `build`
    /// without it, as the reference.
    fn enter_screen(
        &self,
        screen_id: &str,
        build: &mut dyn FnMut() -> Result<Value, AdminError>,
    ) -> Result<Value, AdminError>;
    /// `_wp_admin_dashboard_recent_posts()`'s loop: `$query = new WP_Query( $args )`; when `! $query->have_posts()`
    /// (`loop_no_results` fires) nothing more, `[]`. Otherwise `started()`, before the first `the_post()` (where the
    /// reference reads the site's day); then, while `$query->have_posts()`, `$query->the_post()` (`loop_start` before
    /// the first, `the_post` each time; the row's post becomes `$GLOBALS['post']` and the other postdata globals) and
    /// `row( get_the_ID() )`, its value kept; the last `have_posts()` fires `loop_end`; then `wp_reset_postdata()`.
    /// Inside `row`, the post template tags (`post_title`, `draft_or_post_title`, `permalink`, `edit_post_link`,
    /// `post_date`, `post_time`, `post_timestamp`, `post_excerpt`) called with the row's id read the loop's own post,
    /// `$GLOBALS['post']`, as the reference calls them with no argument: what `the_posts` or a `the_post` callback
    /// changed shows. The globals are put back even when `started` or `row` fails, whose error is answered. A loop step
    /// that dies or throws ends the loop (the globals put back) and is kept for `take_failure`; the rows built so far
    /// are answered.
    fn post_loop(
        &self,
        args: &Value,
        started: &mut dyn FnMut() -> Result<(), AdminError>,
        row: &mut dyn FnMut(u64) -> Result<Value, AdminError>,
    ) -> Result<Vec<Value>, AdminError>;
    /// `wp_admin_dashboard_comment_row()`'s bracket: `build` runs with the comment `comment_id` (a clone) as
    /// `$GLOBALS['comment']`, and the value it had before is put back after, whatever `build` returns and whatever it
    /// left there.
    fn with_global_comment(
        &self,
        comment_id: u64,
        build: &mut dyn FnMut() -> Result<Value, AdminError>,
    ) -> Result<Value, AdminError>;
    /// `_wp_admin_dashboard_comment_actions_html( $comment )`: the row actions of the Recent Comments row, HTML, as
    /// `_wp_dashboard_recent_comments_row()` prints them after `comment_row_actions`; `None` when it failed.
    fn dashboard_comment_actions_html(&self, comment_id: u64) -> Option<String>;
    /// `wp_admin_maybe_define_admin_context()` for this request: `WP_ADMIN`, then `WP_NETWORK_ADMIN` when
    /// `raw_context` (the request's raw `context`: the form body's, else the query's) is `network` on a multisite,
    /// `WP_USER_ADMIN` for `user`, else `WP_BLOG_ADMIN`. Nothing when `WP_ADMIN` is already defined, and a constant
    /// already defined is left alone.
    fn define_admin_context(&self, raw_context: Option<&str>);
    /// `_wp_admin_page_capability( $page )`: what the page's `capability_callback` answers for its capability, else
    /// its capability.
    fn page_capability(&self, page: &AdminPage) -> String;
    /// `get_post_type_object( $post_type )->cap->$cap`, `None` when the type or the capability is not there.
    fn post_type_cap(&self, post_type: &str, cap: &str) -> Option<String>;
    /// `network_admin_url()`.
    fn network_admin_url(&self) -> String;
    /// `user_admin_url()`.
    fn user_admin_url(&self) -> String;
    /// `get_user_option( $name )` for the current user, as PHP gives it (an array a map, `false` as
    /// `Value::Bool(false)` where WordPress answers `false`).
    fn get_user_option(&self, name: &str) -> Value;
    /// `wp_timezone()->getName()`: the site's time zone, an identifier (`America/Chicago`) or an offset (`+05:45`).
    fn site_timezone(&self) -> String;
    /// `wp_date( $format, $timestamp, new DateTimeZone( $timezone ) )` (its `wp_date` filter inside): the timestamp
    /// formatted in that zone, in the site's locale.
    fn wp_date(&self, format: &str, timestamp: i64, timezone: &str) -> String;
    /// `get_user_locale()`.
    fn user_locale(&self) -> String;
    /// `get_transient( $key )` (its filters inside), `None` where WordPress answers `false`.
    fn get_transient(&self, key: &str) -> Option<Value>;
    /// `set_transient( $key, $value, $expiration )`, in seconds; whether it was set.
    fn set_transient(&self, key: &str, value: &Value, expiration: i64) -> bool;
    /// PHP's `strip_tags( $text )` (not `wp_strip_all_tags()`: nothing is trimmed, scripts keep their text).
    fn strip_tags(&self, text: &str) -> String;
    /// `sanitize_url( $url )` (its `clean_url` filter inside).
    fn sanitize_url(&self, url: &str) -> String;
    /// `update_user_option( $user, $name, $value )` (per site, not global); whether it was written.
    fn update_user_option(&self, user: u64, name: &str, value: &Value) -> bool;
    /// `isset( get_blogs_of_user( $user )[ get_current_blog_id() ] )`: whether the user belongs to the current site
    /// (a super admin may not).
    fn is_member_of_current_blog(&self, user: u64) -> bool;
    /// `$GLOBALS['post_ID'] = $post_id`, as `wp_dashboard_quick_press()` sets it.
    fn set_post_id_global(&self, post_id: i64);
    /// `get_default_comment_status( $post_type, $comment_type )` (its filter inside).
    fn default_comment_status(&self, post_type: &str, comment_type: &str) -> String;
    /// `use_block_editor_for_post_type( $post_type )` (its filter inside).
    fn use_block_editor_for_post_type(&self, post_type: &str) -> bool;
    /// `(string) get_the_time( $format, $post_id )` (its filters inside); `''` where it answers `false`.
    fn post_time(&self, post_id: u64, format: &str) -> String;
    /// `wp_trim_words( $text, $words )` (its filter inside, `&hellip;` as the more text).
    fn trim_words(&self, text: &str, words: i64) -> String;
    /// `get_the_title( $post_id )` (its `the_title` filter inside).
    fn post_title(&self, post_id: u64) -> String;
    /// `(string) get_the_date( $format, $post_id )` (its filters inside); `''` where it answers `false`.
    fn post_date(&self, post_id: u64, format: &str) -> String;
    /// `get_the_excerpt( $post_id )` (its filters inside); `''` when it is not a string.
    fn post_excerpt(&self, post_id: u64) -> String;
    /// `get_the_time( 'U', $post_id )` when it is an integer (`is_int()`); `None` when a filter made it anything else.
    fn post_timestamp(&self, post_id: u64) -> Option<i64>;
    /// `(string) get_the_author_meta( 'display_name', $user_id )` (its `get_the_author_display_name` filter inside).
    fn author_display_name(&self, user_id: u64) -> String;
    /// `(string) current_time( $format )`: the site's local time.
    fn current_time(&self, format: &str) -> String;
    /// `date_i18n( $format, $timestamp )`.
    fn date_i18n(&self, format: &str, timestamp: i64) -> String;
    /// `wp_admin_load_classic_menu()` for `context`: the classic menu built once per request (`_admin_menu`, then
    /// `admin_menu`), then `admin_init` once, inside its guard (a plugin's redirect and exit there ends the request
    /// with the `admin_init_redirect` answer). `Err` when a callback died or threw: the reference's exception ends the
    /// request. Gap (carried to the menu lane): phase 2's classic menu builds the site admin's menu only, so the
    /// network and user contexts get it too, with `admin_menu`, not `network_admin_menu`/`user_admin_menu` and their
    /// menus' access checks.
    fn load_classic_menu(&self, context: AdminContext) -> Result<(), ShellFailure>;
    /// `wp_parse_str( $query, $result )`: PHP's `parse_str()`, then the `wp_parse_str` filter; the result as PHP gives
    /// it (a map, nested keys as nested maps or lists). A filter that dies or throws makes it answer `{}`, the failure
    /// kept for `take_failure`.
    fn wp_parse_str(&self, query: &str) -> Value;
    /// `_wp_admin_hook_has_other_callbacks( $hook, $core )`: whether `hook` has a callback besides those `core` names
    /// (`function` or `Class::method`, as `_wp_admin_callback_name()` names them).
    fn has_other_callbacks(&self, hook: &str, core: &[&str]) -> bool;
    /// `_wp_admin_root_relative( admin_url( 'admin-ajax.php' ) )['url']`: the classic `ajaxurl`, as
    /// `wp_admin_capture_assets()` answers it.
    fn ajax_url(&self) -> String;
    /// `is_ssl()`.
    fn is_ssl(&self) -> bool;
    /// `number_format_i18n( $number, $decimals )` of a float (its filter inside): the locale's separators.
    fn number_format_decimals(&self, n: f64, decimals: u32) -> String;
    /// PHP's `number_format( $number, $decimals )`: `.` and `,`, whatever the locale.
    fn number_format(&self, n: f64, decimals: u32) -> String;
    /// `wp_get_theme()`: the active theme loaded and kept for [`ContentHelpers::theme_name`], so one object answers
    /// every read of it, as a reference function that calls it once does.
    fn load_theme(&self);
    /// The kept theme's name (loaded first when none is kept): `(string) $theme` (escaped) when `markup`, else
    /// `(string) $theme->display( 'Name', false )`.
    fn theme_name(&self, markup: bool) -> String;
    /// PHP's `sprintf( $format, ...$args )`, for a format a plugin may have filtered: PHP's conversions, widths,
    /// padding and precision. A `ValueError` or `ArgumentCountError` it throws is kept for `take_failure`, and the
    /// answer is then `''`.
    fn sprintf(&self, format: &str, args: &[Value]) -> String;
    /// `get_preferred_from_update_core()`'s properties (`response`, `current`, ...), `None` where it answers `false`.
    fn preferred_core_update(&self) -> Option<Value>;
    /// `get_space_allowed()` and `get_space_used()`, in megabytes; `None` when the site option
    /// `upload_space_check_disabled` is set (read first). Multisite only.
    fn space_quota(&self) -> Option<(f64, f64)>;
    /// `get_user_count()` and `get_blog_count()`. Multisite only.
    fn network_counts(&self) -> (u64, u64);
    /// `get_bloginfo( 'version', 'display' )`.
    fn wp_version(&self) -> String;
    /// `has_action( $hook, $callback )` read as PHP's truth (a callback at priority 0 is not).
    fn has_callback(&self, hook: &str, callback: &str) -> bool;
    /// `network_admin_url( $path )`.
    fn network_admin_url_to(&self, path: &str) -> String;
    /// `json_decode( $json, true )`: objects as maps, `null` for what is not JSON.
    fn json_decode(&self, json: &str) -> Value;
    /// `wp_is_block_theme()`.
    fn is_block_theme(&self) -> bool;
    /// `wp_customize_url()`: the Customizer's address, unescaped.
    fn customize_url(&self) -> String;
    /// The user's `user_email` (`wp_get_current_user()->user_email` for the current user); `''` when there is no
    /// such user.
    fn user_email(&self, user: u64) -> String;
    /// `human_time_diff( $from )` (to `time()`, its `human_time_diff` filter inside).
    fn human_time_diff(&self, from: i64) -> String;
    /// PHP's `time()`.
    fn now(&self) -> i64;
    /// `wp_get_wp_version()`: `$wp_version` as `version.php` sets it, unfiltered (not `get_bloginfo()`'s).
    fn wp_get_wp_version(&self) -> String;
    /// `_wp_admin_without_hide_if_js( $html )` once the HTML names `hide-if-js`: the elements with that class removed
    /// with their content, read with `WP_HTML_Processor` (which normalizes what it keeps); HTML it does not support
    /// is answered unchanged.
    fn without_hide_if_js(&self, html: &str) -> String;
    /// The first failure a helper met since the last call (its own answer was then empty or false): the route
    /// answers it instead of what it computed.
    fn take_failure(&self) -> Option<ShellFailure>;
}

/// The content helpers as `speedyspec_admin`'s redirect helpers, for `speedyspec_admin::redirect_target( url,
/// fallback, &TextRedirects( h ) )`: `admin_url()` is `admin_url( '' )`, `wp_validate_redirect( $url )` falls back
/// to `''`.
pub struct TextRedirects<'a>(pub &'a dyn ContentHelpers);

impl RedirectHelpers for TextRedirects<'_> {
    fn admin_url(&self) -> String {
        TextHelpers::admin_url(self.0, "")
    }

    fn validate_redirect(&self, url: &str) -> String {
        TextHelpers::validate_redirect(self.0, url, "")
    }
}

/// Everything a content route reads through, resolved for one request.
#[derive(Clone)]
pub struct ContentPorts {
    pub identity: Rc<dyn Identity>,
    /// Always bound: the admin API app requires a database.
    pub options: Rc<dyn Options>,
    /// The metadata API; always bound, as the options are.
    pub meta: Rc<dyn Metadata>,
    pub hooks: Rc<dyn ShellHooks>,
    pub helpers: Rc<dyn ContentHelpers>,
    /// `_wp_admin_rest_write()` and `_wp_admin_without_posted_body()`.
    pub write_scope: Rc<dyn WriteScope>,
    /// `_wp_admin_die_as_error()`.
    pub die_capture: Rc<dyn DieCapture>,
    /// The classic `handle_bulk_actions-{screen}` filter, run in its screen.
    pub bulk: Rc<dyn BulkActions>,
    /// The `wp_admin_{post,term,comment}_answer_builders` filters.
    pub answers: Rc<dyn AnswerBuilders>,
    pub pages: Rc<dyn PageRegistry>,
    pub classic: Rc<dyn ClassicEnvironment>,
    pub classic_admin: Rc<dyn ClassicAdmin>,
    pub multisite: bool,
    pub nonces: Option<Rc<dyn Nonces>>,
    pub profiles: Option<Rc<dyn UserProfiles>>,
    pub users: Option<Rc<dyn Users>>,
    pub avatars: Option<Rc<dyn Avatars>>,
    pub posts: Option<Rc<dyn Posts>>,
    pub post_writes: Option<Rc<dyn PostWrites>>,
    pub post_query: Option<Rc<dyn PostQuery>>,
    pub post_editing: Option<Rc<dyn PostEditing>>,
    pub post_locks: Option<Rc<dyn PostLocks>>,
    pub taxonomies: Option<Rc<dyn Taxonomies>>,
    /// `get_term()`, `get_ancestors()`, the term names search and `get_edit_term_link()` (terms).
    pub terms: Option<Rc<dyn Terms>>,
    /// `wp_insert_term()`, `wp_update_term()` and `wp_delete_term()` (terms).
    pub term_writes: Option<Rc<dyn TermWrites>>,
    pub list_tables: Option<Rc<dyn ListTables>>,
    /// `wp_delete_attachment()` and the attach `UPDATE` (media).
    pub attachments: Option<Rc<dyn AttachmentWrites>>,
    /// `media_handle_upload()` and the attachment readers (media).
    pub uploads: Option<Rc<dyn Uploads>>,
    /// `get_comment()`, `wp_get_comment_status()`, `wp_count_comments()` and the comment queries (comments).
    pub comments: Option<Rc<dyn Comments>>,
    /// `wp_set_comment_status()`, the trash and spam writes, `wp_update_comment()` and `wp_new_comment()` (comments).
    pub comment_writes: Option<Rc<dyn CommentWrites>>,
    /// The comment template functions the Dashboard row reads (comments).
    pub comment_templates: Option<Rc<dyn CommentTemplates>>,
    /// `get_bookmark()` and the link reads (links).
    pub bookmarks: Option<Rc<dyn Bookmarks>>,
    /// `wp_insert_link()` and `wp_delete_link()` (links).
    pub bookmark_writes: Option<Rc<dyn BookmarkWrites>>,
    /// `wp_dashboard_setup()` and the meta boxes (dashboard).
    pub dashboard: Option<Rc<dyn DashboardSetup>>,
    /// `WP_Community_Events` (community-events).
    pub community_events: Option<Rc<dyn CommunityEvents>>,
    /// `fetch_feed()` (feeds).
    pub feeds: Option<Rc<dyn Feeds>>,
    /// The browser and PHP checks (reported as `dashboard`).
    pub happy_checks: Option<Rc<dyn HappyChecks>>,
    // Each area adds its own ports here in its crate task (terms, comments, links, dashboard).
}

/// Builds the ports for one call (they are resolved per request: what is bound can change between requests).
pub type ContentPortsFactory = Rc<dyn Fn() -> ContentPorts>;

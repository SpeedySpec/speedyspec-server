//! The content routes' PHP edge: [`PhpContentHelpers`] (the WordPress helpers they still call, behind admin-content's
//! `ContentHelpers` port) and the [`ContentPorts`] the admin area builds per request ([`ports`], for
//! `AdminArea::content_ports`).
//!
//! The helpers stand on the shell's ([`PhpShellHelpers`]): the text helpers are its own, and every helper fails as
//! its do (a callback that dies or throws makes the helper answer empty, and the first failure is kept for
//! `take_failure`). The hooks a route fires with WordPress objects load each one in PHP (`get_post()`,
//! `get_comment()`, `get_term()`, `get_taxonomy()`, `get_post_type_object()`, `get_current_screen()`) and pass the
//! arguments in order.
//!
//! Patterns: Adapter ([`PhpContentHelpers`] behind `ContentHelpers`); Service Locator, optional (every area port
//! resolved with `optional_port`; unbound is `None`); Factory Method ([`ports`]).

use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::rc::Rc;

use speedyspec_admin::text::TextHelpers;
use speedyspec_admin_content::{ContentHelpers, ContentPorts, HookArg, PostTypeInfo, UploadedFile};
use speedyspec_admin_contracts::{
    AdminContext, AdminError, AdminPage, ClassicEnvironment, ScreenEntry,
};
use speedyspec_admin_shell::{ShellFailure, ShellHelpers};
use speedyspec_hooks::{Key, Value as Php};
use speedyspec_operation_contracts::{Identity, Value};
use speedyspec_wp_meta_contracts::Metadata;
use speedyspec_wp_options_contracts::Options;

use crate::AdminArea;
use crate::answers::PhpContentAnswerBuilders;
use crate::bulk_actions::PhpBulkActions;
use crate::classic::PhpClassicEnvironment;
use crate::classic::capture::{callback_name, hook_callbacks, ob_level, unwind_to};
use crate::classic_menu::ClassicMenu;
use crate::convert::{from_php, from_php_json, to_php};
use crate::die_capture::PhpDieCapture;
use crate::hosting::request_admin_origin;
use crate::people_form::run_intercepting;
use crate::php_array::{get, global_items, key_of_str, key_text, list};
use crate::shell::{PhpShellHelpers, PhpShellHooks, guarded};
use crate::wp::{constant, is_string, object_vars, php_int, prop, text_of, truthy};
use crate::write_scope::PhpWriteScope;

fn s(text: &str) -> Php {
    Php::Str(text.to_owned())
}

/// `_draft_or_post_title( $post_id )`, the admin's includes loaded first when a request has not loaded them.
const DRAFT_OR_POST_TITLE: &str =
    "$in = $GLOBALS['_ss_admin_form_hook']; unset( $GLOBALS['_ss_admin_form_hook'] );
if ( ! function_exists( '_draft_or_post_title' ) ) {
	require_once ABSPATH . 'wp-admin/includes/admin.php';
}
return _draft_or_post_title( $in );";

/// `_wp_admin_dashboard_comment_actions_html( $comment )`: `_wp_dashboard_recent_comments_row()` printed and its
/// `p.row-actions` content kept; `''` when the row has none, `null` without the comment.
const DASHBOARD_COMMENT_ACTIONS_HTML: &str =
    "$in = $GLOBALS['_ss_admin_form_hook']; unset( $GLOBALS['_ss_admin_form_hook'] );
if ( ! function_exists( '_wp_dashboard_recent_comments_row' ) ) {
	require_once ABSPATH . 'wp-admin/includes/admin.php';
	require_once ABSPATH . 'wp-admin/includes/dashboard.php';
}
$comment = get_comment( $in );
if ( ! $comment instanceof WP_Comment ) {
	return null;
}
$level = ob_get_level();
ob_start();
try {
	_wp_dashboard_recent_comments_row( $comment );
	$row = (string) ob_get_clean();
} finally {
	while ( ob_get_level() > $level ) {
		ob_end_clean();
	}
}
if ( preg_match( '#<p class=\"row-actions\">(.*?)</p>\\s*</div>\\s*</li>\\s*$#s', $row, $matches ) ) {
	return $matches[1];
}
return '';";

/// `wp_admin_dashboard_comment_row()`'s first lines: the previous `$GLOBALS['comment']` is answered, and the comment
/// the input names (a clone) takes its place.
const SET_GLOBAL_COMMENT: &str =
    "$in = $GLOBALS['_ss_admin_form_hook']; unset( $GLOBALS['_ss_admin_form_hook'] );
$previous = $GLOBALS['comment'] ?? null;
$comment  = get_comment( $in );
if ( $comment ) {
	$GLOBALS['comment'] = clone $comment;
}
return $previous;";

/// `_wp_admin_dashboard_recent_posts()`'s `new WP_Query( $args )` and first `have_posts()` (`loop_no_results` fires
/// when there is no post): `false` without posts; otherwise the query is kept, on a stack, for the steps below.
const POST_LOOP_START: &str =
    "$in = $GLOBALS['_ss_admin_form_hook']; unset( $GLOBALS['_ss_admin_form_hook'] );
$query = new WP_Query( $in );
if ( ! $query->have_posts() ) {
	return false;
}
$GLOBALS['_ss_admin_post_loops'][] = $query;
return true;";

/// One step of the kept loop: `have_posts()` (the last fires `loop_end`), then `the_post()` (`loop_start` before the
/// first, `the_post`, the postdata globals set) and `get_the_ID()`; `null` once there are no more posts.
const POST_LOOP_NEXT: &str = "unset( $GLOBALS['_ss_admin_form_hook'] );
$query = end( $GLOBALS['_ss_admin_post_loops'] );
if ( ! $query->have_posts() ) {
	return null;
}
$query->the_post();
return get_the_ID();";

/// The loop's end: the kept query dropped, then `wp_reset_postdata()` (the main query's post put back).
const POST_LOOP_END: &str = "unset( $GLOBALS['_ss_admin_form_hook'] );
array_pop( $GLOBALS['_ss_admin_post_loops'] );
if ( ! $GLOBALS['_ss_admin_post_loops'] ) {
	unset( $GLOBALS['_ss_admin_post_loops'] );
}
wp_reset_postdata();
return null;";

/// `wp_admin_dashboard_comment_row()`'s last line: `$GLOBALS['comment'] = $previous`, the input.
const RESTORE_GLOBAL_COMMENT: &str = "$GLOBALS['comment'] = $GLOBALS['_ss_admin_form_hook']; unset( $GLOBALS['_ss_admin_form_hook'] );
return null;";

/// `wp_admin_quicktags_settings( $editor_id, $buttons )`: the `qtInit` entry `_WP_Editors::editor_settings()`
/// makes for a plain-text editor, after `wp_editor_settings` and `quicktags_settings`; `[]` when Quicktags is off.
const QUICKTAGS_SETTINGS: &str =
    "$in = $GLOBALS['_ss_admin_form_hook']; unset( $GLOBALS['_ss_admin_form_hook'] );
list( $editor_id, $buttons ) = $in;
$settings = apply_filters(
	'wp_editor_settings',
	array(
		'tinymce'   => false,
		'quicktags' => array( 'buttons' => $buttons ),
	),
	$editor_id
);
$set = wp_parse_args(
	$settings,
	array(
		'_content_editor_dfw' => false,
		'quicktags'           => true,
	)
);
if ( ! $set['quicktags'] ) {
	return array();
}
$qt_init = array(
	'id'      => $editor_id,
	'buttons' => '',
);
if ( is_array( $set['quicktags'] ) ) {
	$qt_init = array_merge( $qt_init, $set['quicktags'] );
}
if ( empty( $qt_init['buttons'] ) ) {
	$qt_init['buttons'] = 'strong,em,link,block,del,ins,img,ul,ol,li,code,more,close';
}
if ( $set['_content_editor_dfw'] ) {
	$qt_init['buttons'] .= ',dfw';
}
$qt_init = apply_filters( 'quicktags_settings', $qt_init, $editor_id );
return is_array( $qt_init ) ? $qt_init : array();";

/// `wp_admin_maybe_define_admin_context()`'s definitions, the request's raw `context` as the input: nothing when
/// `WP_ADMIN` is defined; the network and user contexts only on a multisite (`_wp_admin_api_request_context()`); a
/// constant already defined left alone. The admin API request mark and the importer and Network Setup constants are
/// the worker's own business, not the dashboard's.
const DEFINE_ADMIN_CONTEXT: &str =
    "$in = $GLOBALS['_ss_admin_form_hook']; unset( $GLOBALS['_ss_admin_form_hook'] );
if ( defined( 'WP_ADMIN' ) ) {
	return null;
}
$context = is_string( $in ) && ( 'network' === $in || 'user' === $in ) ? $in : 'site';
if ( 'site' !== $context && ! is_multisite() ) {
	$context = 'site';
}
define( 'WP_ADMIN', true );
if ( ! defined( 'WP_NETWORK_ADMIN' ) ) {
	define( 'WP_NETWORK_ADMIN', 'network' === $context );
}
if ( ! defined( 'WP_USER_ADMIN' ) ) {
	define( 'WP_USER_ADMIN', 'user' === $context );
}
if ( ! WP_NETWORK_ADMIN && ! WP_USER_ADMIN && ! defined( 'WP_BLOG_ADMIN' ) ) {
	define( 'WP_BLOG_ADMIN', true );
}
return null;";

/// `wp_date( $format, $timestamp, new DateTimeZone( $timezone ) )`, the input `[ $format, $timestamp, $timezone ]`.
const WP_DATE: &str =
    "$in = $GLOBALS['_ss_admin_form_hook']; unset( $GLOBALS['_ss_admin_form_hook'] );
return (string) wp_date( $in[0], $in[1], new DateTimeZone( $in[2] ) );";

/// `wp_timezone()->getName()`.
const SITE_TIMEZONE: &str = "unset( $GLOBALS['_ss_admin_form_hook'] );
return wp_timezone()->getName();";

/// `_wp_admin_dashboard_quick_draft_post()`'s membership check, the user as the input: `isset( get_blogs_of_user(
/// $user )[ get_current_blog_id() ] )`.
const IS_MEMBER_OF_CURRENT_BLOG: &str =
    "$in = $GLOBALS['_ss_admin_form_hook']; unset( $GLOBALS['_ss_admin_form_hook'] );
$user_blogs = get_blogs_of_user( $in );
return isset( $user_blogs[ get_current_blog_id() ] );";

/// `wp_parse_str( $query, $result )` (its filter inside), the query as the input; the parsed array.
const WP_PARSE_STR: &str =
    "$in = $GLOBALS['_ss_admin_form_hook']; unset( $GLOBALS['_ss_admin_form_hook'] );
$result = array();
wp_parse_str( (string) $in, $result );
return $result;";

/// The kept theme's name, the input `[ $markup, $theme ]`: `(string) $theme` (its escaped name) with markup, else
/// `$theme->display( 'Name', false )`.
const THEME_NAME: &str =
    "$in = $GLOBALS['_ss_admin_form_hook']; unset( $GLOBALS['_ss_admin_form_hook'] );
list( $markup, $theme ) = $in;
return $markup ? (string) $theme : (string) $theme->display( 'Name', false );";

/// `wp_get_theme()`.
const LOAD_THEME: &str = "unset( $GLOBALS['_ss_admin_form_hook'] );
return wp_get_theme();";

/// `sprintf( $format, ...$args )`, the input `[ $format, ...$args ]`.
const SPRINTF: &str =
    "$in = $GLOBALS['_ss_admin_form_hook']; unset( $GLOBALS['_ss_admin_form_hook'] );
return sprintf( ...array_values( $in ) );";

/// `get_preferred_from_update_core()` (`wp-admin/includes/update.php` loaded first when a request has not loaded
/// it): its properties, `null` for `false`.
const PREFERRED_CORE_UPDATE: &str = "unset( $GLOBALS['_ss_admin_form_hook'] );
if ( ! function_exists( 'get_preferred_from_update_core' ) ) {
	require_once ABSPATH . 'wp-admin/includes/update.php';
}
$cur = get_preferred_from_update_core();
return is_object( $cur ) ? get_object_vars( $cur ) : null;";

/// `_wp_admin_dashboard_quota()`'s reads after its capability check: `null` when the site option
/// `upload_space_check_disabled` is set, else `[ get_space_allowed(), get_space_used() ]`.
const SPACE_QUOTA: &str = "unset( $GLOBALS['_ss_admin_form_hook'] );
if ( get_site_option( 'upload_space_check_disabled' ) ) {
	return null;
}
return array( get_space_allowed(), get_space_used() );";

/// `[ get_user_count(), get_blog_count() ]`.
const NETWORK_COUNTS: &str = "unset( $GLOBALS['_ss_admin_form_hook'] );
return array( (int) get_user_count(), (int) get_blog_count() );";

/// `$GLOBALS['post_ID'] = (int) $post_id`, the id as the input.
const SET_POST_ID_GLOBAL: &str =
    "$GLOBALS['post_ID'] = (int) $GLOBALS['_ss_admin_form_hook']; unset( $GLOBALS['_ss_admin_form_hook'] );
return null;";

/// The user's `user_email`, the id as the input: `wp_get_current_user()`'s for the current user, else
/// `get_userdata()`'s; `''` when there is no such user.
const USER_EMAIL: &str =
    "$in = (int) $GLOBALS['_ss_admin_form_hook']; unset( $GLOBALS['_ss_admin_form_hook'] );
$user = get_current_user_id() === $in ? wp_get_current_user() : get_userdata( $in );
return $user ? (string) $user->user_email : '';";

/// `_wp_admin_without_hide_if_js( $html )` (`wp-includes/admin/screen-meta-boxes.php`), the HTML as the input: the
/// elements with the `hide-if-js` class removed with their content, read with `WP_HTML_Processor`; HTML it does not
/// support answered unchanged.
const WITHOUT_HIDE_IF_JS: &str =
    "$html = (string) $GLOBALS['_ss_admin_form_hook']; unset( $GLOBALS['_ss_admin_form_hook'] );
if ( ! str_contains( $html, 'hide-if-js' ) ) {
	return $html;
}
$processor = WP_HTML_Processor::create_fragment( $html );
if ( null === $processor ) {
	return $html;
}
$output = '';
while ( $processor->next_token() ) {
	if ( '#tag' !== $processor->get_token_type() || $processor->is_tag_closer() || true !== $processor->has_class( 'hide-if-js' ) ) {
		$output .= $processor->serialize_token();
		continue;
	}
	if ( true !== $processor->expects_closer() ) {
		continue;
	}
	$depth = $processor->get_current_depth();
	$tag   = $processor->get_tag();
	while ( $processor->next_token() ) {
		if ( $processor->get_current_depth() >= $depth ) {
			continue;
		}
		if ( ! ( '#tag' === $processor->get_token_type() && $processor->is_tag_closer() && $tag === $processor->get_tag() ) ) {
			$output .= $processor->serialize_token();
		}
		break;
	}
}
return null === $processor->get_last_error() ? $output : $html;";

/// The WordPress helpers the content routes call, in PHP, over the shell's helpers (whose failure they share).
pub struct PhpContentHelpers {
    shell: PhpShellHelpers,
    /// The classic screens `enter_screen` enters; none, and the build runs without a screen.
    classic: Option<Rc<dyn ClassicEnvironment>>,
    /// The request's classic menu `load_classic_menu` builds; none, and there is no menu to build.
    menu: Option<ClassicMenu>,
    /// The `WP_Theme` `load_theme` kept, which `theme_name` reads.
    theme: RefCell<Option<Php>>,
    /// The post of the `post_loop` row being built (`get_the_ID()`), which the post tags read as the loop's global
    /// post; none outside a row.
    loop_post: Cell<Option<u64>>,
}

impl PhpContentHelpers {
    /// The content helpers over `shell` (the text helpers are its own).
    pub fn new(shell: PhpShellHelpers) -> Self {
        PhpContentHelpers {
            shell,
            classic: None,
            menu: None,
            theme: RefCell::new(None),
            loop_post: Cell::new(None),
        }
    }

    /// The helpers, building the request's classic menu through `menu` (the one the router's menu shares).
    pub(crate) fn with_menu(mut self, menu: ClassicMenu) -> Self {
        self.menu = Some(menu);
        self
    }

    /// The helpers, entering classic screens through `classic`.
    pub fn with_classic(mut self, classic: Rc<dyn ClassicEnvironment>) -> Self {
        self.classic = Some(classic);
        self
    }

    /// `code` run with `input` (see `run_intercepting`); a failure kept as the helpers keep theirs.
    fn code(&self, name: &str, input: Php, code: &str) -> Option<Php> {
        match run_intercepting(name, input, code, true) {
            Ok(value) => Some(value),
            Err(failure) => {
                self.shell.keep_failure(failure);
                None
            }
        }
    }

    /// `name( $hook, ...$args )`, each [`HookArg`] loaded in order; a load or a callback that fails fails the call.
    fn fire(&self, name: &str, hook: &str, args: &[HookArg]) -> Result<Php, ShellFailure> {
        let mut all = vec![s(hook)];
        for arg in args {
            all.push(load(arg)?);
        }
        guarded(name, &all)
    }

    /// `get_post_type_object( $name )`'s fields, read from the object `object` (`None` for anything else).
    fn post_type_info(&self, object: &Php) -> Option<PostTypeInfo> {
        if !matches!(&*object.read(), Php::Opaque(_)) {
            return None;
        }
        let vars = object_vars(object).ok()?;
        let name = text_of(&prop(&vars, "name"));
        let labels = object_vars(&prop(&vars, "labels")).unwrap_or_default();
        let caps = object_vars(&prop(&vars, "cap"))
            .unwrap_or_default()
            .iter()
            .map(|(k, v)| (key_text(k), text_of(v)))
            .collect::<BTreeMap<_, _>>();
        let supports = match self
            .shell
            .run("get_all_post_type_supports", &[s(&name)])
            .map(|v| v.read().into_owned())
        {
            Some(Php::Array(items)) => items.iter().map(|(k, _)| key_text(k)).collect(),
            _ => Vec::new(),
        };
        Some(PostTypeInfo {
            label: text_of(&prop(&labels, "name")),
            singular_name: text_of(&prop(&labels, "singular_name")),
            view_item: text_of(&prop(&labels, "view_item")),
            public: truthy(&prop(&vars, "public")),
            show_ui: truthy(&prop(&vars, "show_ui")),
            hierarchical: truthy(&prop(&vars, "hierarchical")),
            caps,
            supports,
            name,
        })
    }
}

/// One hook argument as PHP passes it: the value, or the WordPress object loaded for it.
fn load(arg: &HookArg) -> Result<Php, ShellFailure> {
    match arg {
        HookArg::Value(value) => Ok(to_php(value)),
        HookArg::Post(id) => guarded("get_post", &[Php::Int(id_arg(*id))]),
        HookArg::Comment(id) => guarded("get_comment", &[Php::Int(id_arg(*id))]),
        HookArg::Term(id) => guarded("get_term", &[Php::Int(id_arg(*id))]),
        HookArg::Taxonomy(name) => guarded("get_taxonomy", &[s(name)]),
        HookArg::PostType(name) => guarded("get_post_type_object", &[s(name)]),
        HookArg::CurrentScreen => guarded("get_current_screen", &[]),
    }
}

/// An id as PHP's integer (ids beyond `PHP_INT_MAX` do not exist).
fn id_arg(id: u64) -> i64 {
    i64::try_from(id).unwrap_or(i64::MAX)
}

impl PhpContentHelpers {
    /// A post tag's post argument: in a `post_loop` row, for the row's post, the tag's own default (`none`), so it
    /// reads the loop's global post as the reference's argument-less call does; otherwise the post id.
    fn post_arg(&self, post_id: u64, none: Php) -> Php {
        if self.loop_post.get() == Some(post_id) {
            none
        } else {
            Php::Int(id_arg(post_id))
        }
    }
}

impl TextHelpers for PhpContentHelpers {
    fn kses_inline(&self, html: &str) -> String {
        self.shell.kses_inline(html)
    }

    fn strip_all_tags(&self, text: &str) -> String {
        self.shell.strip_all_tags(text)
    }

    fn entity_decode(&self, text: &str) -> String {
        self.shell.entity_decode(text)
    }

    fn admin_url(&self, path: &str) -> String {
        TextHelpers::admin_url(&self.shell, path)
    }

    fn validate_redirect(&self, url: &str, fallback: &str) -> String {
        TextHelpers::validate_redirect(&self.shell, url, fallback)
    }
}

impl ContentHelpers for PhpContentHelpers {
    fn apply_filters_with(&self, hook: &str, args: &[HookArg]) -> Result<Value, ShellFailure> {
        self.fire("apply_filters", hook, args)
            .map(|value| from_php(&value))
    }

    fn do_action_with(&self, hook: &str, args: &[HookArg]) -> Result<(), ShellFailure> {
        self.fire("do_action", hook, args).map(drop)
    }

    fn translate(&self, text: &str) -> String {
        ShellHelpers::translate(&self.shell, text)
    }

    fn translate_with_context(&self, text: &str, context: &str) -> String {
        crate::wp::call("_x", &[s(text), s(context)])
            .map(|v| text_of(&v))
            .unwrap_or_else(|_| text.to_owned())
    }

    fn add_query_arg(&self, args: &[(String, String)], url: &str) -> String {
        let args = Php::Array(
            args.iter()
                .map(|(key, value)| (key_of_str(key), s(value)))
                .collect(),
        );
        self.shell.text("add_query_arg", &[args, s(url)])
    }

    fn remove_query_arg(&self, keys: &[&str], url: &str) -> String {
        ShellHelpers::remove_query_args(&self.shell, keys, url)
    }

    fn current_user_id(&self) -> u64 {
        self.shell
            .run("get_current_user_id", &[])
            .map_or(0, |id| u64::try_from(php_int(&id)).unwrap_or(0))
    }

    fn post_type(&self, name: &str) -> Option<PostTypeInfo> {
        let object = self.shell.run("get_post_type_object", &[s(name)])?;
        self.post_type_info(&object)
    }

    fn post_types(&self) -> Vec<PostTypeInfo> {
        let objects = self
            .shell
            .run("get_post_types", &[Php::Array(Vec::new()), s("objects")]);
        match objects.map(|v| v.read().into_owned()) {
            Some(Php::Array(items)) => items
                .iter()
                .filter_map(|(_, object)| self.post_type_info(object))
                .collect(),
            _ => Vec::new(),
        }
    }

    fn post_status_exists(&self, status: &str) -> bool {
        self.shell.yes("get_post_status_object", &[s(status)])
    }

    fn mysql2date(&self, format: &str, date: &str, translate: bool) -> String {
        self.shell
            .text("mysql2date", &[s(format), s(date), Php::Bool(translate)])
    }

    fn html_excerpt(&self, text: &str, length: usize, more: &str) -> String {
        let length = i64::try_from(length).unwrap_or(i64::MAX);
        self.shell
            .text("wp_html_excerpt", &[s(text), Php::Int(length), s(more)])
    }

    fn edit_post_link(&self, post_id: u64, context: &str) -> Option<String> {
        let link = self.shell.run(
            "get_edit_post_link",
            &[self.post_arg(post_id, Php::Int(0)), s(context)],
        )?;
        match &*link.read() {
            Php::Str(link) if !link.is_empty() => Some(link.clone()),
            _ => None,
        }
    }

    fn esc_html(&self, text: &str) -> String {
        self.shell.text("esc_html", &[s(text)])
    }

    fn esc_url_raw(&self, url: &str) -> String {
        self.shell.text("esc_url_raw", &[s(url)])
    }

    fn kses_post(&self, html: &str) -> String {
        self.shell.text("wp_kses_post", &[s(html)])
    }

    fn sanitize_key(&self, key: &str) -> String {
        self.shell.text("sanitize_key", &[s(key)])
    }

    fn uploaded_file(&self, field: &str) -> Option<UploadedFile> {
        let files = global_items("_FILES");
        // `empty( $files[ $field ] )`: an empty entry is no file.
        let Some(Php::Array(file)) = get(&files, &key_of_str(field)) else {
            return None;
        };
        if file.is_empty() {
            return None;
        }
        Some(UploadedFile {
            // `is_string( $files[ $field ]['name'] ) ? ... : ''`: a multi-file field's array of names is none.
            name: get(file, &key_of_str("name"))
                .filter(|name| is_string(name))
                .map(text_of)
                .unwrap_or_default(),
            error: get(file, &key_of_str("error")).map_or(0, php_int),
        })
    }

    fn translate_plural(&self, single: &str, plural: &str, n: u64) -> String {
        crate::wp::call("_n", &[s(single), s(plural), Php::Int(id_arg(n))])
            .map(|v| text_of(&v))
            .unwrap_or_else(|_| if n == 1 { single } else { plural }.to_owned())
    }

    fn translate_plural_with_context(
        &self,
        single: &str,
        plural: &str,
        n: u64,
        context: &str,
    ) -> String {
        crate::wp::call(
            "_nx",
            &[s(single), s(plural), Php::Int(id_arg(n)), s(context)],
        )
        .map(|v| text_of(&v))
        .unwrap_or_else(|_| if n == 1 { single } else { plural }.to_owned())
    }

    fn number_format_i18n(&self, n: u64) -> String {
        self.shell
            .text("number_format_i18n", &[Php::Int(id_arg(n))])
    }

    fn esc_url(&self, url: &str) -> String {
        self.shell.text("esc_url", &[s(url)])
    }

    fn sanitize_title(&self, title: &str) -> String {
        self.shell.text("sanitize_title", &[s(title)])
    }

    fn current_time_mysql_gmt(&self) -> String {
        self.shell
            .text("current_time", &[s("mysql"), Php::Bool(true)])
    }

    fn draft_or_post_title(&self, post_id: u64) -> String {
        self.code(
            "draft-or-post-title",
            self.post_arg(post_id, Php::Int(0)),
            DRAFT_OR_POST_TITLE,
        )
        .map(|v| text_of(&v))
        .unwrap_or_default()
    }

    fn permalink(&self, post_id: u64) -> String {
        match self
            .shell
            .run("get_the_permalink", &[self.post_arg(post_id, Php::Int(0))])
            .map(|v| v.read().into_owned())
        {
            Some(Php::Str(link)) => link,
            _ => String::new(),
        }
    }

    fn create_nonce(&self, action: &str) -> String {
        self.shell.text("wp_create_nonce", &[s(action)])
    }

    fn is_internal_link(&self, url: &str) -> bool {
        self.shell.yes("wp_is_internal_link", &[s(url)])
    }

    fn post_password_required(&self, post_id: u64) -> bool {
        self.shell
            .yes("post_password_required", &[Php::Int(id_arg(post_id))])
    }

    fn hook_has_other_callbacks(&self, hook: &str) -> bool {
        // `_wp_admin_hook_has_other_callbacks( $hook )` with no core callbacks named: any callback counts, which is
        // `has_filter( $hook )`.
        self.shell.yes("has_filter", &[s(hook)])
    }

    fn empty_trash_days(&self) -> u64 {
        // WordPress defines it in wp_functionality_constants(), 30 unless wp-config.php sets it.
        match constant("EMPTY_TRASH_DAYS") {
            Some(days) => days
                .trim()
                .parse::<i64>()
                .map_or(0, |d| u64::try_from(d).unwrap_or(0)),
            None => 30,
        }
    }

    fn quicktags_settings(&self, id: &str, buttons: &str) -> Value {
        self.code(
            "quicktags-settings",
            list(vec![s(id), s(buttons)]),
            QUICKTAGS_SETTINGS,
        )
        .map_or(Value::List(Vec::new()), |v| from_php(&v))
    }

    fn user_option(&self, name: &str) -> Option<String> {
        let value = self.shell.run("get_user_option", &[s(name)])?;
        match &*value.read() {
            Php::Bool(false) => None,
            other => Some(text_of(other)),
        }
    }

    fn enter_screen(
        &self,
        screen_id: &str,
        build: &mut dyn FnMut() -> Result<Value, AdminError>,
    ) -> Result<Value, AdminError> {
        let entry = ScreenEntry {
            screen_id: screen_id.to_owned(),
            query: BTreeMap::new(),
            pagenow: None,
            hook_suffix: None,
            plugin_page: None,
            title: None,
            parent_file: None,
            submenu_file: None,
            typenow: None,
            page_hook: None,
        };
        // A screen that cannot be entered (a current_screen callback failed: everything is restored already) leaves
        // the build to run without it, as `_wp_admin_comment_in_dashboard()`.
        let scope = self
            .classic
            .as_ref()
            .and_then(|classic| classic.enter_screen(&entry, None).ok());
        // What the build's filters print would corrupt the answer: it is discarded.
        let level = ob_level().filter(|_| crate::wp::call("ob_start", &[]).is_ok());
        let built = build();
        if let Some(level) = level {
            unwind_to(level);
        }
        drop(scope);
        built
    }

    fn with_global_comment(
        &self,
        comment_id: u64,
        build: &mut dyn FnMut() -> Result<Value, AdminError>,
    ) -> Result<Value, AdminError> {
        // A set that failed (kept for the answer) changed nothing, so there is nothing to put back.
        let previous = self.code(
            "global-comment-set",
            Php::Int(id_arg(comment_id)),
            SET_GLOBAL_COMMENT,
        );
        let built = build();
        if let Some(previous) = previous {
            self.code("global-comment-restore", previous, RESTORE_GLOBAL_COMMENT);
        }
        built
    }

    fn post_loop(
        &self,
        args: &Value,
        started: &mut dyn FnMut() -> Result<(), AdminError>,
        row: &mut dyn FnMut(u64) -> Result<Value, AdminError>,
    ) -> Result<Vec<Value>, AdminError> {
        // A query that failed (kept for the answer) or found nothing kept no loop: nothing to put back.
        let has_posts = self.code("post-loop-start", to_php(args), POST_LOOP_START);
        if !has_posts.is_some_and(|has_posts| truthy(&has_posts)) {
            return Ok(Vec::new());
        }
        let mut rows = Vec::new();
        let mut failed = started().err();
        let previous = self.loop_post.get();
        while failed.is_none() {
            // A step that died or threw (kept for the answer) ends the loop, as its exception would.
            let Some(id) = self.code("post-loop-next", Php::Null, POST_LOOP_NEXT) else {
                break;
            };
            let id = match &*id.read() {
                Php::Null => break,
                Php::Int(id) => u64::try_from(*id).unwrap_or(0),
                // `get_the_ID()`'s `false`: no global post.
                _ => 0,
            };
            self.loop_post.set(Some(id));
            match row(id) {
                Ok(value) => rows.push(value),
                Err(error) => failed = Some(error),
            }
        }
        self.loop_post.set(previous);
        self.code("post-loop-end", Php::Null, POST_LOOP_END);
        match failed {
            Some(error) => Err(error),
            None => Ok(rows),
        }
    }

    fn dashboard_comment_actions_html(&self, comment_id: u64) -> Option<String> {
        let html = self.code(
            "dashboard-comment-actions",
            Php::Int(id_arg(comment_id)),
            DASHBOARD_COMMENT_ACTIONS_HTML,
        )?;
        match &*html.read() {
            Php::Null => None,
            other => Some(text_of(other)),
        }
    }

    fn define_admin_context(&self, raw_context: Option<&str>) {
        let input = raw_context.map_or(Php::Null, s);
        self.code("define-admin-context", input, DEFINE_ADMIN_CONTEXT);
    }

    fn page_capability(&self, page: &AdminPage) -> String {
        match &page.capability_filter {
            Some(filter) => filter.capability(&page.capability),
            None => page.capability.clone(),
        }
    }

    fn post_type_cap(&self, post_type: &str, cap: &str) -> Option<String> {
        self.post_type(post_type)?.caps.get(cap).cloned()
    }

    fn network_admin_url(&self) -> String {
        self.shell.text("network_admin_url", &[])
    }

    fn user_admin_url(&self) -> String {
        self.shell.text("user_admin_url", &[])
    }

    fn get_user_option(&self, name: &str) -> Value {
        self.shell
            .run("get_user_option", &[s(name)])
            .map_or(Value::Bool(false), |value| from_php(&value))
    }

    fn site_timezone(&self) -> String {
        self.code("site-timezone", Php::Null, SITE_TIMEZONE)
            .map(|name| text_of(&name))
            .unwrap_or_default()
    }

    fn wp_date(&self, format: &str, timestamp: i64, timezone: &str) -> String {
        self.code(
            "wp-date",
            list(vec![s(format), Php::Int(timestamp), s(timezone)]),
            WP_DATE,
        )
        .map(|date| text_of(&date))
        .unwrap_or_default()
    }

    fn user_locale(&self) -> String {
        self.shell.text("get_user_locale", &[])
    }

    fn get_transient(&self, key: &str) -> Option<Value> {
        let value = self.shell.run("get_transient", &[s(key)])?;
        if matches!(&*value.read(), Php::Bool(false)) {
            return None;
        }
        // As WordPress answers it (`json_encode()`): a feed's empty `items` stays `[]`.
        Some(from_php_json(&value))
    }

    fn set_transient(&self, key: &str, value: &Value, expiration: i64) -> bool {
        self.shell.yes(
            "set_transient",
            &[s(key), to_php(value), Php::Int(expiration)],
        )
    }

    fn strip_tags(&self, text: &str) -> String {
        self.shell.text("strip_tags", &[s(text)])
    }

    fn sanitize_url(&self, url: &str) -> String {
        self.shell.text("sanitize_url", &[s(url)])
    }

    fn update_user_option(&self, user: u64, name: &str, value: &Value) -> bool {
        self.shell.yes(
            "update_user_option",
            &[Php::Int(id_arg(user)), s(name), to_php(value)],
        )
    }

    fn is_member_of_current_blog(&self, user: u64) -> bool {
        self.code(
            "is-member-of-current-blog",
            Php::Int(id_arg(user)),
            IS_MEMBER_OF_CURRENT_BLOG,
        )
        .is_some_and(|member| truthy(&member))
    }

    fn set_post_id_global(&self, post_id: i64) {
        self.code("set-post-id-global", Php::Int(post_id), SET_POST_ID_GLOBAL);
    }

    fn default_comment_status(&self, post_type: &str, comment_type: &str) -> String {
        self.shell.text(
            "get_default_comment_status",
            &[s(post_type), s(comment_type)],
        )
    }

    fn use_block_editor_for_post_type(&self, post_type: &str) -> bool {
        self.shell
            .yes("use_block_editor_for_post_type", &[s(post_type)])
    }

    fn post_time(&self, post_id: u64, format: &str) -> String {
        // `(string) false` is `''`.
        self.shell.text(
            "get_the_time",
            &[s(format), self.post_arg(post_id, Php::Null)],
        )
    }

    fn trim_words(&self, text: &str, words: i64) -> String {
        self.shell
            .text("wp_trim_words", &[s(text), Php::Int(words)])
    }

    fn post_title(&self, post_id: u64) -> String {
        self.shell
            .text("get_the_title", &[self.post_arg(post_id, Php::Int(0))])
    }

    fn post_date(&self, post_id: u64, format: &str) -> String {
        // `(string) false` is `''`.
        self.shell.text(
            "get_the_date",
            &[s(format), self.post_arg(post_id, Php::Null)],
        )
    }

    fn post_excerpt(&self, post_id: u64) -> String {
        match self
            .shell
            .run("get_the_excerpt", &[self.post_arg(post_id, Php::Null)])
            .map(|v| v.read().into_owned())
        {
            Some(Php::Str(excerpt)) => excerpt,
            Some(Php::Bytes(excerpt)) => String::from_utf8_lossy(&excerpt).into_owned(),
            _ => String::new(),
        }
    }

    fn post_timestamp(&self, post_id: u64) -> Option<i64> {
        match self
            .shell
            .run("get_the_time", &[s("U"), self.post_arg(post_id, Php::Null)])
            .map(|v| v.read().into_owned())
        {
            Some(Php::Int(time)) => Some(time),
            _ => None,
        }
    }

    fn author_display_name(&self, user_id: u64) -> String {
        self.shell.text(
            "get_the_author_meta",
            &[s("display_name"), Php::Int(id_arg(user_id))],
        )
    }

    fn current_time(&self, format: &str) -> String {
        self.shell.text("current_time", &[s(format)])
    }

    fn date_i18n(&self, format: &str, timestamp: i64) -> String {
        self.shell
            .text("date_i18n", &[s(format), Php::Int(timestamp)])
    }

    fn wp_parse_str(&self, query: &str) -> Value {
        // A PHP array with keys 0..n is a list here; the route reads both shapes.
        self.code("wp-parse-str", s(query), WP_PARSE_STR)
            .map_or_else(
                || Value::map(Vec::<(String, Value)>::new()),
                |v| from_php(&v),
            )
    }

    fn load_classic_menu(&self, _context: AdminContext) -> Result<(), ShellFailure> {
        // The menu is the request's, built once and shared with the router's, `admin_init` fired after it inside its
        // guard. An exit there ends the request with the guard's answer, whatever is answered here. The context is not
        // read: phase 2's `ClassicMenu` builds the site admin's menu only (`admin_menu`); the network and user menus
        // (`network_admin_menu`, `user_admin_menu`, their access checks, "built" keyed on user and context) are a
        // carried menu-lane item.
        let Some(menu) = &self.menu else {
            return Ok(());
        };
        menu.load().map_err(|error| ShellFailure::Thrown {
            detail: match error {
                AdminError::Handler { message, .. } => message,
                other => other.to_string(),
            },
        })
    }

    fn has_other_callbacks(&self, hook: &str, core: &[&str]) -> bool {
        hook_callbacks(hook).iter().any(|(_, callbacks)| {
            let Php::Array(callbacks) = callbacks.read().into_owned() else {
                return false;
            };
            callbacks.iter().any(|(_, entry)| {
                let Php::Array(entry) = entry.read().into_owned() else {
                    return false;
                };
                let function = get(&entry, &Key::Str("function".into()))
                    .cloned()
                    .unwrap_or(Php::Null);
                let name = callback_name(&function);
                !core.iter().any(|known| known.as_bytes() == name.as_slice())
            })
        })
    }

    fn ajax_url(&self) -> String {
        ShellHelpers::ajax_url(&self.shell)
    }

    fn is_ssl(&self) -> bool {
        self.shell.yes("is_ssl", &[])
    }

    fn number_format_decimals(&self, n: f64, decimals: u32) -> String {
        self.shell.text(
            "number_format_i18n",
            &[Php::Float(n), Php::Int(i64::from(decimals))],
        )
    }

    fn number_format(&self, n: f64, decimals: u32) -> String {
        self.shell.text(
            "number_format",
            &[Php::Float(n), Php::Int(i64::from(decimals))],
        )
    }

    fn load_theme(&self) {
        let theme = self.code("load-theme", Php::Null, LOAD_THEME);
        *self.theme.borrow_mut() = theme;
    }

    fn theme_name(&self, markup: bool) -> String {
        if self.theme.borrow().is_none() {
            self.load_theme();
        }
        let Some(theme) = self.theme.borrow().clone() else {
            return String::new();
        };
        self.code(
            "theme-name",
            Php::Array(vec![(Key::Int(0), Php::Bool(markup)), (Key::Int(1), theme)]),
            THEME_NAME,
        )
        .map(|name| text_of(&name))
        .unwrap_or_default()
    }

    fn sprintf(&self, format: &str, args: &[Value]) -> String {
        let mut input = vec![(Key::Int(0), s(format))];
        for (n, arg) in args.iter().enumerate() {
            input.push((
                Key::Int(i64::try_from(n + 1).unwrap_or(i64::MAX)),
                to_php(arg),
            ));
        }
        self.code("sprintf", Php::Array(input), SPRINTF)
            .map(|text| text_of(&text))
            .unwrap_or_default()
    }

    fn preferred_core_update(&self) -> Option<Value> {
        let update = self.code("preferred-core-update", Php::Null, PREFERRED_CORE_UPDATE)?;
        match &*update.read() {
            Php::Array(_) => Some(from_php(&update)),
            _ => None,
        }
    }

    fn space_quota(&self) -> Option<(f64, f64)> {
        let quota = self.code("space-quota", Php::Null, SPACE_QUOTA)?;
        let Php::Array(items) = quota.read().into_owned() else {
            return None;
        };
        // `get_space_allowed()` and `get_space_used()` answer numbers (a filter may answer a numeric string).
        let number = |at: usize| match items.get(at).map(|(_, v)| v.read().into_owned()) {
            Some(Php::Int(i)) => i as f64,
            Some(Php::Float(f)) => f,
            Some(other) => text_of(&other).trim().parse().unwrap_or(0.0),
            None => 0.0,
        };
        Some((number(0), number(1)))
    }

    fn network_counts(&self) -> (u64, u64) {
        let counts = self.code("network-counts", Php::Null, NETWORK_COUNTS);
        let Some(Php::Array(items)) = counts.map(|c| c.read().into_owned()) else {
            return (0, 0);
        };
        let count = |at: usize| {
            items
                .get(at)
                .map_or(0, |(_, v)| u64::try_from(php_int(v)).unwrap_or(0))
        };
        (count(0), count(1))
    }

    fn wp_version(&self) -> String {
        self.shell
            .text("get_bloginfo", &[s("version"), s("display")])
    }

    fn has_callback(&self, hook: &str, callback: &str) -> bool {
        self.shell.yes("has_action", &[s(hook), s(callback)])
    }

    fn network_admin_url_to(&self, path: &str) -> String {
        self.shell.text("network_admin_url", &[s(path)])
    }

    fn json_decode(&self, json: &str) -> Value {
        self.shell
            .run("json_decode", &[s(json), Php::Bool(true)])
            .map_or(Value::Null, |decoded| from_php(&decoded))
    }

    fn is_block_theme(&self) -> bool {
        self.shell.yes("wp_is_block_theme", &[])
    }

    fn customize_url(&self) -> String {
        self.shell.text("wp_customize_url", &[])
    }

    fn user_email(&self, user: u64) -> String {
        self.code(
            "user-email",
            Php::Int(i64::try_from(user).unwrap_or(0)),
            USER_EMAIL,
        )
        .map(|email| text_of(&email))
        .unwrap_or_default()
    }

    fn human_time_diff(&self, from: i64) -> String {
        self.shell.text("human_time_diff", &[Php::Int(from)])
    }

    fn now(&self) -> i64 {
        self.shell.run("time", &[]).map_or(0, |time| php_int(&time))
    }

    fn wp_get_wp_version(&self) -> String {
        self.shell.text("wp_get_wp_version", &[])
    }

    fn without_hide_if_js(&self, html: &str) -> String {
        self.code("without-hide-if-js", s(html), WITHOUT_HIDE_IF_JS)
            .map_or_else(|| html.to_owned(), |out| text_of(&out))
    }

    fn take_failure(&self) -> Option<ShellFailure> {
        ShellHelpers::take_failure(&self.shell)
    }
}

/// `AdminArea::content_ports`: every area port resolved from the container at the contracts' keys (`None` where
/// nothing is bound), the PHP adapters behind the always-bound ports, and the PHP helpers and hooks.
pub(crate) fn ports(
    area: &AdminArea,
    identity: Rc<dyn Identity>,
    options: Rc<dyn Options>,
    meta: Rc<dyn Metadata>,
) -> ContentPorts {
    use speedyspec_wp_comments_contracts as comments;
    use speedyspec_wp_dashboard_contracts as dashboard;
    use speedyspec_wp_links_contracts as links;
    use speedyspec_wp_list_tables_contracts::{ListTables, keys::LIST_TABLES};
    use speedyspec_wp_media_contracts as media;
    use speedyspec_wp_posts_contracts as posts;
    use speedyspec_wp_screen_contracts::{Screens, keys::SCREENS};
    use speedyspec_wp_scripts_contracts::Dependencies;
    use speedyspec_wp_scripts_contracts::keys::{SCRIPTS, STYLES};
    use speedyspec_wp_taxonomy_contracts::{
        TAXONOMIES, TERM_WRITES, TERMS, Taxonomies, TermWrites, Terms,
    };
    use speedyspec_wp_users_contracts as users;

    let container = &area.state.container;
    macro_rules! port {
        ($t:ty, $key:expr) => {
            speedyspec_admin::optional_port::<$t>(container, $key)
                .ok()
                .flatten()
        };
    }
    let scripts = port!(dyn Dependencies, SCRIPTS);
    let styles = port!(dyn Dependencies, STYLES);
    let classic: Rc<dyn speedyspec_admin_contracts::ClassicEnvironment> = Rc::new(
        PhpClassicEnvironment::new(port!(dyn Screens, SCREENS), scripts.clone(), styles.clone())
            .with_admin_origin(request_admin_origin()),
    );
    let hosting = area.state.hosting.borrow().clone();
    let shell = PhpShellHelpers::new(hosting)
        .with_classic_admin(area.classic_admin())
        .with_dependencies(scripts, styles);
    ContentPorts {
        identity,
        options,
        meta,
        hooks: Rc::new(PhpShellHooks),
        helpers: Rc::new(
            PhpContentHelpers::new(shell)
                .with_classic(classic.clone())
                .with_menu(area.loader()),
        ),
        write_scope: Rc::new(PhpWriteScope),
        die_capture: Rc::new(PhpDieCapture),
        bulk: Rc::new(PhpBulkActions::new(classic.clone())),
        answers: Rc::new(PhpContentAnswerBuilders),
        pages: area.pages(),
        classic,
        classic_admin: Rc::new(area.classic_admin()),
        multisite: crate::wp::call("is_multisite", &[]).is_ok_and(|v| truthy(&v)),
        nonces: port!(dyn users::Nonces, users::NONCES),
        profiles: port!(dyn users::UserProfiles, users::USER_PROFILES),
        users: port!(dyn users::Users, users::USERS),
        avatars: port!(dyn users::Avatars, users::AVATARS),
        posts: port!(dyn posts::Posts, posts::POSTS),
        post_writes: port!(dyn posts::PostWrites, posts::POST_WRITES),
        post_query: port!(dyn posts::PostQuery, posts::POST_QUERY),
        post_editing: port!(dyn posts::PostEditing, posts::POST_EDITING),
        post_locks: port!(dyn posts::PostLocks, posts::POST_LOCKS),
        taxonomies: port!(dyn Taxonomies, TAXONOMIES),
        terms: port!(dyn Terms, TERMS),
        term_writes: port!(dyn TermWrites, TERM_WRITES),
        list_tables: port!(dyn ListTables, LIST_TABLES),
        attachments: port!(dyn media::AttachmentWrites, media::ATTACHMENT_WRITES),
        uploads: port!(dyn media::Uploads, media::UPLOADS),
        comments: port!(dyn comments::Comments, comments::keys::COMMENTS),
        comment_writes: port!(dyn comments::CommentWrites, comments::keys::COMMENT_WRITES),
        comment_templates: port!(
            dyn comments::CommentTemplates,
            comments::keys::COMMENT_TEMPLATES
        ),
        bookmarks: port!(dyn links::Bookmarks, links::keys::BOOKMARKS),
        bookmark_writes: port!(dyn links::BookmarkWrites, links::keys::BOOKMARK_WRITES),
        dashboard: port!(
            dyn dashboard::DashboardSetup,
            dashboard::keys::DASHBOARD_SETUP
        ),
        community_events: port!(
            dyn dashboard::CommunityEvents,
            dashboard::keys::COMMUNITY_EVENTS
        ),
        feeds: port!(dyn dashboard::Feeds, dashboard::keys::FEEDS),
        happy_checks: port!(dyn dashboard::HappyChecks, dashboard::keys::HAPPY_CHECKS),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The adapters are object safe behind their ports (F72: checked at compile time).
    fn _object_safe(
        _: &dyn ContentHelpers,
        _: &dyn speedyspec_admin_contracts::AnswerBuilders,
        _: &dyn speedyspec_admin_contracts::DieCapture,
    ) {
    }

    #[test]
    fn adapters_fit_their_ports() {
        _object_safe(
            &PhpContentHelpers::new(PhpShellHelpers::new(crate::AdminHosting::default())),
            &PhpContentAnswerBuilders,
            &PhpDieCapture,
        );
    }

    #[test]
    fn ids_beyond_php_int_max_do_not_wrap() {
        assert_eq!(id_arg(5), 5);
        assert_eq!(id_arg(u64::MAX), i64::MAX);
    }

    #[test]
    fn hook_values_cross_as_php_values() {
        assert_eq!(
            load(&HookArg::Value(Value::String("v".into()))),
            Ok(Php::Str("v".into()))
        );
    }
}

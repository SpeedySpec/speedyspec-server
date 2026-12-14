//! The content routes' PHP adapters, in a booted PHP: [`PhpContentAnswerBuilders`] (the
//! `wp_admin_{post,term,comment}_answer_builders` filters and a plugin's builder), [`PhpDieCapture`]
//! (`_wp_admin_die_as_error()`), [`PhpContentHelpers`] (the WordPress helpers the content routes still call, hook
//! arguments loaded as WordPress objects) and `AdminArea::content_ports` (every area port resolved from the
//! container, `None` where nothing is bound).
//!
//! The PHP runtime serves no content route yet (the area crates wire them), so these adapters are observed here, in a
//! booted PHP, rather than through a worker.
//!
//! PHP boots once per process, so this file has its own `main()` (`harness = false`).

use std::process::ExitCode;
use std::rc::Rc;

use speedyspec_admin::text::TextHelpers;
use speedyspec_admin_content::{ContentHelpers, ContentPorts, HookArg, PostTypeInfo, UploadedFile};
use speedyspec_admin_contracts::{
    AdminError, AnswerBuilders, AnswerFamily, BuiltAnswer, CoreBuilder, DieCapture,
};
use speedyspec_admin_php::{
    AdminArea, AdminHosting, PhpContentAnswerBuilders, PhpContentHelpers, PhpDieCapture,
    PhpOptions, PhpShellHelpers, PhpShellHooks,
};
use speedyspec_admin_shell::{ShellFailure, ShellHooks};
use speedyspec_container::Container;
use speedyspec_hooks::Value;
use speedyspec_hooks_memory::MemoryHooks;
use speedyspec_operation_contracts::{Identity, Value as Neutral};
use speedyspec_php::{BootOptions, NativeArea, Php};
use speedyspec_wp_hooks_memory::MemoryHookStore;
use speedyspec_wp_hooks_php::WpHooksArea;
use speedyspec_wp_posts_contracts::{POST_LOCKS, PostError, PostLocks};
use speedyspec_wp_users_contracts::{NONCES, Nonces};

/// The WordPress functions the adapters call, as small stand-ins.
const WORDPRESS: &str = r#"
function __($text, $domain = 'default') { return $text === 'Hello' ? 'Bonjour' : $text; }
function _x($text, $context, $domain = 'default') { return $text . '|' . $context; }
function admin_url($path = '') { return apply_filters('admin_url', 'http://x.test/wp-admin/' . $path, $path); }
function wp_validate_redirect($location, $fallback = '') { return str_starts_with($location, 'http://x.test/') ? $location : $fallback; }
function wp_strip_all_tags($text) { return trim(strip_tags($text)); }
function get_current_user_id() { return 7; }
function add_query_arg(...$args) {
    if (is_array($args[0])) { $query = $args[0]; $url = $args[1] ?? ''; }
    else { $query = [$args[0] => $args[1]]; $url = $args[2] ?? ''; }
    return $url . (str_contains($url, '?') ? '&' : '?') . http_build_query($query);
}
function remove_query_arg($keys, $url) {
    [$path, $query] = array_pad(explode('?', $url, 2), 2, '');
    parse_str($query, $vars);
    foreach ((array) $keys as $key) { unset($vars[$key]); }
    return $vars ? $path . '?' . http_build_query($vars) : $path;
}
function _default_wp_die_handler($message, $title = '', $args = array()) { echo 'died: ' . $message; }
/* As WordPress: an integer `$args` or `$title` is the response. */
function wp_die($message = '', $title = '', $args = array()) {
    if (is_int($args)) { $args = array('response' => $args); }
    elseif (is_int($title)) { $args = array('response' => $title); $title = ''; }
    $handler = apply_filters('wp_die_handler', '_default_wp_die_handler');
    call_user_func($handler, $message, $title, $args);
    die();
}
function get_post($id) { return $id ? (object) ['ID' => $id, 'post_title' => "Post $id"] : null; }
function get_comment($id) { return (object) ['comment_ID' => (string) $id]; }
function get_term($id) { return (object) ['term_id' => $id, 'name' => "Term $id"]; }
function get_taxonomy($name) { return (object) ['name' => $name]; }
function get_current_screen() { return (object) ['id' => 'edit-post']; }
function test_post_type($name, $label, $hierarchical) {
    return (object) [
        'name' => $name,
        'label' => $label,
        'labels' => (object) ['name' => $label, 'singular_name' => rtrim($label, 's'), 'view_item' => 'View ' . rtrim($label, 's')],
        'public' => true,
        'show_ui' => true,
        'hierarchical' => $hierarchical,
        'cap' => (object) ['edit_post' => 'edit_' . $name, 'edit_posts' => 'edit_' . $name . 's'],
    ];
}
function get_post_types($args = array(), $output = 'names') {
    return ['post' => test_post_type('post', 'Posts', false), 'page' => test_post_type('page', 'Pages', true)];
}
function get_post_type_object($name) { return get_post_types([], 'objects')[$name] ?? null; }
function get_all_post_type_supports($name) {
    return $name === 'page' ? ['title' => true, 'page-attributes' => true] : ['title' => true, 'editor' => true];
}
function esc_html($text) { return htmlspecialchars((string) $text, ENT_QUOTES); }
function wp_kses_post($html) { return str_replace(['<script>', '</script>'], '', $html); }
function sanitize_key($key) { return preg_replace('/[^a-z0-9_\-]/', '', strtolower($key)); }
function esc_url_raw($url) { return str_starts_with($url, 'javascript:') ? '' : str_replace(' ', '%20', $url); }
function mysql2date($format, $date, $translate = true) {
    $formatted = (new DateTime($date, new DateTimeZone('UTC')))->format($format);
    return $translate ? 'i18n:' . $formatted : $formatted;
}
function wp_html_excerpt($str, $count, $more = null) { return substr($str, 0, $count) . (strlen($str) > $count ? $more : ''); }
function get_post_status_object($status) { return 'publish' === $status ? (object) ['name' => 'publish'] : null; }
function get_edit_post_link($post = 0, $context = 'display') {
    /* No post: the global one, as WordPress's `get_post()` reads it. */
    if (! $post) { return isset($GLOBALS['post']->ID) ? 'http://x.test/wp-admin/post.php?post=' . $GLOBALS['post']->ID . '&amp;action=edit' : null; }
    return 5 === $post ? 'http://x.test/wp-admin/post.php?post=5' . ('display' === $context ? '&amp;' : '&') . 'action=edit' : null;
}
function _n($single, $plural, $number, $domain = 'default') { return 1 == $number ? $single : $plural; }
function _nx($single, $plural, $number, $context, $domain = 'default') { return (1 == $number ? $single : $plural) . '|' . $context; }
function number_format_i18n($number, $decimals = 0) { return number_format($number, $decimals); }
/* The Dashboard widgets' helpers. */
function is_ssl() { return ! empty($GLOBALS['test_ssl']); }
class Test_Theme {
    public function __toString() { return esc_html($this->display('Name', false)); }
    public function display($header, $markup = true) { return 'Ann & Bo'; }
}
function wp_get_theme() { $GLOBALS['test_theme_loads'] = ($GLOBALS['test_theme_loads'] ?? 0) + 1; return new Test_Theme(); }
function get_preferred_from_update_core() { return $GLOBALS['test_core_update'] ?? false; }
function get_site_option($option, $default = false) { return $GLOBALS['test_site_options'][$option] ?? $default; }
function get_space_allowed() { return 100; }
function get_space_used() { return 75.5; }
function get_user_count() { return '12'; }
function get_blog_count() { return 3; }
function get_bloginfo($show = '', $filter = 'raw') { return 'version' === $show && 'display' === $filter ? '7.3' : ''; }
function network_admin_url($path = '') { return 'http://x.test/wp-admin/network/' . $path; }
function acme_title_label($title, $post) { return $title . ' for ' . $post->post_title; }
function acme_quota() {}
function wp_parse_args($args, $defaults = array()) { return array_merge($defaults, (array) $args); }
function get_user_option($name) {
    if ('community-events-location' === $name) { return ['ip' => '203.0.113.0', 'description' => 'Chicago']; }
    return 'comments_list_mode' === $name ? 'excerpt' : false;
}
/* As WordPress: the site's zone (an offset here, as without `timezone_string`), and `wp_date()` with its filter. */
function wp_timezone() { return new DateTimeZone('+05:45'); }
function wp_date($format, $timestamp = null, $timezone = null) {
    $datetime = date_create('@' . $timestamp);
    $datetime->setTimezone($timezone ? $timezone : wp_timezone());
    return apply_filters('wp_date', $datetime->format($format), $format, $timestamp, $timezone);
}
function get_the_permalink($post = 0) {
    if (! $post) { return isset($GLOBALS['post']->ID) ? 'http://x.test/?p=' . $GLOBALS['post']->ID : false; }
    return 5 === $post ? 'http://x.test/?p=5' : false; }
function wp_create_nonce($action = -1) { return 'n-' . $action; }
/* As WordPress's transients, without expiry: kept in a global (a PHP array, as the options keep it). */
function get_transient($transient) { return $GLOBALS['test_transients'][$transient] ?? false; }
function set_transient($transient, $value, $expiration = 0) {
    $GLOBALS['test_transients'][$transient] = $value;
    $GLOBALS['test_transient_expirations'][$transient] = $expiration;
    return true;
}
function wp_is_internal_link($link) { return str_starts_with($link, 'http://x.test/'); }
/* The Quick Draft's helpers. User 7 belongs to site 3, the current one; user 8 only to site 1. */
function update_user_option($user_id, $option_name, $newvalue, $is_global = false) {
    $GLOBALS['test_user_options'][$user_id][$option_name] = $newvalue;
    return true;
}
function get_current_blog_id() { return 3; }
function get_blogs_of_user($user_id, $all = false) { return 7 === $user_id ? [3 => (object) ['userblog_id' => 3]] : [1 => (object) ['userblog_id' => 1]]; }
function get_default_comment_status($post_type = 'post', $comment_type = 'comment') { return 'pingback' === $comment_type ? 'closed' : 'open'; }
function use_block_editor_for_post_type($post_type) { return 'post' === $post_type; }
function get_the_time($format = '', $post = null) {
    /* 7's time is a numeric string, as a plugin's `get_the_time` filter may leave it. */
    if (7 === $post) { return '1700000000'; }
    if (! $post) { return isset($GLOBALS['post']->ID) ? ('U' === $format ? 1700000000 + $GLOBALS['post']->ID : "$format:{$GLOBALS['post']->ID}") : false; }
    return 5 === $post ? ('U' === $format ? 1700000000 : "$format:5") : false;
}
/* The Activity widget's helpers. */
function get_the_title($post = 0) {
    if (! $post) { $post = $GLOBALS['post'] ?? null; return apply_filters('the_title', $post->post_title ?? '', $post->ID ?? 0); }
    return apply_filters('the_title', 5 === $post ? 'Post &amp; 5' : '', $post);
}
/* As WordPress's: the title, else "(no title)", escaped. */
function _draft_or_post_title($post = 0) { $title = get_the_title($post); return esc_html('' === $title ? '(no title)' : $title); }
/* As WP_Query's loop: `have_posts()` fires `loop_end` after the last post (or `loop_no_results` without one),
   `the_post()` fires `loop_start` first, sets the global post and fires `the_post`. The posts by `post_status`. */
class WP_Query {
    public $posts = [];
    public $post_count = 0;
    public $current_post = -1;
    public function __construct($query = []) {
        $ids = $GLOBALS['test_loop_posts'][$query['post_status'] ?? ''] ?? [];
        $this->posts = apply_filters('the_posts', array_map('get_post', $ids), $this);
        $this->post_count = count($this->posts);
    }
    public function have_posts() {
        if ($this->current_post + 1 < $this->post_count) { return true; }
        if ($this->post_count > 0 && $this->current_post + 1 === $this->post_count) {
            do_action('loop_end', $this);
            $this->current_post = -1;
        } elseif (0 === $this->post_count) {
            do_action('loop_no_results', $this);
        }
        return false;
    }
    public function the_post() {
        if (-1 === $this->current_post) { do_action('loop_start', $this); }
        $GLOBALS['post'] = $this->posts[++$this->current_post];
        do_action('the_post', $GLOBALS['post'], $this);
    }
}
function get_the_ID() { return isset($GLOBALS['post']->ID) ? $GLOBALS['post']->ID : false; }
function wp_reset_postdata() { $GLOBALS['post'] = $GLOBALS['test_main_post'] ?? null; }
function test_title_id($title) { $GLOBALS['test_title_ids'][] = get_the_ID(); return $title; }
function test_loop_start() { $GLOBALS['test_loop_hooks'][] = 'loop_start'; }
function test_the_post() { $GLOBALS['test_loop_hooks'][] = 'the_post'; }
function test_loop_end() { $GLOBALS['test_loop_hooks'][] = 'loop_end'; }
function test_loop_no_results() { $GLOBALS['test_loop_hooks'][] = 'loop_no_results'; }
function test_edit_loop_title($post) { $post->post_title = 'Edited ' . $post->post_title; }
function test_swap_loop_post($posts) { $posts[1] = (object) ['ID' => 42, 'post_title' => 'Swapped']; return $posts; }
function get_the_date($format = '', $post = null) {
    if (! $post) { return isset($GLOBALS['post']->ID) ? "$format:{$GLOBALS['post']->ID}" : false; }
    return 5 === $post ? "$format:5" : false; }
function get_the_excerpt($post = null) { return 5 === $post ? 'An excerpt' : null; }
function get_the_author_meta($field = '', $user_id = false) { return 'display_name' === $field && 2 === $user_id ? 'Ann' : ''; }
function current_time($type, $gmt = 0) { return 'Y' === $type ? '2026' : ('U' === $type ? 1700000000 : "now:$type"); }
function date_i18n($format, $timestamp_with_offset = false, $gmt = false) { return "i18n:$format:$timestamp_with_offset"; }
function wp_trim_words($text, $num_words = 55, $more = null) {
    $words = explode(' ', $text);
    return implode(' ', array_slice($words, 0, $num_words)) . (count($words) > $num_words ? '&hellip;' : '');
}
function acme_quicktags($settings, $id) { $settings['seen'] = $id; return $settings; }
function acme_builder($args) { echo 'printed by the builder'; return ['id' => $args['id'], 'builder' => 'acme']; }
function acme_object_builder($args) { return (object) ['seen' => $args['id']]; }
function acme_dying_builder($args) { wp_die('<i>Builder</i> refused', '', 409); }
/* The Welcome panel's, the admin email reminder's and the Screen Options' helpers. */
function wp_is_block_theme() { return true; }
function wp_customize_url() { return 'http://x.test/wp-admin/customize.php'; }
function wp_get_current_user() { return (object) ['ID' => 7, 'user_email' => 'seven@x.test']; }
function get_userdata($id) { return 8 === $id ? (object) ['ID' => 8, 'user_email' => 'eight@x.test'] : false; }
function human_time_diff($from, $to = 0) { return apply_filters('human_time_diff', ($from - ($to ?: time())) . 's', $from); }
function wp_get_wp_version() { return '7.3-beta2-61234'; }
/* As WP_HTML_Processor, enough for the case: each `<span class="hide-if-js">` a tag, the rest text. */
class WP_HTML_Processor {
    private $tokens = [];
    private $at = -1;
    public static function create_fragment($html) {
        if (str_contains($html, '<unsupported>')) { return null; }
        $p = new self();
        foreach (preg_split('#(<span class="hide-if-js">|</span>)#', $html, -1, PREG_SPLIT_DELIM_CAPTURE | PREG_SPLIT_NO_EMPTY) as $t) {
            $p->tokens[] = $t;
        }
        return $p;
    }
    public function next_token() { return ++$this->at < count($this->tokens); }
    private function t() { return $this->tokens[$this->at]; }
    public function get_token_type() { return '<' === $this->t()[0] ? '#tag' : '#text'; }
    public function is_tag_closer() { return '</span>' === $this->t(); }
    public function has_class($c) { return str_contains($this->t(), $c); }
    public function expects_closer() { return true; }
    public function get_current_depth() { return '<span class="hide-if-js">' === $this->t() ? 1 : ('</span>' === $this->t() ? 0 : 1); }
    public function get_tag() { return 'SPAN'; }
    public function serialize_token() { return $this->t(); }
    public function get_last_error() { return null; }
}
/* Everything the adapters change and put back, as one comparable string. */
function test_state() {
    $filters = [];
    foreach (['wp_die_handler', 'wp_die_ajax_handler', 'wp_die_json_handler', 'wp_redirect'] as $hook) {
        $filters[$hook] = has_filter($hook);
    }
    return serialize([$_POST, $_REQUEST, ob_get_level(), $filters]);
}
"#;

const POST_CORE: &[CoreBuilder] = &[CoreBuilder {
    screen: "edit-posts",
    function: "wp_admin_posts_list_answer",
}];

const TERM_CORE: &[CoreBuilder] = &[
    CoreBuilder {
        screen: "edit-tags",
        function: "wp_admin_terms_list_answer",
    },
    CoreBuilder {
        screen: "term",
        function: "wp_admin_term_edit_answer",
    },
];

struct Env {
    container: Rc<Container>,
    admin: AdminArea,
}

type Case = fn(&Php, &Env) -> Result<(), String>;

fn run(php: &Php, code: &str) -> Result<Value, String> {
    php.eval("case", code).map_err(|e| e.to_string())
}

fn check(ok: bool, why: impl FnOnce() -> String) -> Result<(), String> {
    if ok { Ok(()) } else { Err(why()) }
}

fn state(php: &Php) -> Result<Value, String> {
    run(php, "return test_state();")
}

fn reset(php: &Php) -> Result<Value, String> {
    php.restart_request().map_err(|e| e.to_string())?;
    run(php, WORDPRESS)?;
    state(php)
}

fn restored(php: &Php, before: &Value) -> Result<(), String> {
    let after = state(php)?;
    check(&after == before, || {
        format!("not restored:\n before {before:?}\n after  {after:?}")
    })
}

fn php_failed(e: impl std::fmt::Display) -> AdminError {
    AdminError::Handler {
        code: "probe_php_failed".into(),
        message: e.to_string(),
        status: 599,
    }
}

fn args(id: i64) -> Neutral {
    Neutral::map([("id", Neutral::Int(id)), ("list", Neutral::List(vec![]))])
}

fn handler(code: &str, message: &str, status: u16) -> AdminError {
    AdminError::Handler {
        code: code.into(),
        message: message.into(),
        status,
    }
}

// ---- AnswerBuilders -------------------------------------------------------------------------------------------------

fn case_answer_builders_core_kept(php: &Php, _env: &Env) -> Result<(), String> {
    let before = reset(php)?;
    // The core builders are Rust: no PHP function of that name exists, and the entry is kept anyway.
    let screens = PhpContentAnswerBuilders.screens(AnswerFamily::Post, POST_CORE);
    check(screens == Ok(vec!["edit-posts".into()]), || {
        format!("{screens:?}")
    })?;
    let built = PhpContentAnswerBuilders.build(
        AnswerFamily::Post,
        POST_CORE,
        "edit-posts",
        "wp_admin_posts_list_answer",
        &args(3),
    );
    check(
        built == Ok(BuiltAnswer::Core("wp_admin_posts_list_answer")),
        || format!("{built:?}"),
    )?;
    // A screen with no builder falls back to the route's own.
    let built = PhpContentAnswerBuilders.build(
        AnswerFamily::Term,
        TERM_CORE,
        "nowhere",
        "wp_admin_terms_list_answer",
        &args(3),
    );
    check(
        built == Ok(BuiltAnswer::Core("wp_admin_terms_list_answer")),
        || format!("{built:?}"),
    )?;
    let screens = PhpContentAnswerBuilders.screens(AnswerFamily::Term, TERM_CORE);
    check(
        screens == Ok(vec!["edit-tags".into(), "term".into()]),
        || format!("{screens:?}"),
    )?;
    restored(php, &before)
}

fn case_answer_builders_plugin_screen(php: &Php, _env: &Env) -> Result<(), String> {
    let before = reset(php)?;
    run(
        php,
        "add_filter('wp_admin_post_answer_builders', function ($builders) {
            $builders['acme'] = 'acme_builder';
            $builders['broken'] = 'no_such_function';
            $builders['objects'] = 'acme_object_builder';
            return $builders;
        });",
    )?;
    let screens = PhpContentAnswerBuilders.screens(AnswerFamily::Post, POST_CORE);
    check(
        screens == Ok(vec!["edit-posts".into(), "acme".into(), "objects".into()]),
        || format!("{screens:?}"),
    )?;
    let built = PhpContentAnswerBuilders.build(
        AnswerFamily::Post,
        POST_CORE,
        "acme",
        "wp_admin_posts_list_answer",
        &args(9),
    );
    check(
        built
            == Ok(BuiltAnswer::Plugin(Neutral::map([
                ("id", Neutral::Int(9)),
                ("builder", Neutral::String("acme".into())),
            ]))),
        || format!("{built:?}"),
    )?;
    // The non-callable entry is dropped: its screen falls back.
    let built = PhpContentAnswerBuilders.build(
        AnswerFamily::Post,
        POST_CORE,
        "broken",
        "wp_admin_posts_list_answer",
        &args(9),
    );
    check(
        built == Ok(BuiltAnswer::Core("wp_admin_posts_list_answer")),
        || format!("{built:?}"),
    )?;
    // `(array)` of an object is its properties.
    let built = PhpContentAnswerBuilders.build(
        AnswerFamily::Post,
        POST_CORE,
        "objects",
        "wp_admin_posts_list_answer",
        &args(4),
    );
    check(
        built
            == Ok(BuiltAnswer::Plugin(Neutral::map([(
                "seen",
                Neutral::Int(4),
            )]))),
        || format!("{built:?}"),
    )?;
    // Nested values as `json_encode()` writes them: an empty array `[]`, an object its properties.
    run(
        php,
        "add_filter('wp_admin_post_answer_builders', function ($builders) {
            $builders['nested'] = function () {
                return array('rows' => array(), 'meta' => new stdClass(), 'post' => (object) array('ID' => 4));
            };
            return $builders;
        });",
    )?;
    let built = PhpContentAnswerBuilders.build(
        AnswerFamily::Post,
        POST_CORE,
        "nested",
        "wp_admin_posts_list_answer",
        &args(4),
    );
    check(
        built
            == Ok(BuiltAnswer::Plugin(Neutral::map([
                ("rows", Neutral::List(Vec::new())),
                ("meta", Neutral::map(Vec::<(&str, Neutral)>::new())),
                ("post", Neutral::map([("ID", Neutral::Int(4))])),
            ]))),
        || format!("{built:?}"),
    )?;
    run(php, "remove_all_filters('wp_admin_post_answer_builders');")?;
    restored(php, &before)
}

fn case_answer_builders_plugin_replaces_core(php: &Php, _env: &Env) -> Result<(), String> {
    let before = reset(php)?;
    run(
        php,
        "add_filter('wp_admin_post_answer_builders', function ($builders) {
            $builders['edit-posts'] = 'acme_builder';
            return $builders;
        });",
    )?;
    let built = PhpContentAnswerBuilders.build(
        AnswerFamily::Post,
        POST_CORE,
        "edit-posts",
        "wp_admin_posts_list_answer",
        &args(5),
    );
    check(
        built
            == Ok(BuiltAnswer::Plugin(Neutral::map([
                ("id", Neutral::Int(5)),
                ("builder", Neutral::String("acme".into())),
            ]))),
        || format!("{built:?}"),
    )?;
    // A plugin may point a screen of its own at a core builder: it is the core builder.
    run(
        php,
        "remove_all_filters('wp_admin_post_answer_builders');
         add_filter('wp_admin_post_answer_builders', function ($builders) {
            $builders['acme-list'] = 'wp_admin_posts_list_answer';
            return $builders;
        });",
    )?;
    let built = PhpContentAnswerBuilders.build(
        AnswerFamily::Post,
        POST_CORE,
        "acme-list",
        "wp_admin_posts_list_answer",
        &args(5),
    );
    check(
        built == Ok(BuiltAnswer::Core("wp_admin_posts_list_answer")),
        || format!("{built:?}"),
    )?;
    run(php, "remove_all_filters('wp_admin_post_answer_builders');")?;
    restored(php, &before)
}

fn case_answer_builders_plugin_failures(php: &Php, _env: &Env) -> Result<(), String> {
    let before = reset(php)?;
    run(
        php,
        "add_filter('wp_admin_comment_answer_builders', function ($builders) {
            $builders['dies'] = 'acme_dying_builder';
            $builders['throws'] = function () { throw new RuntimeException('secret'); };
            return $builders;
        });",
    )?;
    let core: &[CoreBuilder] = &[CoreBuilder {
        screen: "dashboard",
        function: "_wp_admin_dashboard_comment_answer",
    }];
    // Outside a die capture: a die is WordPress's JSON die answer, a throw its fatal error.
    let built = PhpContentAnswerBuilders.build(
        AnswerFamily::Comment,
        core,
        "dies",
        "_wp_admin_dashboard_comment_answer",
        &args(1),
    );
    check(
        built == Err(handler("wp_die", "<i>Builder</i> refused", 409)),
        || format!("{built:?}"),
    )?;
    let built = PhpContentAnswerBuilders.build(
        AnswerFamily::Comment,
        core,
        "throws",
        "_wp_admin_dashboard_comment_answer",
        &args(1),
    );
    check(
        built
            == Err(handler(
                "internal_server_error",
                "There has been a critical error on this website.",
                500,
            )),
        || format!("{built:?}"),
    )?;
    restored(php, &before)?;
    // Inside the route's die capture, a die is the capture's error, as the reference's `_wp_admin_die_as_error()`.
    let got = PhpDieCapture.run("admin_inline_save_refused", 400, &mut || {
        PhpContentAnswerBuilders
            .build(
                AnswerFamily::Comment,
                core,
                "dies",
                "_wp_admin_dashboard_comment_answer",
                &args(1),
            )
            .map(|_| Neutral::Null)
    });
    check(
        got == Err(handler("admin_inline_save_refused", "Builder refused", 409)),
        || format!("{got:?}"),
    )?;
    run(
        php,
        "remove_all_filters('wp_admin_comment_answer_builders');",
    )?;
    restored(php, &before)
}

// ---- DieCapture -----------------------------------------------------------------------------------------------------

fn case_die_capture_status(php: &Php, _env: &Env) -> Result<(), String> {
    let before = reset(php)?;
    // Something the caller buffered is left alone; what the write prints is discarded.
    run(php, "ob_start(); echo 'kept';")?;
    let outer = state(php)?;
    let got = PhpDieCapture.run("admin_inline_save_refused", 400, &mut || {
        run(
            php,
            "echo 'noise'; ob_start(); wp_die('<b>No</b>', '', 403);",
        )
        .map_err(php_failed)?;
        Ok(Neutral::Null)
    });
    check(
        got == Err(handler("admin_inline_save_refused", "No", 403)),
        || format!("{got:?}"),
    )?;
    restored(php, &outer)?;
    // No response (or one below 400) is the capture's status.
    for (code, status) in [
        ("wp_die('x');", 400),
        ("wp_die('x', 302);", 400),
        ("wp_die('x', '', ['response' => 404]);", 404),
        ("wp_die('x', 410);", 410),
    ] {
        let got = PhpDieCapture.run("term_write_died", 400, &mut || {
            run(php, code).map_err(php_failed)?;
            Ok(Neutral::Null)
        });
        check(got == Err(handler("term_write_died", "x", status)), || {
            format!("{code}: {got:?}")
        })?;
        restored(php, &outer).map_err(|e| format!("{code}: {e}"))?;
    }
    // A WP_Error's message is the die's; its own status is not the die's response (as the reference reads only
    // `$args['response']`).
    run(
        php,
        "if (!class_exists('WP_Error')) { class WP_Error {
            public function __construct(private $code = '', private $message = '', private $data = '') {}
            public function get_error_code() { return $this->code; }
            public function get_error_message() { return $this->message; }
            public function get_error_data() { return $this->data; }
        } }",
    )?;
    let got = PhpDieCapture.run("link_write_died", 500, &mut || {
        run(
            php,
            "wp_die(new WP_Error('acme', '<em>Gone</em>', ['status' => 410]));",
        )
        .map_err(php_failed)?;
        Ok(Neutral::Null)
    });
    check(got == Err(handler("link_write_died", "Gone", 500)), || {
        format!("{got:?}")
    })?;
    let printed = run(php, "return ob_get_contents();")?;
    check(printed == Value::Str("kept".into()), || {
        format!("{printed:?}")
    })?;
    run(php, "ob_end_clean();")?;
    restored(php, &before)
}

fn case_die_capture_passes_the_rest_through(php: &Php, _env: &Env) -> Result<(), String> {
    let before = reset(php)?;
    let got = PhpDieCapture.run("x_died", 500, &mut || {
        run(php, "echo 'printed';").map_err(php_failed)?;
        Ok(Neutral::Int(4))
    });
    check(got == Ok(Neutral::Int(4)), || format!("{got:?}"))?;
    restored(php, &before)?;
    let refused = handler("post_refused", "No.", 403);
    let got = PhpDieCapture.run("x_died", 500, &mut || Err(refused.clone()));
    check(got == Err(refused.clone()), || format!("{got:?}"))?;
    // An exception is not a die: the write's own error passes through.
    let got = PhpDieCapture.run("x_died", 500, &mut || {
        run(php, "throw new RuntimeException('own');").map_err(|_| php_failed("thrown"))?;
        Ok(Neutral::Null)
    });
    check(got == Err(php_failed("thrown")), || format!("{got:?}"))?;
    restored(php, &before)?;
    // A die in a hook the write fires through the guarded hooks is the capture's too.
    run(
        php,
        "add_action('acme_save', function () { echo 'x'; wp_die('Hooked', '', ['response' => 451]); });",
    )?;
    let got = PhpDieCapture.run("x_died", 500, &mut || {
        PhpShellHooks
            .do_action("acme_save", &[])
            .map_err(|f| php_failed(format!("{f:?}")))?;
        Ok(Neutral::Null)
    });
    check(got == Err(handler("x_died", "Hooked", 451)), || {
        format!("{got:?}")
    })?;
    run(php, "remove_all_actions('acme_save');")?;
    restored(php, &before)
}

/// A die in plugin code a guarded call runs reads its response as a direct die does: none (or one below 400) is the
/// capture's status, and a `WP_Error`'s own status data is not a response.
fn case_die_capture_hooked_dies_read_as_direct(php: &Php, _env: &Env) -> Result<(), String> {
    let before = reset(php)?;
    run(
        php,
        "if (!class_exists('WP_Error')) { class WP_Error {
            public function __construct(private $code = '', private $message = '', private $data = '') {}
            public function get_error_code() { return $this->code; }
            public function get_error_message() { return $this->message; }
            public function get_error_data() { return $this->data; }
        } }
        add_action('acme_bare', function () { wp_die('<b>Bare</b>'); });
        add_action('acme_low', function () { wp_die('Low', 302); });
        add_action('acme_error', function () { wp_die(new WP_Error('acme', '<em>Gone</em>', ['status' => 410])); });",
    )?;
    let code = "admin_inline_save_refused";
    for (hook, default, want) in [
        ("acme_bare", 400, handler(code, "Bare", 400)),
        ("acme_low", 400, handler(code, "Low", 400)),
        ("acme_error", 400, handler(code, "Gone", 400)),
        ("acme_error", 500, handler(code, "Gone", 500)),
    ] {
        let hooked = PhpDieCapture.run(code, default, &mut || {
            PhpShellHooks
                .do_action(hook, &[])
                .map_err(|f| php_failed(format!("{f:?}")))?;
            Ok(Neutral::Null)
        });
        check(hooked == Err(want.clone()), || {
            format!("{hook}/{default}: hooked {hooked:?}")
        })?;
        let direct = PhpDieCapture.run(code, default, &mut || {
            run(php, &format!("do_action('{hook}');")).map_err(php_failed)?;
            Ok(Neutral::Null)
        });
        check(direct == hooked, || {
            format!("{hook}/{default}: direct {direct:?}")
        })?;
        restored(php, &before).map_err(|e| format!("{hook}/{default}: {e}"))?;
    }
    // A plugin answer builder that dies with no response is the capture's status too.
    run(
        php,
        "add_filter('wp_admin_post_answer_builders', function ($builders) {
            $builders['bare'] = function () { wp_die('Builder bare'); };
            return $builders;
        });",
    )?;
    let got = PhpDieCapture.run(code, 400, &mut || {
        PhpContentAnswerBuilders
            .build(
                AnswerFamily::Post,
                POST_CORE,
                "bare",
                "wp_admin_posts_list_answer",
                &args(1),
            )
            .map(|_| Neutral::Null)
    });
    check(got == Err(handler(code, "Builder bare", 400)), || {
        format!("{got:?}")
    })?;
    run(
        php,
        "remove_all_actions('acme_bare'); remove_all_actions('acme_low'); remove_all_actions('acme_error');
         remove_all_filters('wp_admin_post_answer_builders');",
    )?;
    restored(php, &before)
}

/// `WP_REST_Admin_Media_Controller::upload_item()`'s bracket: a prefilter's `wp_die()` (over the quota) is the
/// capture's, its raw message without the Back link; the die handlers are WordPress's own again once the last
/// prefilter ran; `$_POST` and `$_FILES` are the request's throughout, so a posted `upload_post_params` field reaches
/// the prefilters.
fn case_die_capture_until_prefilters(php: &Php, _env: &Env) -> Result<(), String> {
    let before = reset(php)?;
    let request = "$_POST = ['post_id' => '5', 'acme_field' => 'kept'];
        $_FILES = ['async-upload' => ['name' => 'a.png', 'type' => 'image/png', 'tmp_name' => '/tmp/x', 'error' => 0, 'size' => 3]];";
    run(php, request)?;
    let posted = run(php, "return serialize([$_POST, $_FILES]);")?;
    let unchanged = |php: &Php, label: &str| -> Result<(), String> {
        let now = run(php, "return serialize([$_POST, $_FILES]);")?;
        check(now == posted, || {
            format!("{label}: $_POST/$_FILES changed: {now:?}")
        })
    };
    let filters = "return [has_filter('wp_die_handler'), has_filter('wp_die_json_handler'),
        has_filter('wp_handle_upload_prefilter', '_wp_admin_upload_prefilters_ran')];";
    let none = run(php, filters)?;

    // Over the quota: the prefilter sees the posted field, and its die is the upload's failure.
    run(
        php,
        r#"add_filter('wp_handle_upload_prefilter', function ($file) {
            $GLOBALS['acme_seen'] = $_POST['acme_field'] ?? null;
            $GLOBALS['acme_file'] = $file['name'];
            wp_die('<strong>Not enough space</strong> to upload. 9 KB needed.  <a href="javascript:history.go(-1)">Back</a>  ');
        });"#,
    )?;
    let got = PhpDieCapture.run_until_prefilters("upload_error", 400, &mut || {
        run(
            php,
            "echo 'noise'; apply_filters('wp_handle_upload_prefilter', $_FILES['async-upload']); return 1;",
        )
        .map_err(php_failed)?;
        Ok(Neutral::Int(1))
    });
    check(
        got == Err(handler(
            "upload_error",
            "<strong>Not enough space</strong> to upload. 9 KB needed.",
            400,
        )),
        || format!("{got:?}"),
    )?;
    let seen = run(
        php,
        "return [$GLOBALS['acme_seen'], $GLOBALS['acme_file']];",
    )?;
    let want = run(php, "return ['kept', 'a.png'];")?;
    check(seen == want, || format!("the prefilter saw {seen:?}"))?;
    unchanged(php, "over the quota")?;
    let after = run(php, filters)?;
    check(after == none, || format!("filters left: {after:?}"))?;
    run(php, "remove_all_filters('wp_handle_upload_prefilter');")?;

    // Under the quota: once the prefilters ran, a die is WordPress's own again (its handler is unchanged), and the
    // write's answer passes through.
    run(
        php,
        "add_filter('wp_handle_upload_prefilter', function ($file) {
            $GLOBALS['acme_during'] = apply_filters('wp_die_handler', 'own');
            return $file;
        });",
    )?;
    let got = PhpDieCapture.run_until_prefilters("upload_error", 400, &mut || {
        let after = run(
            php,
            "apply_filters('wp_handle_upload_prefilter', $_FILES['async-upload']);
             return [$GLOBALS['acme_during'], apply_filters('wp_die_handler', 'own'), apply_filters('wp_die_json_handler', 'own')];",
        )
        .map_err(php_failed)?;
        let want = run(php, "return ['_wp_admin_throw_die', 'own', 'own'];").map_err(php_failed)?;
        if after == want {
            Ok(Neutral::Int(12))
        } else {
            Err(php_failed(format!("handlers: {after:?}")))
        }
    });
    check(got == Ok(Neutral::Int(12)), || format!("{got:?}"))?;
    unchanged(php, "under the quota")?;
    let after = run(php, filters)?;
    check(after == none, || format!("filters left: {after:?}"))?;
    run(php, "remove_all_filters('wp_handle_upload_prefilter');")?;

    // A die before the prefilters is caught too, its response kept when it is an error status; a WP_Error's
    // message is its own, markup kept.
    run(
        php,
        "if (!class_exists('WP_Error')) { class WP_Error {
            public function __construct(private $code = '', private $message = '', private $data = '') {}
            public function get_error_code() { return $this->code; }
            public function get_error_message() { return $this->message; }
            public function get_error_data() { return $this->data; }
        } }",
    )?;
    for (code, want) in [
        (
            "wp_die('Quota <em>gone</em>', '', 403);",
            handler("upload_error", "Quota <em>gone</em>", 403),
        ),
        (
            "wp_die(new WP_Error('acme', '<em>No</em> <a href=\"javascript:history.go(-1)\">Back</a>'));",
            handler("upload_error", "<em>No</em>", 400),
        ),
    ] {
        let got = PhpDieCapture.run_until_prefilters("upload_error", 400, &mut || {
            run(php, code).map_err(php_failed)?;
            Ok(Neutral::Null)
        });
        check(got == Err(want), || format!("{code}: {got:?}"))?;
        let after = run(php, filters)?;
        check(after == none, || format!("{code}: filters left: {after:?}"))?;
    }
    // The write's own error passes through.
    let refused = handler("x", "y", 500);
    let got = PhpDieCapture.run_until_prefilters("upload_error", 400, &mut || Err(refused.clone()));
    check(got == Err(refused.clone()), || format!("{got:?}"))?;
    unchanged(php, "after")?;
    run(php, "$_POST = []; $_FILES = [];")?;
    restored(php, &before)
}

/// `$_FILES[ $field ]` as `upload_failed()` reads it: its name when it is a string (a multi-file field's array of
/// names is none), its error code; an empty or missing entry is no file.
fn case_content_helpers_uploaded_file(php: &Php, _env: &Env) -> Result<(), String> {
    let before = reset(php)?;
    let helpers = PhpContentHelpers::new(PhpShellHelpers::new(AdminHosting::default()));
    run(
        php,
        "$_FILES = [
            'one' => ['name' => '<b>a</b>.png', 'type' => '', 'tmp_name' => '', 'error' => 1, 'size' => 0],
            'many' => ['name' => ['a.png', 'b.png'], 'type' => ['', ''], 'tmp_name' => ['', ''], 'error' => [0, 0], 'size' => [1, 1]],
            'number' => ['name' => 5, 'error' => 4],
            'empty' => [],
            'text' => 'x',
        ];",
    )?;
    let file = |name: &str, error: i64| {
        Some(UploadedFile {
            name: name.into(),
            error,
        })
    };
    let got = (
        helpers.uploaded_file("one"),
        helpers.uploaded_file("many").map(|f| f.name),
        helpers.uploaded_file("number"),
        helpers.uploaded_file("empty"),
        helpers.uploaded_file("text"),
        helpers.uploaded_file("missing"),
    );
    let want = (
        file("<b>a</b>.png", 1),
        Some(String::new()),
        file("", 4),
        None,
        None,
        None,
    );
    check(got == want, || format!("{got:?}"))?;
    check(helpers.take_failure().is_none(), || "a failure".into())?;
    run(php, "$_FILES = [];")?;
    restored(php, &before)
}

// ---- ContentHelpers -------------------------------------------------------------------------------------------------

fn ports(env: &Env) -> ContentPorts {
    struct Nobody;
    impl Identity for Nobody {
        fn can(&self, _user: Option<u64>, _capability: &str, _args: &[Neutral]) -> bool {
            false
        }
    }
    env.admin.content_ports(
        Rc::new(Nobody),
        Rc::new(PhpOptions),
        Rc::new(speedyspec_admin_php::PhpMetadata),
    )
}

fn case_content_helpers_hook_args_loaded(php: &Php, _env: &Env) -> Result<(), String> {
    let before = reset(php)?;
    let helpers = PhpContentHelpers::new(PhpShellHelpers::new(AdminHosting::default()));
    run(
        php,
        "add_filter('acme_args', function (...$args) {
            return implode(' ', array_map(function ($a) {
                return is_object($a) ? 'o:' . array_values(get_object_vars($a))[0] : var_export($a, true);
            }, $args));
        }, 10, 9);
        add_action('acme_did', function (...$args) { $GLOBALS['acme_did'] = count($args); }, 10, 9);",
    )?;
    let got = helpers.apply_filters_with(
        "acme_args",
        &[
            HookArg::Value(Neutral::String("v".into())),
            HookArg::Post(5),
            HookArg::Comment(6),
            HookArg::Term(7),
            HookArg::Taxonomy("category".into()),
            HookArg::PostType("page".into()),
            HookArg::CurrentScreen,
        ],
    );
    let want = "'v' o:5 o:6 o:7 o:category o:page o:edit-post";
    check(got == Ok(Neutral::String(want.into())), || {
        format!("{got:?}")
    })?;
    let did = helpers.do_action_with("acme_did", &[HookArg::Post(1), HookArg::CurrentScreen]);
    check(did == Ok(()), || format!("{did:?}"))?;
    let count = run(php, "return $GLOBALS['acme_did'];")?;
    check(count == Value::Int(2), || format!("{count:?}"))?;
    // A callback that dies fails the call.
    run(
        php,
        "add_filter('acme_dies', function () { wp_die('Stop', '', 403); });",
    )?;
    let got = helpers.apply_filters_with("acme_dies", &[HookArg::Value(Neutral::Null)]);
    check(
        got == Err(ShellFailure::Died {
            message: "Stop".into(),
            status: 403,
        }),
        || format!("{got:?}"),
    )?;
    run(
        php,
        "remove_all_filters('acme_args'); remove_all_actions('acme_did'); remove_all_filters('acme_dies');",
    )?;
    restored(php, &before)
}

fn case_content_helpers_text_and_urls(php: &Php, _env: &Env) -> Result<(), String> {
    let before = reset(php)?;
    let helpers = PhpContentHelpers::new(PhpShellHelpers::new(AdminHosting::default()));
    let got = (
        helpers.translate("Hello"),
        helpers.translate_with_context("Post", "noun"),
        helpers.add_query_arg(
            &[("a".into(), "1".into()), ("b".into(), "two".into())],
            "http://x.test/wp-admin/edit.php?x=0",
        ),
        helpers.remove_query_arg(&["a", "x"], "http://x.test/wp-admin/edit.php?x=0&a=1&b=2"),
        helpers.current_user_id(),
        TextHelpers::admin_url(&helpers, "edit.php"),
        TextHelpers::validate_redirect(&helpers, "http://evil.test/", "fallback"),
        helpers.strip_all_tags("<b>x</b>"),
    );
    let want = (
        "Bonjour".to_owned(),
        "Post|noun".to_owned(),
        "http://x.test/wp-admin/edit.php?x=0&a=1&b=two".to_owned(),
        "http://x.test/wp-admin/edit.php?b=2".to_owned(),
        7,
        "http://x.test/wp-admin/edit.php".to_owned(),
        "fallback".to_owned(),
        "x".to_owned(),
    );
    check(got == want, || format!("{got:?}"))?;
    check(helpers.take_failure().is_none(), || "a failure".into())?;
    // A helper whose filters fail answers empty and keeps the first failure for the route.
    run(
        php,
        "add_filter('admin_url', function () { throw new RuntimeException('x'); });",
    )?;
    let url = TextHelpers::admin_url(&helpers, "edit.php");
    check(url.is_empty(), || url.clone())?;
    let failure = helpers.take_failure();
    check(matches!(failure, Some(ShellFailure::Thrown { .. })), || {
        format!("{failure:?}")
    })?;
    check(helpers.take_failure().is_none(), || "taken twice".into())?;
    run(php, "remove_all_filters('admin_url');")?;
    restored(php, &before)
}

/// A transient reads back as WordPress encodes it (`json_encode()`): an empty array is `[]` (a news feed's `items`), a
/// list a list, an associative array an object; what `set_transient` keeps round-trips, and a miss is `None`.
fn case_content_helpers_transients(php: &Php, _env: &Env) -> Result<(), String> {
    let before = reset(php)?;
    let helpers = PhpContentHelpers::new(PhpShellHelpers::new(AdminHosting::default()));
    let missing = helpers.get_transient("acme_missing");
    check(missing.is_none(), || format!("{missing:?}"))?;

    // Kept by PHP, as `wp_admin_get_dashboard_news()` keeps a feed that failed and one that is empty.
    run(
        php,
        "set_transient('acme_news', array('feeds' => array(
            array('type' => 'news', 'items' => array(), 'error' => 'A feed could not be found.', 'empty' => false),
            array('type' => 'planet', 'items' => array(array('title' => 't', 'url' => 'u')), 'error' => null, 'empty' => true),
        ), 'none' => array(), 'object' => (object) array('a' => 1)), 43200);",
    )?;
    let got = helpers.get_transient("acme_news");
    let feed = |kind: &str, items: Vec<Neutral>, error: Neutral, empty: bool| {
        Neutral::map([
            ("type", Neutral::from(kind)),
            ("items", Neutral::List(items)),
            ("error", error),
            ("empty", Neutral::Bool(empty)),
        ])
    };
    let news = Neutral::map([(
        "feeds",
        Neutral::List(vec![
            feed(
                "news",
                Vec::new(),
                Neutral::from("A feed could not be found."),
                false,
            ),
            feed(
                "planet",
                vec![Neutral::map([
                    ("title", Neutral::from("t")),
                    ("url", Neutral::from("u")),
                ])],
                Neutral::Null,
                true,
            ),
        ]),
    )]);
    let mut want = news.clone();
    if let Neutral::Map(map) = &mut want {
        map.insert("none".to_owned(), Neutral::List(Vec::new()));
        map.insert("object".to_owned(), Neutral::map([("a", Neutral::Int(1))]));
    }
    check(got.as_ref() == Some(&want), || format!("{got:?}"))?;

    // Kept from Rust: the same value comes back.
    check(helpers.set_transient("acme_rust", &news, 43200), || {
        "not set".into()
    })?;
    let expiration = run(
        php,
        "return $GLOBALS['test_transient_expirations']['acme_rust'];",
    )?;
    check(expiration == Value::Int(43200), || {
        format!("{expiration:?}")
    })?;
    let got = helpers.get_transient("acme_rust");
    check(got.as_ref() == Some(&news), || format!("{got:?}"))?;
    check(helpers.take_failure().is_none(), || "a failure".into())?;
    run(
        php,
        "unset($GLOBALS['test_transients'], $GLOBALS['test_transient_expirations']);",
    )?;
    restored(php, &before)
}

/// The Quick Draft's helpers: the user option written per user, membership of the current site, `$post_ID`, the
/// default statuses, the block editor check, `get_the_time()` (`false` is `''`, an integer its digits) and
/// `wp_trim_words()`.
fn case_content_helpers_quick_draft(php: &Php, _env: &Env) -> Result<(), String> {
    let before = reset(php)?;
    let helpers = PhpContentHelpers::new(PhpShellHelpers::new(AdminHosting::default()));
    check(
        helpers.update_user_option(7, "dashboard_quick_press_last_post_id", &Neutral::Int(12)),
        || "not written".into(),
    )?;
    let kept = run(
        php,
        "return $GLOBALS['test_user_options'][7]['dashboard_quick_press_last_post_id'];",
    )?;
    check(kept == Value::Int(12), || format!("{kept:?}"))?;
    check(helpers.is_member_of_current_blog(7), || {
        "7 is a member".into()
    })?;
    check(!helpers.is_member_of_current_blog(8), || {
        "8 is not a member".into()
    })?;
    helpers.set_post_id_global(12);
    let global = run(php, "return $GLOBALS['post_ID'];")?;
    check(global == Value::Int(12), || format!("{global:?}"))?;
    let statuses = (
        helpers.default_comment_status("post", "comment"),
        helpers.default_comment_status("post", "pingback"),
    );
    check(statuses == ("open".into(), "closed".into()), || {
        format!("{statuses:?}")
    })?;
    check(helpers.use_block_editor_for_post_type("post"), || {
        "post uses the block editor".into()
    })?;
    check(!helpers.use_block_editor_for_post_type("page"), || {
        "page does not".into()
    })?;
    let times = (
        helpers.post_time(5, "F j, Y"),
        helpers.post_time(5, "U"),
        helpers.post_time(6, "c"),
    );
    check(
        times == ("F j, Y:5".into(), "1700000000".into(), String::new()),
        || format!("{times:?}"),
    )?;
    let trimmed = helpers.trim_words("one two three", 2);
    check(trimmed == "one two&hellip;", || trimmed.clone())?;
    check(helpers.take_failure().is_none(), || "a failure".into())?;
    run(
        php,
        "unset($GLOBALS['test_user_options'], $GLOBALS['post_ID']);",
    )?;
    restored(php, &before)
}

/// The Activity widget's template tags (`get_the_title()`, `get_the_date()`, `get_the_excerpt()`, `get_the_time( 'U' )`
/// read as `is_int()` does, `get_the_author_meta( 'display_name' )`, `current_time()`, `date_i18n()`), against the
/// stand-ins.
fn case_content_helpers_activity(php: &Php, _env: &Env) -> Result<(), String> {
    let before = reset(php)?;
    let helpers = PhpContentHelpers::new(PhpShellHelpers::new(AdminHosting::default()));
    let titles = (helpers.post_title(5), helpers.post_title(6));
    check(titles == ("Post &amp; 5".into(), String::new()), || {
        format!("{titles:?}")
    })?;
    let dates = (
        helpers.post_date(5, "M jS, Y"),
        helpers.post_date(6, "M jS, Y"),
    );
    check(dates == ("M jS, Y:5".into(), String::new()), || {
        format!("{dates:?}")
    })?;
    let excerpts = (helpers.post_excerpt(5), helpers.post_excerpt(6));
    check(excerpts == ("An excerpt".into(), String::new()), || {
        format!("{excerpts:?}")
    })?;
    // An integer is a time; `false` and a numeric string are not (`is_int()`).
    let times = (
        helpers.post_timestamp(5),
        helpers.post_timestamp(6),
        helpers.post_timestamp(7),
    );
    check(times == (Some(1_700_000_000), None, None), || {
        format!("{times:?}")
    })?;
    let names = (
        helpers.author_display_name(2),
        helpers.author_display_name(3),
    );
    check(names == ("Ann".into(), String::new()), || {
        format!("{names:?}")
    })?;
    let now = (helpers.current_time("Y-m-d"), helpers.current_time("Y"));
    check(now == ("now:Y-m-d".into(), "2026".into()), || {
        format!("{now:?}")
    })?;
    let date = helpers.date_i18n("M jS", 1_700_000_000);
    check(date == "i18n:M jS:1700000000", || date.clone())?;
    check(helpers.take_failure().is_none(), || "a failure".into())?;
    restored(php, &before)
}

/// `_wp_admin_dashboard_recent_posts()`'s loop (I1): each row is built with its post as `$GLOBALS['post']`, so a
/// `the_title` callback's `get_the_ID()` sees it; the loop's actions fire in order; `wp_reset_postdata()` puts the
/// main query's post back, after a failing row too; no post fires `loop_no_results` and resets nothing.
fn case_content_helpers_post_loop(php: &Php, _env: &Env) -> Result<(), String> {
    let before = reset(php)?;
    run(
        php,
        "$GLOBALS['test_main_post'] = get_post(99);
        $GLOBALS['post'] = $GLOBALS['test_main_post'];
        $GLOBALS['test_loop_posts'] = ['future' => [5, 6]];
        add_filter('the_title', 'test_title_id');
        add_action('loop_start', 'test_loop_start');
        add_action('the_post', 'test_the_post');
        add_action('loop_end', 'test_loop_end');
        add_action('loop_no_results', 'test_loop_no_results');",
    )?;
    let helpers = PhpContentHelpers::new(PhpShellHelpers::new(AdminHosting::default()));
    let args = |status: &str| Neutral::map([("post_status", Neutral::from(status))]);
    // `started` runs once the query has posts, before the first `the_post()` (N2).
    let mut started = || {
        run(php, "$GLOBALS['test_loop_hooks'][] = 'started';")
            .map(|_| ())
            .map_err(|_| handler("acme", "started", 500))
    };
    let rows = helpers
        .post_loop(&args("future"), &mut started, &mut |id| {
            Ok(Neutral::from(format!("{id}:{}", helpers.post_title(id))))
        })
        .map_err(|e| format!("{e:?}"))?;
    check(
        rows == [Neutral::from("5:Post 5"), Neutral::from("6:Post 6")],
        || format!("{rows:?}"),
    )?;
    let seen = run(
        php,
        "return [$GLOBALS['test_title_ids'], $GLOBALS['test_loop_hooks'], $GLOBALS['post']->ID, isset($GLOBALS['_ss_admin_post_loops'])];",
    )?;
    let expected = run(
        php,
        "return [[5, 6], ['started', 'loop_start', 'the_post', 'the_post', 'loop_end'], 99, false];",
    )?;
    check(seen == expected, || format!("{seen:?}"))?;

    // A row that fails: its error is answered, the main query's post is put back all the same.
    let failed = helpers.post_loop(&args("future"), &mut || Ok(()), &mut |_| {
        Err(handler("acme", "row", 500))
    });
    check(failed == Err(handler("acme", "row", 500)), || {
        format!("{failed:?}")
    })?;
    let after = run(
        php,
        "return [$GLOBALS['post']->ID, isset($GLOBALS['_ss_admin_post_loops'])];",
    )?;
    let expected = run(php, "return [99, false];")?;
    check(after == expected, || format!("{after:?}"))?;

    // A `started` that fails: its error is answered, no post is set up, the main query's post is put back.
    run(php, "$GLOBALS['test_loop_hooks'] = [];")?;
    let failed = helpers.post_loop(
        &args("future"),
        &mut || Err(handler("acme", "started", 500)),
        &mut |_| Ok(Neutral::Null),
    );
    check(failed == Err(handler("acme", "started", 500)), || {
        format!("{failed:?}")
    })?;
    let after = run(
        php,
        "return [$GLOBALS['test_loop_hooks'], $GLOBALS['post']->ID, isset($GLOBALS['_ss_admin_post_loops'])];",
    )?;
    let expected = run(php, "return [[], 99, false];")?;
    check(after == expected, || format!("{after:?}"))?;

    // No post: `loop_no_results`, no row, `started` not run, nothing reset.
    run(
        php,
        "$GLOBALS['test_loop_hooks'] = []; $GLOBALS['post'] = get_post(7);",
    )?;
    let none = helpers
        .post_loop(
            &args("draft"),
            &mut || Err(handler("acme", "started", 500)),
            &mut |_| Ok(Neutral::Null),
        )
        .map_err(|e| format!("{e:?}"))?;
    check(none.is_empty(), || format!("{none:?}"))?;
    let after = run(
        php,
        "return [$GLOBALS['test_loop_hooks'], $GLOBALS['post']->ID];",
    )?;
    let expected = run(php, "return [['loop_no_results'], 7];")?;
    check(after == expected, || format!("{after:?}"))?;
    check(helpers.take_failure().is_none(), || "a failure".into())?;

    run(
        php,
        "remove_filter('the_title', 'test_title_id');
        remove_action('loop_start', 'test_loop_start');
        remove_action('the_post', 'test_the_post');
        remove_action('loop_end', 'test_loop_end');
        remove_action('loop_no_results', 'test_loop_no_results');
        unset($GLOBALS['test_main_post'], $GLOBALS['post'], $GLOBALS['test_loop_posts'], $GLOBALS['test_title_ids'], $GLOBALS['test_loop_hooks']);",
    )?;
    restored(php, &before)
}

/// N1: inside the loop the row's tags read the loop's own post (`$GLOBALS['post']`, the tags called with no argument,
/// as the reference calls them), not a fresh copy by id: a `the_post` callback's edit to the post's title shows, and a
/// post a `the_posts` filter put in the loop (not in the cache) is read as the filter left it. Outside the loop the
/// tags read by id.
fn case_content_helpers_post_loop_reads_loop_post(php: &Php, _env: &Env) -> Result<(), String> {
    let before = reset(php)?;
    run(
        php,
        "$GLOBALS['test_main_post'] = get_post(99);
        $GLOBALS['post'] = $GLOBALS['test_main_post'];
        $GLOBALS['test_loop_posts'] = ['publish' => [5, 6]];
        add_action('the_post', 'test_edit_loop_title');
        add_filter('the_posts', 'test_swap_loop_post');",
    )?;
    let helpers = PhpContentHelpers::new(PhpShellHelpers::new(AdminHosting::default()));
    let args = Neutral::map([("post_status", Neutral::from("publish"))]);
    let row = |id: u64| {
        format!(
            "{id}|{}|{}|{}|{}|{}|{}|{:?}",
            helpers.post_title(id),
            helpers.draft_or_post_title(id),
            helpers.permalink(id),
            helpers.edit_post_link(id, "display").unwrap_or_default(),
            helpers.post_date(id, "F"),
            helpers.post_time(id, "g:i a"),
            helpers.post_timestamp(id),
        )
    };
    let rows = helpers
        .post_loop(&args, &mut || Ok(()), &mut |id| Ok(Neutral::from(row(id))))
        .map_err(|e| format!("{e:?}"))?;
    let expected = [
        Neutral::from(
            "5|Edited Post 5|Edited Post 5|http://x.test/?p=5|http://x.test/wp-admin/post.php?post=5&amp;action=edit|F:5|g:i a:5|Some(1700000005)",
        ),
        Neutral::from(
            "42|Edited Swapped|Edited Swapped|http://x.test/?p=42|http://x.test/wp-admin/post.php?post=42&amp;action=edit|F:42|g:i a:42|Some(1700000042)",
        ),
    ];
    check(rows == expected, || format!("{rows:?}"))?;
    // Outside the loop the same tags read by id again.
    let outside = row(5);
    check(
        outside
            == "5|Post &amp; 5|Post &amp;amp; 5|http://x.test/?p=5|http://x.test/wp-admin/post.php?post=5&amp;action=edit|F:5|g:i a:5|Some(1700000000)",
        || outside.clone(),
    )?;
    check(helpers.take_failure().is_none(), || "a failure".into())?;

    run(
        php,
        "remove_action('the_post', 'test_edit_loop_title');
        remove_filter('the_posts', 'test_swap_loop_post');
        unset($GLOBALS['test_main_post'], $GLOBALS['post'], $GLOBALS['test_loop_posts']);",
    )?;
    restored(php, &before)
}

/// `enter_title_here` as the Quick Draft widget fires it (D6): the title, then the auto-draft loaded as a post
/// object (`get_post()`), which the callback reads.
fn case_apply_filters_with_post_object(php: &Php, _env: &Env) -> Result<(), String> {
    let before = reset(php)?;
    let helpers = PhpContentHelpers::new(PhpShellHelpers::new(AdminHosting::default()));
    run(
        php,
        "add_filter('enter_title_here', 'acme_title_label', 10, 2);",
    )?;
    let got = helpers.apply_filters_with(
        "enter_title_here",
        &[
            HookArg::Value(Neutral::String("Title".into())),
            HookArg::Post(5),
        ],
    );
    check(
        got == Ok(Neutral::String("Title for Post 5".into())),
        || format!("{got:?}"),
    )?;
    run(php, "remove_all_filters('enter_title_here');")?;
    // As `json_encode()` writes them: an empty array is `[]`, an empty `stdClass` `{}`.
    run(
        php,
        "add_filter('acme_empty_array', function () { return array(); });
        add_filter('acme_empty_object', function () { return new stdClass(); });",
    )?;
    let got = helpers.apply_filters_with("acme_empty_array", &[HookArg::Value(Neutral::Null)]);
    check(got == Ok(Neutral::List(Vec::new())), || format!("{got:?}"))?;
    let got = helpers.apply_filters_with("acme_empty_object", &[HookArg::Value(Neutral::Null)]);
    check(
        got == Ok(Neutral::map(Vec::<(&str, Neutral)>::new())),
        || format!("{got:?}"),
    )?;
    run(
        php,
        "remove_all_filters('acme_empty_array'); remove_all_filters('acme_empty_object');",
    )?;
    restored(php, &before)
}

/// The Dashboard widgets' helpers: `is_ssl()`, `number_format_i18n()` with decimals and PHP's `number_format()`, the
/// theme's name (escaped as `(string) $theme`, plain as `display( 'Name', false )`), the preferred core update's
/// properties, the quota (none while the check is off), the network counts, the version, `has_action()` of a named
/// callback, `network_admin_url( $path )` and `json_decode( $json, true )`.
fn case_content_helpers_dashboard_widgets(php: &Php, _env: &Env) -> Result<(), String> {
    let before = reset(php)?;
    let helpers = PhpContentHelpers::new(PhpShellHelpers::new(AdminHosting::default()));
    check(!helpers.is_ssl(), || "not over HTTPS".into())?;
    run(php, "$GLOBALS['test_ssl'] = true;")?;
    check(helpers.is_ssl(), || "over HTTPS".into())?;
    let numbers = (
        helpers.number_format_decimals(1234.567, 2),
        helpers.number_format_decimals(100.0, 0),
        helpers.number_format(75.5, 0),
    );
    check(
        numbers == ("1,234.57".into(), "100".into(), "76".into()),
        || format!("{numbers:?}"),
    )?;
    let names = (helpers.theme_name(true), helpers.theme_name(false));
    check(names == ("Ann &amp; Bo".into(), "Ann & Bo".into()), || {
        format!("{names:?}")
    })?;
    check(helpers.preferred_core_update().is_none(), || {
        "no update".into()
    })?;
    run(
        php,
        "$GLOBALS['test_core_update'] = (object) ['response' => 'upgrade', 'current' => '7.4'];",
    )?;
    let update = helpers.preferred_core_update();
    let want = Neutral::map([
        ("response", Neutral::from("upgrade")),
        ("current", Neutral::from("7.4")),
    ]);
    check(update == Some(want), || format!("{update:?}"))?;
    check(helpers.space_quota() == Some((100.0, 75.5)), || {
        format!("{:?}", helpers.space_quota())
    })?;
    run(
        php,
        "$GLOBALS['test_site_options']['upload_space_check_disabled'] = '1';",
    )?;
    check(helpers.space_quota().is_none(), || {
        "the check is off".into()
    })?;
    check(helpers.network_counts() == (12, 3), || {
        format!("{:?}", helpers.network_counts())
    })?;
    check(helpers.wp_version() == "7.3", || helpers.wp_version())?;
    check(
        !helpers.has_callback("activity_box_end", "acme_quota"),
        || "not hooked".into(),
    )?;
    run(php, "add_action('activity_box_end', 'acme_quota');")?;
    check(
        helpers.has_callback("activity_box_end", "acme_quota"),
        || "hooked".into(),
    )?;
    let url = helpers.network_admin_url_to("update-core.php");
    check(
        url == "http://x.test/wp-admin/network/update-core.php",
        || url.clone(),
    )?;
    let decoded = helpers.json_decode(r#"{"good":5,"critical":"1"}"#);
    let want = Neutral::map([("good", Neutral::Int(5)), ("critical", Neutral::from("1"))]);
    check(decoded == want, || format!("{decoded:?}"))?;
    check(helpers.json_decode("not json") == Neutral::Null, || {
        "not JSON is null".into()
    })?;
    check(helpers.take_failure().is_none(), || "a failure".into())?;
    run(
        php,
        "remove_all_actions('activity_box_end'); unset($GLOBALS['test_ssl'], $GLOBALS['test_core_update'], $GLOBALS['test_site_options']);",
    )?;
    restored(php, &before)
}

/// `sprintf()` is PHP's own: `%1$d` of `7.3` is 7, width and precision apply; a missing argument or an unknown
/// conversion throws, which is kept as the helper's failure and answers `''`. The theme is loaded once and both
/// names read from it.
fn case_content_helpers_sprintf_and_theme(php: &Php, _env: &Env) -> Result<(), String> {
    let before = reset(php)?;
    let helpers = PhpContentHelpers::new(PhpShellHelpers::new(AdminHosting::default()));
    let got = helpers.sprintf(
        "v%1$d [%2$5.3s] %3$06.2f %%",
        &[
            Neutral::from("7.3"),
            Neutral::from("Twenty"),
            Neutral::Float(4.56789),
        ],
    );
    check(got == "v7 [  Twe] 004.57 %", || got.clone())?;
    check(helpers.take_failure().is_none(), || "a failure".into())?;
    for format in ["%1$s %3$s", "WordPress %1$s %y"] {
        let got = helpers.sprintf(format, &[Neutral::from("7.3"), Neutral::from("T")]);
        check(got.is_empty(), || format!("{format}: {got}"))?;
        let failure = helpers.take_failure();
        check(matches!(failure, Some(ShellFailure::Thrown { .. })), || {
            format!("{format}: {failure:?}")
        })?;
    }
    run(php, "$GLOBALS['test_theme_loads'] = 0;")?;
    helpers.load_theme();
    let names = (helpers.theme_name(true), helpers.theme_name(false));
    check(names == ("Ann &amp; Bo".into(), "Ann & Bo".into()), || {
        format!("{names:?}")
    })?;
    let loads = run(php, "return $GLOBALS['test_theme_loads'];")?;
    check(loads == Value::Int(1), || format!("{loads:?}"))?;
    run(php, "unset($GLOBALS['test_theme_loads']);")?;
    restored(php, &before)
}

/// The Welcome panel's, the reminder's and the Screen Options' helpers: the current user's email from
/// `wp_get_current_user()`, another's from `get_userdata()`, `''` for none; `time()` is PHP's; the `hide-if-js`
/// elements removed through `WP_HTML_Processor`, HTML it does not support answered unchanged.
fn case_content_helpers_welcome_and_options(php: &Php, _env: &Env) -> Result<(), String> {
    let before = reset(php)?;
    let helpers = PhpContentHelpers::new(PhpShellHelpers::new(AdminHosting::default()));
    check(helpers.is_block_theme(), || "not a block theme".into())?;
    let url = helpers.customize_url();
    check(url == "http://x.test/wp-admin/customize.php", || {
        url.clone()
    })?;
    let emails = (
        helpers.user_email(7),
        helpers.user_email(8),
        helpers.user_email(9),
    );
    check(
        emails == ("seven@x.test".into(), "eight@x.test".into(), String::new()),
        || format!("{emails:?}"),
    )?;
    let now = helpers.now();
    let system = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_secs()).unwrap_or(0));
    check((now - system).abs() <= 5, || format!("{now} vs {system}"))?;
    let diff = helpers.human_time_diff(now + 30);
    check(diff == "30s" || diff == "29s", || diff.clone())?;
    let version = helpers.wp_get_wp_version();
    check(version == "7.3-beta2-61234", || version.clone())?;
    let label = helpers.without_hide_if_js(
        "Quick Draft <span class=\"hide-if-js\">Your Recent Drafts</span> tail",
    );
    check(label == "Quick Draft  tail", || label.clone())?;
    let kept = helpers.without_hide_if_js("<unsupported> hide-if-js");
    check(kept == "<unsupported> hide-if-js", || kept.clone())?;
    check(helpers.take_failure().is_none(), || "a failure".into())?;
    restored(php, &before)
}

fn case_content_helpers_post_types(php: &Php, _env: &Env) -> Result<(), String> {
    let before = reset(php)?;
    let helpers = PhpContentHelpers::new(PhpShellHelpers::new(AdminHosting::default()));
    let page = helpers.post_type("page");
    let want = PostTypeInfo {
        name: "page".into(),
        label: "Pages".into(),
        singular_name: "Page".into(),
        view_item: "View Page".into(),
        public: true,
        show_ui: true,
        hierarchical: true,
        caps: [
            ("edit_post".to_owned(), "edit_page".to_owned()),
            ("edit_posts".to_owned(), "edit_pages".to_owned()),
        ]
        .into_iter()
        .collect(),
        supports: vec!["title".into(), "page-attributes".into()],
    };
    check(page.as_ref() == Some(&want), || format!("{page:?}"))?;
    check(helpers.post_type("nope").is_none(), || "nope".into())?;
    let names: Vec<String> = helpers.post_types().into_iter().map(|t| t.name).collect();
    check(names == ["post", "page"], || format!("{names:?}"))?;
    restored(php, &before)
}

fn case_content_helpers_quick_edit_reads(php: &Php, _env: &Env) -> Result<(), String> {
    let before = reset(php)?;
    let helpers = PhpContentHelpers::new(PhpShellHelpers::new(AdminHosting::default()));
    let got = (
        helpers.esc_html("A & <b>'q'</b>"),
        helpers.mysql2date("d", "2026-01-02 03:04:05", false),
        helpers.mysql2date("Y", "2026-01-02 03:04:05", true),
        helpers.html_excerpt("Hello world", 5, "..."),
        helpers.post_status_exists("publish"),
        helpers.post_status_exists("nope"),
        helpers.edit_post_link(5, "raw"),
        helpers.edit_post_link(5, "display"),
        helpers.edit_post_link(6, "raw"),
    );
    let want = (
        "A &amp; &lt;b&gt;&#039;q&#039;&lt;/b&gt;".to_owned(),
        "02".to_owned(),
        "i18n:2026".to_owned(),
        "Hello...".to_owned(),
        true,
        false,
        Some("http://x.test/wp-admin/post.php?post=5&action=edit".to_owned()),
        Some("http://x.test/wp-admin/post.php?post=5&amp;action=edit".to_owned()),
        None,
    );
    check(got == want, || format!("{got:?}"))?;
    let urls = (
        helpers.esc_url_raw("http://x.test/a b.png"),
        helpers.esc_url_raw("javascript:alert(1)"),
    );
    check(
        urls == ("http://x.test/a%20b.png".to_owned(), String::new()),
        || format!("{urls:?}"),
    )?;
    check(helpers.take_failure().is_none(), || "a failure".into())?;
    restored(php, &before)
}

fn case_content_helpers_term_texts(php: &Php, _env: &Env) -> Result<(), String> {
    let before = reset(php)?;
    let helpers = PhpContentHelpers::new(PhpShellHelpers::new(AdminHosting::default()));
    let got = (
        helpers.kses_post("<b>a</b><script>x</script>"),
        helpers.sanitize_key("Edit-Tags Ö_1"),
    );
    let want = ("<b>a</b>x".to_owned(), "edit-tags_1".to_owned());
    check(got == want, || format!("{got:?}"))?;
    check(helpers.take_failure().is_none(), || "a failure".into())?;
    restored(php, &before)
}

/// `with_global_comment` makes the row's comment `$GLOBALS['comment']` while the build runs, and puts the previous one
/// back after, even when the build left another there (as `_wp_dashboard_recent_comments_row()` does).
fn case_content_helpers_global_comment(php: &Php, _env: &Env) -> Result<(), String> {
    let before = reset(php)?;
    let helpers = PhpContentHelpers::new(PhpShellHelpers::new(AdminHosting::default()));
    run(
        php,
        "$GLOBALS['comment'] = (object) ['comment_ID' => '99'];",
    )?;
    let mut seen = None;
    let built = helpers.with_global_comment(7, &mut || {
        seen = Some(run(php, "return $GLOBALS['comment']->comment_ID;"));
        run(php, "$GLOBALS['comment'] = (object) ['comment_ID' => '8'];")
            .map_err(|_| AdminError::Unavailable { area: "x".into() })?;
        Ok(Neutral::from("built"))
    });
    check(built == Ok(Neutral::from("built")), || format!("{built:?}"))?;
    check(seen == Some(Ok(Value::Str("7".into()))), || {
        format!("{seen:?}")
    })?;
    let after = run(php, "return $GLOBALS['comment']->comment_ID;")?;
    check(after == Value::Str("99".into()), || format!("{after:?}"))?;
    check(helpers.take_failure().is_none(), || "a failure".into())?;
    run(php, "unset( $GLOBALS['comment'] );")?;
    restored(php, &before)
}

fn case_content_helpers_comment_texts(php: &Php, _env: &Env) -> Result<(), String> {
    let before = reset(php)?;
    let helpers = PhpContentHelpers::new(PhpShellHelpers::new(AdminHosting::default()));
    let got = (
        helpers.translate_plural("%s Comment", "%s Comments", 1),
        helpers.translate_plural("%s Comment", "%s Comments", 2),
        helpers.translate_plural_with_context("a", "b", 3, "comments"),
        helpers.number_format_i18n(1234567),
        helpers.permalink(5),
        helpers.permalink(6),
        helpers.is_internal_link("http://x.test/a"),
        helpers.is_internal_link("http://elsewhere.test/"),
        helpers.user_option("comments_list_mode"),
        helpers.user_option("nope"),
    );
    let want = (
        "%s Comment".to_owned(),
        "%s Comments".to_owned(),
        "b|comments".to_owned(),
        "1,234,567".to_owned(),
        "http://x.test/?p=5".to_owned(),
        String::new(),
        true,
        false,
        Some("excerpt".to_owned()),
        None,
    );
    check(got == want, || format!("{got:?}"))?;
    // `_wp_admin_hook_has_other_callbacks()` with no core callbacks: anything hooked.
    check(
        !helpers.hook_has_other_callbacks("comment_row_actions"),
        || "hooked before a callback".into(),
    )?;
    run(
        php,
        "add_filter('comment_row_actions', 'acme_quicktags', 10, 2);",
    )?;
    check(
        helpers.hook_has_other_callbacks("comment_row_actions"),
        || "the callback is not seen".into(),
    )?;
    run(
        php,
        "remove_filter('comment_row_actions', 'acme_quicktags', 10);",
    )?;
    // `_wp_admin_hook_has_other_callbacks( $hook, $core )`: core's callbacks, named as `_wp_admin_callback_name()`
    // names them, do not count.
    check(
        !helpers.has_other_callbacks("activity_box_end", &[]),
        || "nothing hooked".into(),
    )?;
    run(php, "add_action('activity_box_end', 'wp_dashboard_quota');")?;
    check(
        !helpers.has_other_callbacks("activity_box_end", &["wp_dashboard_quota"]),
        || "core's callback counted".into(),
    )?;
    check(helpers.has_other_callbacks("activity_box_end", &[]), || {
        "a callback not named core's is another".into()
    })?;
    run(php, "add_action('activity_box_end', function () {}, 5);")?;
    check(
        helpers.has_other_callbacks("activity_box_end", &["wp_dashboard_quota"]),
        || "the closure is not seen".into(),
    )?;
    run(php, "remove_all_actions('activity_box_end');")?;
    // The classic `ajaxurl`, as the shell's helpers give it (absolute here: this stand-in WordPress has no
    // `site_url()`, so the site's origin is unknown).
    let ajax = helpers.ajax_url();
    check(ajax == "http://x.test/wp-admin/admin-ajax.php", || {
        ajax.clone()
    })?;
    // Quicktags: core's defaults, then the filters.
    let settings = helpers.quicktags_settings("replycontent", "strong,em");
    let want = Neutral::map([
        ("id", Neutral::from("replycontent")),
        ("buttons", Neutral::from("strong,em")),
    ]);
    check(settings == want, || format!("{settings:?}"))?;
    run(
        php,
        "add_filter('quicktags_settings', 'acme_quicktags', 10, 2);",
    )?;
    let settings = helpers.quicktags_settings("replycontent", "");
    run(
        php,
        "remove_filter('quicktags_settings', 'acme_quicktags', 10);",
    )?;
    let want = Neutral::map([
        ("id", Neutral::from("replycontent")),
        (
            "buttons",
            Neutral::from("strong,em,link,block,del,ins,img,ul,ol,li,code,more,close"),
        ),
        ("seen", Neutral::from("replycontent")),
    ]);
    check(settings == want, || format!("{settings:?}"))?;
    // `wp_editor_settings` turning Quicktags off: `array()`, `[]` in JSON.
    run(
        php,
        "add_filter('wp_editor_settings', 'acme_no_quicktags');
        function acme_no_quicktags($settings) { $settings['quicktags'] = false; return $settings; }",
    )?;
    let settings = helpers.quicktags_settings("replycontent", "");
    run(
        php,
        "remove_filter('wp_editor_settings', 'acme_no_quicktags');",
    )?;
    check(settings == Neutral::List(Vec::new()), || {
        format!("{settings:?}")
    })?;
    // Without a classic environment the build runs as it is; what it prints is discarded.
    let built = helpers.enter_screen("dashboard", &mut || {
        run(php, "echo 'printed';").map_err(|_| AdminError::Unavailable { area: "x".into() })?;
        Ok(Neutral::from("built"))
    });
    check(built == Ok(Neutral::from("built")), || format!("{built:?}"))?;
    check(helpers.take_failure().is_none(), || "a failure".into())?;
    restored(php, &before)
}

// ---- content_ports --------------------------------------------------------------------------------------------------

struct NoLocks;

impl PostLocks for NoLocks {
    fn check(&self, _post_id: i64) -> Result<Option<u64>, PostError> {
        Ok(None)
    }

    fn set(&self, _post_id: i64) -> Result<Option<(i64, u64)>, PostError> {
        Ok(None)
    }
}

struct FixedNonces;

impl Nonces for FixedNonces {
    fn create(&self, _action: &str) -> String {
        "n".into()
    }

    fn verify(&self, _nonce: &str, _action: &str) -> Option<u8> {
        None
    }
}

fn case_content_ports_unbound(php: &Php, env: &Env) -> Result<(), String> {
    reset(php)?;
    let p = ports(env);
    let unbound = [
        ("nonces", p.nonces.is_none()),
        ("profiles", p.profiles.is_none()),
        ("users", p.users.is_none()),
        ("avatars", p.avatars.is_none()),
        ("posts", p.posts.is_none()),
        ("post_writes", p.post_writes.is_none()),
        ("post_query", p.post_query.is_none()),
        ("post_editing", p.post_editing.is_none()),
        ("post_locks", p.post_locks.is_none()),
        ("taxonomies", p.taxonomies.is_none()),
        ("terms", p.terms.is_none()),
        ("term_writes", p.term_writes.is_none()),
        ("list_tables", p.list_tables.is_none()),
        ("comments", p.comments.is_none()),
        ("comment_writes", p.comment_writes.is_none()),
        ("comment_templates", p.comment_templates.is_none()),
        ("bookmarks", p.bookmarks.is_none()),
        ("bookmark_writes", p.bookmark_writes.is_none()),
    ];
    check(unbound.iter().all(|(_, none)| *none), || {
        format!("bound without a binding: {unbound:?}")
    })?;
    check(!p.multisite, || "multisite".into())?;
    // Bound, a port resolves (at the contracts' keys); resolved per call, so a binding made later is seen.
    let locks: Rc<dyn PostLocks> = Rc::new(NoLocks);
    env.container
        .singleton_port::<dyn PostLocks>(POST_LOCKS, move |_, _| Ok(locks.clone()));
    let nonces: Rc<dyn Nonces> = Rc::new(FixedNonces);
    env.container
        .singleton_port::<dyn Nonces>(NONCES, move |_, _| Ok(nonces.clone()));
    let p = ports(env);
    check(p.post_locks.is_some() && p.nonces.is_some(), || {
        "the bound ports did not resolve".into()
    })?;
    check(p.posts.is_none() && p.post_writes.is_none(), || {
        "posts bound".into()
    })?;
    // The adapters behind the always-bound ports are the PHP ones: a die is captured, a filter fires.
    let got = p.die_capture.run("x_died", 400, &mut || {
        run(php, "wp_die('No');").map_err(php_failed)?;
        Ok(Neutral::Null)
    });
    check(got == Err(handler("x_died", "No", 400)), || {
        format!("{got:?}")
    })?;
    let screens = p.answers.screens(AnswerFamily::Post, POST_CORE);
    check(screens == Ok(vec!["edit-posts".into()]), || {
        format!("{screens:?}")
    })?;
    check(p.helpers.current_user_id() == 7, || "helpers".into())
}

/// `wp_date()` in the zone named, as PHP formats it (its `wp_date` filter given the zone), `wp_timezone()`'s name,
/// and `get_user_option()` as PHP gives it (an array a map, `false` for none).
fn case_wp_date_matches_php(php: &Php, _env: &Env) -> Result<(), String> {
    let before = reset(php)?;
    let helpers = PhpContentHelpers::new(PhpShellHelpers::new(AdminHosting::default()));
    // 2031-03-04 18:00:00 UTC.
    let at = 1_930_413_600;
    let php_formatted = run(
        php,
        &format!(
            "return ( new DateTimeImmutable( '@{at}' ) )->setTimezone( new DateTimeZone( 'Asia/Tokyo' ) )->format( 'l, M j, Y' );"
        ),
    )?;
    let got = helpers.wp_date("l, M j, Y", at, "Asia/Tokyo");
    check(Value::Str(got.clone()) == php_formatted, || {
        format!("{got:?} vs {php_formatted:?}")
    })?;
    check(got == "Wednesday, Mar 5, 2031", || got.clone())?;
    let offset = helpers.wp_date("Y-m-d H:i", at, "+05:45");
    check(offset == "2031-03-04 23:45", || offset.clone())?;
    run(
        php,
        "add_filter('wp_date', function ($date, $format, $timestamp, $zone) { return $date . '|' . $zone->getName(); }, 10, 4);",
    )?;
    let filtered = helpers.wp_date("Y", at, "America/Chicago");
    check(filtered == "2031|America/Chicago", || filtered.clone())?;
    run(php, "remove_all_filters('wp_date');")?;
    check(helpers.site_timezone() == "+05:45", || {
        helpers.site_timezone()
    })?;
    let saved = helpers.get_user_option("community-events-location");
    let want = Neutral::map([
        ("ip", Neutral::from("203.0.113.0")),
        ("description", Neutral::from("Chicago")),
    ]);
    check(saved == want, || format!("{saved:?}"))?;
    let none = helpers.get_user_option("acme_none");
    check(none == Neutral::Bool(false), || format!("{none:?}"))?;
    check(helpers.take_failure().is_none(), || "a failure".into())?;
    restored(php, &before)
}

const CASES: &[(&str, Case)] = &[
    ("wp_date_matches_php", case_wp_date_matches_php),
    ("answer_builders_core_kept", case_answer_builders_core_kept),
    (
        "answer_builders_plugin_screen",
        case_answer_builders_plugin_screen,
    ),
    (
        "answer_builders_plugin_replaces_core",
        case_answer_builders_plugin_replaces_core,
    ),
    (
        "answer_builders_plugin_failures",
        case_answer_builders_plugin_failures,
    ),
    ("die_capture_status", case_die_capture_status),
    (
        "die_capture_passes_the_rest_through",
        case_die_capture_passes_the_rest_through,
    ),
    (
        "die_capture_hooked_dies_read_as_direct",
        case_die_capture_hooked_dies_read_as_direct,
    ),
    (
        "die_capture_until_prefilters",
        case_die_capture_until_prefilters,
    ),
    (
        "content_helpers_hook_args_loaded",
        case_content_helpers_hook_args_loaded,
    ),
    (
        "content_helpers_text_and_urls",
        case_content_helpers_text_and_urls,
    ),
    (
        "content_helpers_post_types",
        case_content_helpers_post_types,
    ),
    (
        "content_helpers_welcome_and_options",
        case_content_helpers_welcome_and_options,
    ),
    (
        "apply_filters_with_post_object",
        case_apply_filters_with_post_object,
    ),
    (
        "content_helpers_dashboard_widgets",
        case_content_helpers_dashboard_widgets,
    ),
    (
        "content_helpers_sprintf_and_theme",
        case_content_helpers_sprintf_and_theme,
    ),
    (
        "content_helpers_transients",
        case_content_helpers_transients,
    ),
    (
        "content_helpers_quick_draft",
        case_content_helpers_quick_draft,
    ),
    ("content_helpers_activity", case_content_helpers_activity),
    ("content_helpers_post_loop", case_content_helpers_post_loop),
    (
        "content_helpers_post_loop_reads_loop_post",
        case_content_helpers_post_loop_reads_loop_post,
    ),
    (
        "content_helpers_quick_edit_reads",
        case_content_helpers_quick_edit_reads,
    ),
    (
        "content_helpers_uploaded_file",
        case_content_helpers_uploaded_file,
    ),
    (
        "content_helpers_term_texts",
        case_content_helpers_term_texts,
    ),
    (
        "content_helpers_comment_texts",
        case_content_helpers_comment_texts,
    ),
    (
        "content_helpers_global_comment",
        case_content_helpers_global_comment,
    ),
    // Last: it binds ports in the shared container.
    ("content_ports_unbound", case_content_ports_unbound),
];

fn main() -> ExitCode {
    let container = Rc::new(Container::new());
    let hooks = WpHooksArea::new(container.clone(), Rc::new(MemoryHookStore::new()));
    let admin = AdminArea::new(container.clone(), Rc::new(|_| Value::Null));
    let areas: Vec<Rc<dyn NativeArea>> = vec![Rc::new(hooks), Rc::new(admin.clone())];
    let php = match Php::boot(BootOptions {
        hooks: Rc::new(MemoryHooks::new()),
        preload: &[],
        areas,
        strip_native_under: Vec::new(),
    }) {
        Ok(php) => php,
        Err(err) => {
            println!("FAILED: boot: {err}");
            return ExitCode::FAILURE;
        }
    };
    let env = Env { container, admin };
    let mut failed = 0;
    for (name, case) in CASES {
        match case(&php, &env) {
            Ok(()) => println!("ok: {name}"),
            Err(why) => {
                failed += 1;
                println!("FAILED: {name}: {why}");
            }
        }
    }
    drop(php);
    if failed == 0 {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}

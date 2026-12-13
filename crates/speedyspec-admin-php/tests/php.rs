//! The admin route API's PHP functions, native over the Rust registries, and WordPress's admin menu functions
//! keeping WordPress's globals, hook names and return values.
//!
//! PHP boots once per process, so this file has its own `main()` (`harness = false`).

use std::cell::Cell;
use std::collections::BTreeMap;
use std::process::ExitCode;
use std::rc::Rc;

use speedyspec_admin_contracts::{
    AdminCall, AdminError, AdminPage, AdminPath, AdminReply, ComponentId, MenuSource, PageData,
    PageDataSource, PageRegistry, RouteRegistry,
};
use speedyspec_admin_php::{AdminArea, AdminHosting, PhpShellHelpers};
use speedyspec_admin_shell::ShellHelpers;
use speedyspec_container::Container;
use speedyspec_hooks::{Key, Value};
use speedyspec_hooks_memory::MemoryHooks;
use speedyspec_php::{BootOptions, NativeArea, Php};
use speedyspec_wp_hooks_memory::MemoryHookStore;
use speedyspec_wp_hooks_php::WpHooksArea;

/// The WordPress functions the admin functions call, as small stand-ins (the runtime has WordPress's own).
const WORDPRESS: &str = r#"
$GLOBALS['caps'] = ['read' => true, 'manage_options' => true, 'upload_files' => true];
class Fake_Rest_Request implements ArrayAccess {
    public function __construct(private string $route, private array $params) {}
    public function get_route() { return $this->route; }
    public function offsetExists(mixed $key): bool { return isset($this->params[$key]); }
    public function offsetGet(mixed $key): mixed { return $this->params[$key] ?? null; }
    public function offsetSet(mixed $key, mixed $value): void { $this->params[$key] = $value; }
    public function offsetUnset(mixed $key): void { unset($this->params[$key]); }
}
function make_fake_request($route, $params) { return new Fake_Rest_Request($route, $params); }
function __($text, $domain = 'default') { return $text; }
function esc_html($text) { return htmlspecialchars($text, ENT_QUOTES); }
function esc_url($url) { return $url; }
function _doing_it_wrong($function_name, $message, $version) { $GLOBALS['wrong'][] = "$function_name|$message|$version"; }
function current_user_can($capability) { return !empty($GLOBALS['caps'][$capability]); }
function plugin_basename($file) { return trim($file, '/'); }
function sanitize_title($title) { return strtolower(preg_replace('/[^A-Za-z0-9]+/', '-', strip_tags($title))); }
function sanitize_html_class($class) { return preg_replace('/[^A-Za-z0-9_-]/', '', $class); }
function set_url_scheme($url) { return $url; }
function admin_url($path = '') { return 'http://x.test/wp-admin/' . $path; }
function add_query_arg(...$a) {
    if (is_array($a[0])) { $url = $a[1]; foreach ($a[0] as $k => $v) { $url .= (str_contains($url, '?') ? '&' : '?') . (is_array($v) ? http_build_query([$k => $v]) : $k . '=' . $v); } return $url; }
    return $a[2] . (str_contains($a[2], '?') ? '&' : '?') . $a[0] . '=' . $a[1];
}
function get_current_user_id() { return $GLOBALS['user_id'] ?? 1; }
function is_user_logged_in() { return get_current_user_id() > 0; }
function post_type_exists($post_type) { return in_array($post_type, ['post', 'page'], true); }
function __return_true() { return true; }
function wp_redirect($location, $status = 302) { $location = apply_filters('wp_redirect', $location, $status); if (!$location) { return false; } $GLOBALS['redirected'] = $location; return true; }
function is_multisite() { return !empty($GLOBALS['multisite']); }
function validate_file($file) { return preg_match('/\.\.|[\\\/:]/', $file) ? 1 : 0; }
function wp_strip_all_tags($text) { return trim(strip_tags($text)); }
function wp_validate_redirect($location, $fallback = '') { return 'x.test' === parse_url($location, PHP_URL_HOST) ? $location : $fallback; }
function remove_query_arg($key, $query = false) { [$base, $q] = array_pad(explode('?', $query, 2), 2, ''); parse_str($q, $args); foreach ((array) $key as $k) { unset($args[$k]); } return $args ? $base . '?' . http_build_query($args) : $base; }
function wp_removable_query_args() { return ['message']; }
function wp_unslash($value) { return $value; }
function _x($text, $context, $domain = 'default') { return $text; }
function _n($single, $plural, $number, $domain = 'default') { return 1 == $number ? $single : $plural; }
function esc_attr($text) { return htmlspecialchars($text, ENT_QUOTES); }
function absint($number) { return abs((int) $number); }
function number_format_i18n($number, $decimals = 0) { return number_format((float) $number, $decimals); }
function is_main_site() { return empty($GLOBALS['not_main_site']); }
function get_site() { return (object) ['deleted' => '0']; }
function get_transient($name) { return $GLOBALS['transients'][$name] ?? false; }
function wp_count_comments() { return (object) ['moderated' => $GLOBALS['moderated'] ?? 0, 'approved' => 0]; }
function wp_get_update_data() { return ['counts' => ($GLOBALS['update_counts'] ?? []) + ['plugins' => 0, 'themes' => 0, 'wordpress' => 0, 'translations' => 0, 'total' => 0], 'title' => '']; }
function wp_is_block_theme() { return !empty($GLOBALS['block_theme']); }
function current_theme_supports($feature) { return !empty($GLOBALS['theme_supports'][$feature]); }
function wp_theme_has_theme_json() { return !empty($GLOBALS['theme_json']); }
function wp_is_valid_icon_name($name) { return false; }
function get_post_types($args = [], $output = 'names') {
    $found = [];
    foreach ($GLOBALS['test_post_types'] ?? [] as $name => $type) {
        $match = true;
        foreach ($args as $k => $v) { $match = $match && isset($type->$k) && $type->$k == $v; }
        if ($match) { $found[$name] = $name; }
    }
    return $found;
}
function get_post_type_object($name) { return $GLOBALS['test_post_types'][$name] ?? null; }
function get_taxonomies($args = [], $output = 'names') { return $GLOBALS['test_taxonomies'] ?? []; }
function get_taxonomies_for_attachments($output = 'names') { return array_filter($GLOBALS['test_taxonomies'] ?? [], fn ($t) => in_array('attachment', (array) $t->object_type, true)); }
/* Test helpers: a post type, a taxonomy and a core screen as SpeedySpec registers them. */
function test_post_type($name, $args = []) {
    $title = ucfirst($name);
    $type = (object) array_merge(['name' => $name, 'show_ui' => true, '_builtin' => false, 'show_in_menu' => true, 'menu_position' => null, 'menu_icon' => null], $args);
    $type->labels = (object) ['menu_name' => "{$title}s", 'all_items' => "All {$title}s", 'add_new_item' => "Add {$title}"];
    $type->cap = (object) ['edit_posts' => $args['edit_posts'] ?? "edit_{$name}s", 'create_posts' => $args['edit_posts'] ?? "edit_{$name}s"];
    $GLOBALS['test_post_types'][$name] = $type;
}
function test_taxonomy($name, $object_type, $args = []) {
    $taxonomy = (object) array_merge(['name' => $name, 'object_type' => $object_type, 'show_ui' => true, 'show_in_menu' => true], $args);
    $taxonomy->labels = (object) ['menu_name' => $args['menu_name'] ?? ucfirst($name)];
    $taxonomy->cap = (object) ['manage_terms' => 'manage_categories'];
    $GLOBALS['test_taxonomies'][$name] = $taxonomy;
}
function test_core($path, $label, $parent = null, $position = null) {
    $menu = ['label' => $label, 'parent' => $parent];
    if (null !== $position) { $menu['position'] = $position; }
    return register_admin_page($path, ['title' => $label, 'capability' => 'read', 'component' => 'core/' . sanitize_title($path), 'menu' => $menu]);
}
"#;

#[path = "php/menu_php.rs"]
mod menu_php;

#[path = "php/hosting.rs"]
mod hosting;

#[path = "php/bearer.rs"]
mod bearer;

#[path = "php/shell.rs"]
mod shell;

type Case = fn(&Php, &AdminArea) -> Result<(), String>;

const CASES: &[(&str, Case)] = &[
    ("functions_declared", case_functions_declared),
    ("register_admin_page_round_trip", case_register_round_trip),
    ("register_admin_page_invalid", case_register_invalid),
    (
        "register_admin_page_menu_current_without_menu",
        case_register_menu_current_without_menu,
    ),
    (
        "register_admin_page_needs_module_outside_core",
        case_register_needs_module,
    ),
    ("plugin_page_data_callback", case_data_callback),
    (
        "data_callback_gets_rest_request",
        case_data_callback_gets_rest_request,
    ),
    (
        "data_callback_throwing_gives_empty",
        case_data_callback_throwing_gives_empty,
    ),
    (
        "data_callback_list_gives_empty_and_doing_it_wrong",
        case_data_callback_list_gives_empty_and_doing_it_wrong,
    ),
    (
        "data_callback_redirect_object",
        case_data_callback_redirect_object,
    ),
    (
        "data_callback_error_text_not_in_body",
        case_data_callback_error_text_not_in_body,
    ),
    (
        "data_callback_output_is_discarded",
        case_data_callback_output_discarded,
    ),
    (
        "data_callback_logs_with_wp_debug",
        case_data_callback_logs_with_wp_debug,
    ),
    ("page_redirect_class", case_page_redirect_class),
    (
        "prepared_release_keeps_the_native_redirect_class",
        case_prepared_release_redirect_class,
    ),
    (
        "cannot_redeclare_after_release_prep",
        case_cannot_redeclare_after_release_prep,
    ),
    ("capability_callback_filters", case_capability_callback),
    (
        "rust_page_data_kept_without_a_data_callback",
        case_rust_page_data_kept,
    ),
    (
        "rust_page_data_kept_with_a_null_data_callback",
        case_rust_page_data_kept_with_null,
    ),
    (
        "rust_page_data_replaced_by_a_data_callback",
        case_rust_page_data_replaced,
    ),
    (
        "php_page_data_not_kept_without_a_data_callback",
        case_php_page_data_not_kept,
    ),
    ("unregister_admin_page", case_unregister),
    ("redirect_target_from_php", case_redirect_target),
    ("redirect_target_keeps_bytes", case_redirect_target_bytes),
    ("help_tabs", case_help_tabs),
    ("help_tab_path_names_another_area", case_help_tab_other_area),
    ("replacements_and_slots", case_replacements_and_slots),
    ("add_menu_page_hookname", case_add_menu_page),
    (
        "add_menu_page_position_collision",
        case_menu_position_collision,
    ),
    (
        "add_menu_page_non_numeric_position",
        case_menu_position_non_numeric,
    ),
    ("add_submenu_before_parent", case_submenu_before_parent),
    (
        "add_submenu_without_capability",
        case_submenu_without_capability,
    ),
    ("add_submenu_position", case_submenu_position),
    ("wrappers_use_their_parent", case_wrappers),
    ("remove_menu_page", case_remove_menu_page),
    ("remove_submenu_page", case_remove_submenu_page),
    ("menu_page_url", case_menu_page_url),
    ("get_plugin_page_hook", case_get_plugin_page_hook),
    ("admin_menu_fires_once", case_admin_menu_once),
    ("classic_and_pages_merge", case_classic_and_pages_merge),
    ("count_bubble", case_count_bubble),
    ("separators_skipped", case_separators_skipped),
    (
        "orphan_submenu_under_registered_parent",
        case_orphan_submenu,
    ),
    (
        "admin_menu_not_refired_after_did_action",
        case_admin_menu_not_refired,
    ),
    ("menu_order_filter_applies", case_menu_order_filter),
    ("submenu_natcase_sorted", case_natcase_sorted),
    ("globals_restored_after_menu", case_globals_restored),
    ("entity_paths_decoded", case_entity_paths_decoded),
    (
        "user_can_access_admin_page_matches_wordpress",
        case_user_can_access,
    ),
    ("plugin_page_hook_for_add_menu_page", case_plugin_page_hook),
    (
        "register_admin_page_accepts_reference_paths",
        case_register_reference_paths,
    ),
    (
        "help_tab_priority_null_or_text_is_zero",
        case_help_tab_priority_zero,
    ),
    ("screen_callbacks_stored", case_screen_callbacks_stored),
    ("screen_callback_gets_args", case_screen_callback_gets_args),
    ("component_is_any_string", case_component_is_any_string),
    ("menu_label_unset_is_none", case_menu_label_unset_is_none),
    ("resolve_legacy_core_screen", case_resolve_legacy),
    (
        "page_screen_and_menu_refusal",
        case_page_screen_and_menu_refusal,
    ),
    ("importer_screen_answers", case_importer_screen),
    (
        "importer_registered_on_admin_init",
        case_importer_on_admin_init,
    ),
    ("admin_init_fired_once_after_menu", case_admin_init_once),
    (
        "admin_init_left_to_a_plugin_screen",
        case_admin_init_deferred,
    ),
    (
        "served_menu_order_filter_with_native_pages",
        case_served_menu_order,
    ),
    ("served_natcase_order", case_served_natcase),
    (
        "served_native_positions_after_the_tree",
        case_served_positions,
    ),
    (
        "served_integer_positions_only",
        case_served_integer_positions,
    ),
    (
        "served_orphan_registered_child_top_level",
        case_served_orphan_child,
    ),
    (
        "admin_init_redirect_guarded",
        case_admin_init_redirect_guarded,
    ),
    (
        "core_page_data_filter_keeps_rust_site_data",
        case_core_page_data_filter,
    ),
    (
        "after_switch_theme_redirect_answers_admin_init_redirect",
        case_after_switch_theme_redirect,
    ),
    (
        "after_switch_theme_guard_discards_output_and_ends",
        case_after_switch_theme_returns,
    ),
    (
        "after_switch_theme_unguarded_outside_the_admin_api",
        case_after_switch_theme_elsewhere,
    ),
    (
        "after_switch_theme_guarded_on_rest_paths",
        case_after_switch_theme_rest_paths,
    ),
    (
        "after_switch_theme_unguarded_for_a_non_string_rest_route",
        case_after_switch_theme_non_string_route,
    ),
    (
        "after_switch_theme_defers_to_the_wordpress_pair",
        case_after_switch_theme_wordpress_pair,
    ),
    (
        "editor_sees_plugin_page_under_settings",
        case_editor_plugin_page_under_settings,
    ),
    ("users_profile_back_compat", case_users_profile_back_compat),
    (
        "plugin_cpt_top_level_menu",
        menu_php::plugin_cpt_top_level_menu,
    ),
    (
        "cpt_position_search_avoids_core_positions",
        menu_php::cpt_position_search_avoids_core_positions,
    ),
    ("cpt_taxonomy_submenus", menu_php::cpt_taxonomy_submenus),
    (
        "attachment_taxonomies_under_media",
        menu_php::attachment_taxonomies_under_media,
    ),
    (
        "appearance_header_background_links",
        menu_php::appearance_header_background_links,
    ),
    (
        "customize_block_theme_hidden",
        menu_php::customize_block_theme_hidden,
    ),
    (
        "menus_widgets_by_theme_support",
        menu_php::menus_widgets_by_theme_support,
    ),
    ("one_site_editor_entry", menu_php::one_site_editor_entry),
    ("theme_editor_last", menu_php::theme_editor_last),
    (
        "plugin_editor_under_tools_on_block_theme",
        menu_php::plugin_editor_under_tools_on_block_theme,
    ),
    (
        "multisite_only_items_hidden_on_single_site",
        menu_php::multisite_only_items_hidden_on_single_site,
    ),
    ("comments_count_bubble", menu_php::comments_count_bubble),
    ("updates_count_bubble", menu_php::updates_count_bubble),
    (
        "site_health_count_bubble",
        menu_php::site_health_count_bubble,
    ),
    (
        "posts_menu_uses_post_type_cap",
        menu_php::posts_menu_uses_post_type_cap,
    ),
    (
        "cpt_menu_without_core_pages",
        menu_php::cpt_menu_without_core_pages,
    ),
    (
        "full_menu_for_an_administrator",
        menu_php::full_menu_for_an_administrator,
    ),
    ("full_menu_for_an_editor", menu_php::full_menu_for_an_editor),
    (
        "menu_functions_missing_is_an_error",
        menu_php::menu_functions_missing_is_an_error,
    ),
    (
        "add_user_under_profile_without_list_users",
        menu_php::add_user_under_profile_without_list_users,
    ),
    (
        "several_set_cookie_lines_served",
        shell::several_set_cookie_lines_served,
    ),
    (
        "admin_routes_never_batchable",
        shell::admin_routes_never_batchable,
    ),
    (
        "shell_hooks_surface_throws_and_dies",
        shell::shell_hooks_surface_throws_and_dies,
    ),
    (
        "screen_preference_helpers",
        shell::screen_preference_helpers,
    ),
    (
        "now_reads_the_admin_clock",
        shell::now_reads_the_admin_clock,
    ),
    ("translation_helpers", shell::translation_helpers),
    (
        "php_metadata_through_wordpress",
        shell::php_metadata_through_wordpress,
    ),
    ("bearer_sets_user_on_rest", bearer::bearer_sets_user_on_rest),
    ("bearer_ignored_off_rest", bearer::bearer_ignored_off_rest),
    (
        "bad_bearer_401_invalid_session",
        bearer::bad_bearer_401_invalid_session,
    ),
    ("bearer_needs_no_nonce", bearer::bearer_needs_no_nonce),
    (
        "bearer_with_tokens_unbound_401",
        bearer::bearer_with_tokens_unbound_401,
    ),
    (
        "bearer_from_redirect_header",
        bearer::bearer_from_redirect_header,
    ),
    (
        "bearer_status_never_carries_over",
        bearer::bearer_status_never_carries_over,
    ),
    ("admin_url_uses_base", hosting::admin_url_uses_base),
    (
        "admin_url_ignores_disallowed_base",
        hosting::admin_url_ignores_disallowed_base,
    ),
    (
        "network_admin_url_uses_base",
        hosting::network_admin_url_uses_base,
    ),
    (
        "base_cleared_next_request",
        hosting::base_cleared_next_request,
    ),
    (
        "allowed_http_origins_has_list",
        hosting::allowed_http_origins_has_list,
    ),
    (
        "admin_base_only_in_the_admin_api",
        hosting::admin_base_only_in_the_admin_api,
    ),
    (
        "site_endpoints_stay_on_the_site",
        hosting::site_endpoints_stay_on_the_site,
    ),
    (
        "allowed_redirect_hosts_has_list",
        hosting::allowed_redirect_hosts_has_list,
    ),
];

fn run(php: &Php, code: &str) -> Result<Value, String> {
    php.eval("case", code).map_err(|e| e.to_string())
}

fn expect_php(php: &Php, code: &str, want: Value) -> Result<(), String> {
    let got = run(php, code)?;
    if got == want {
        Ok(())
    } else {
        Err(format!("{code}\n  got  {got:?}\n  want {want:?}"))
    }
}

fn s(v: &str) -> Value {
    Value::Str(v.into())
}

fn check(ok: bool, why: impl FnOnce() -> String) -> Result<(), String> {
    if ok { Ok(()) } else { Err(why()) }
}

/// A fresh request: menu globals, registries and the test's own globals cleared, `ABSPATH` and `WPINC` naming the
/// stand-in release ([`release_files`]).
fn reset(php: &Php) -> Result<(), String> {
    php.restart_request().map_err(|e| e.to_string())?;
    run(php, WORDPRESS)?;
    run(
        php,
        &format!(
            "define('ABSPATH', '{}/'); define('WPINC', 'wp-includes');",
            admin_root().display()
        ),
    )?;
    Ok(())
}

/// `wp-includes/admin/menu-functions.php` as WordPress declares its functions (`add_menu_classes()` reduced to its
/// filter), in the stand-in release.
const MENU_FUNCTIONS: &str = "<?php
function _add_themes_utility_last() { add_submenu_page(wp_is_block_theme() ? 'tools.php' : 'themes.php', __('Theme File Editor'), __('Theme File Editor'), 'edit_themes', 'theme-editor.php'); }
function _add_plugin_file_editor_to_tools() { if (!wp_is_block_theme()) { return; } add_submenu_page('tools.php', __('Plugin File Editor'), __('Plugin File Editor'), 'edit_plugins', 'plugin-editor.php'); }
function add_menu_classes($menu) { return apply_filters('add_menu_classes', $menu); }
";

/// The stand-in release's `wp-includes/admin/menu-functions.php`.
fn release_files() -> Result<(), String> {
    let admin = admin_root().join("wp-includes/admin");
    std::fs::create_dir_all(&admin).map_err(|e| e.to_string())?;
    std::fs::write(admin.join("menu-functions.php"), MENU_FUNCTIONS).map_err(|e| e.to_string())
}

fn case_functions_declared(php: &Php, _: &AdminArea) -> Result<(), String> {
    let declared: Vec<String> = AdminArea::stubs().into_iter().map(|f| f.name).collect();
    for name in &declared {
        expect_php(
            php,
            &format!("return function_exists('{name}');"),
            Value::Bool(true),
        )?;
    }
    let internal = run(
        php,
        "return implode(',', get_defined_functions()['internal']);",
    )?;
    let Value::Str(internal) = internal else {
        return Err("no function list".into());
    };
    let ours: Vec<String> = internal
        .split(',')
        .filter(|n| AdminArea::FUNCTION_NAMES.contains(n))
        .map(str::to_owned)
        .collect();
    let missing = speedyspec_php_stubs::missing(&ours, &AdminArea::stubs());
    check(missing.is_empty(), || {
        format!("functions without stubs: {missing:?}")
    })?;
    check(ours.len() == AdminArea::FUNCTION_NAMES.len(), || {
        format!(
            "declared {} of {}",
            ours.len(),
            AdminArea::FUNCTION_NAMES.len()
        )
    })
}

fn case_register_round_trip(php: &Php, area: &AdminArea) -> Result<(), String> {
    reset(php)?;
    expect_php(
        php,
        "return register_admin_page('upload.php', ['title' => 'Media Library', 'capability' => 'upload_files', 'component' => 'core/upload', 'menu' => ['parent' => null, 'label' => 'Media', 'icon' => 'dashicons-admin-media', 'position' => 10], 'legacy_queries' => ['mode' => 'grid', 'item' => null]]);",
        Value::Bool(true),
    )?;
    let page = area
        .pages()
        .get(&AdminPath::new("upload.php").unwrap())
        .ok_or("not registered")?;
    check(
        page.title == "Media Library" && page.capability == "upload_files",
        || format!("{page:?}"),
    )?;
    check(page.text_domains == ["default"], || {
        format!("text domains {:?}", page.text_domains)
    })?;
    let menu = page.menu.ok_or("no menu")?;
    check(
        menu.label.as_deref() == Some("Media")
            && menu.position == Some(10.0)
            && menu.icon.as_deref() == Some("dashicons-admin-media"),
        || format!("{menu:?}"),
    )?;
    check(
        page.legacy_queries
            == vec![
                ("mode".to_string(), Some("grid".to_string())),
                ("item".to_string(), None),
            ],
        || format!("{:?}", page.legacy_queries),
    )
}

/// `menu_current` with no `menu` (core's comment edit screen): kept on the page, and no menu placement is made (that
/// would add a menu item).
fn case_register_menu_current_without_menu(php: &Php, area: &AdminArea) -> Result<(), String> {
    reset(php)?;
    expect_php(
        php,
        "return register_admin_page('comment.php?action=editcomment', ['title' => 'Edit Comment', 'capability' => 'edit_posts', 'component' => 'core/comment-edit', 'menu_current' => 'edit-comments.php']);",
        Value::Bool(true),
    )?;
    let page = area
        .pages()
        .get(&AdminPath::new("comment.php?action=editcomment").unwrap())
        .ok_or("not registered")?;
    check(
        page.menu.is_none()
            && page.menu_current.as_ref().map(AdminPath::as_str) == Some("edit-comments.php"),
        || format!("{page:?}"),
    )?;
    // With a menu, both the placement and the page keep it.
    expect_php(
        php,
        "return register_admin_page('upload.php', ['title' => 'Media', 'capability' => 'upload_files', 'component' => 'core/upload', 'menu' => ['label' => 'Media'], 'menu_current' => 'upload.php']);",
        Value::Bool(true),
    )?;
    let page = area
        .pages()
        .get(&AdminPath::new("upload.php").unwrap())
        .ok_or("not registered")?;
    check(
        page.menu_current.as_ref().map(AdminPath::as_str) == Some("upload.php")
            && page
                .menu
                .as_ref()
                .and_then(|menu| menu.current.as_ref())
                .map(AdminPath::as_str)
                == Some("upload.php"),
        || format!("{page:?}"),
    )
}

fn case_register_invalid(php: &Php, area: &AdminArea) -> Result<(), String> {
    reset(php)?;
    expect_php(
        php,
        "return register_admin_page('upload.php', ['title' => 'Media', 'capability' => 'upload_files']);",
        Value::Bool(false),
    )?;
    expect_php(
        php,
        "return $GLOBALS['wrong'];",
        Value::Array(vec![(
            speedyspec_hooks::Key::Int(0),
            s(
                "register_admin_page|Admin page argument <code>component</code> is required and must be a string.|7.3.0",
            ),
        )]),
    )?;
    check(
        area.pages()
            .get(&AdminPath::new("upload.php").unwrap())
            .is_none(),
        || "registered anyway".into(),
    )
}

fn case_register_needs_module(php: &Php, _: &AdminArea) -> Result<(), String> {
    reset(php)?;
    expect_php(
        php,
        "return register_admin_page('admin.php?page=acme', ['title' => 'Acme', 'capability' => 'read', 'component' => 'acme/main']);",
        Value::Bool(false),
    )?;
    expect_php(
        php,
        "return $GLOBALS['wrong'][0];",
        s(
            "register_admin_page|Admin page argument <code>module</code> is required unless the component starts with <code>core/</code>.|7.3.0",
        ),
    )?;
    expect_php(
        php,
        "return register_admin_page('admin.php?page=acme', ['title' => 'Acme', 'capability' => 'read', 'component' => 'acme/main', 'module' => 'acme/main.js']);",
        Value::Bool(true),
    )
}

/// The request-object factory the runtime injects, with a stand-in class for `WP_REST_Request`: the route and the
/// string parameters of the request the bridge built.
fn request_object() -> speedyspec_admin_php::RequestObject {
    Rc::new(|request| {
        let request = request.borrow();
        let params = request
            .url_params
            .iter()
            .chain(request.query_params.iter())
            .filter_map(|(name, value)| match value {
                speedyspec_operation_contracts::Value::String(s) => {
                    Some((Key::Str(name.clone()), Value::Str(s.clone())))
                }
                speedyspec_operation_contracts::Value::Binary(b) => {
                    Some((Key::Str(name.clone()), Value::Bytes(b.clone())))
                }
                _ => None,
            })
            .collect();
        let route = request.route.clone().unwrap_or_default();
        speedyspec_php::call(
            &Value::Str("make_fake_request".into()),
            &[Value::Str(route), Value::Array(params)],
        )
        .unwrap_or(Value::Null)
    })
}

/// The call of the router for page `path` in `context`.
fn router_call(
    path: speedyspec_operation_contracts::Value,
) -> speedyspec_admin_contracts::AdminCall {
    speedyspec_admin_contracts::AdminCall {
        route: speedyspec_admin_contracts::RouteName::new("ss-admin-api/router").unwrap(),
        method: speedyspec_rest_contracts::RestMethod::Get,
        path_params: Default::default(),
        query: BTreeMap::from([
            ("path".to_owned(), path),
            (
                "context".to_owned(),
                speedyspec_operation_contracts::Value::from("site"),
            ),
        ]),
        body: speedyspec_operation_contracts::Value::Null,
        user: Some(1),
        headers: Default::default(),
        raw_body: Vec::new(),
    }
}

/// Registers `admin.php?page=acme` with `callback` (PHP source of a callable) as its `data_callback` and asks it for
/// its data as the router does.
fn page_data(
    php: &Php,
    area: &AdminArea,
    callback: &str,
    path: speedyspec_operation_contracts::Value,
) -> Result<speedyspec_admin_contracts::AdminReply, String> {
    reset(php)?;
    expect_php(
        php,
        &format!(
            "return register_admin_page('admin.php?page=acme', ['title' => 'Acme', 'capability' => 'read', 'component' => 'acme/main', 'module' => 'm.js', 'data_callback' => {callback}]);"
        ),
        Value::Bool(true),
    )?;
    let page = area
        .pages()
        .get(&AdminPath::new("admin.php?page=acme").unwrap())
        .ok_or("not registered")?;
    let PageData::Source(source) = page.data else {
        return Err("no data source".into());
    };
    source.data(&router_call(path)).map_err(|e| e.to_string())
}

fn neutral_map(
    pairs: impl IntoIterator<Item = (&'static str, speedyspec_operation_contracts::Value)>,
) -> speedyspec_operation_contracts::Value {
    speedyspec_operation_contracts::Value::map(pairs)
}

fn case_data_callback(php: &Php, area: &AdminArea) -> Result<(), String> {
    let reply = page_data(
        php,
        area,
        "function ($request) { return ['x' => 1]; }",
        "admin.php?page=acme".into(),
    )?;
    check(
        reply.status == 200
            && reply.body == neutral_map([("x", speedyspec_operation_contracts::Value::Int(1))]),
        || format!("{:?}", reply),
    )?;
    expect_php(
        php,
        "return register_admin_page('x.php', ['title' => 'X', 'capability' => 'read', 'component' => 'core/x', 'data_callback' => 'no_such_function']);",
        Value::Bool(false),
    )
}

fn case_data_callback_gets_rest_request(php: &Php, area: &AdminArea) -> Result<(), String> {
    let reply = page_data(
        php,
        area,
        "function ($r) { return ['route' => $r->get_route(), 'path' => $r['path'], 'context' => $r['context']]; }",
        "admin.php?page=acme".into(),
    )?;
    let text = |s: &str| speedyspec_operation_contracts::Value::from(s);
    check(
        reply.body
            == neutral_map([
                ("route", text("/ss-admin-api/v1/router")),
                ("path", text("admin.php?page=acme")),
                ("context", text("site")),
            ]),
        || format!("{:?}", reply.body),
    )
}

fn case_data_callback_throwing_gives_empty(php: &Php, area: &AdminArea) -> Result<(), String> {
    let reply = page_data(
        php,
        area,
        "function ($r) { throw new RuntimeException('boom'); }",
        "admin.php?page=acme".into(),
    )?;
    check(reply.status == 200 && reply.body == neutral_map([]), || {
        format!("{:?}", reply)
    })
}

fn case_data_callback_list_gives_empty_and_doing_it_wrong(
    php: &Php,
    area: &AdminArea,
) -> Result<(), String> {
    for callback in [
        "function ($r) { return [1, 2]; }",
        "function ($r) { return 'text'; }",
        "function ($r) { return null; }",
        "function ($r) { return new stdClass; }",
    ] {
        run(php, "$GLOBALS['wrong'] = [];")?;
        let reply = page_data(php, area, callback, "admin.php?page=acme".into())?;
        check(reply.status == 200 && reply.body == neutral_map([]), || {
            format!("{callback}: {:?}", reply)
        })?;
        expect_php(
            php,
            "return $GLOBALS['wrong'];",
            Value::Array(vec![(
                speedyspec_hooks::Key::Int(0),
                s("WP_REST_Admin_Router_Controller::get_item|The data callback of an admin page must return an associative array.|7.3.0"),
            )]),
        )
        .map_err(|e| format!("{callback}: {e}"))?;
    }
    Ok(())
}

fn case_data_callback_redirect_object(php: &Php, area: &AdminArea) -> Result<(), String> {
    let reply = page_data(
        php,
        area,
        "function ($r) { return new WP_Admin_Page_Redirect('edit-comments.php?p=3#comment-4'); }",
        "admin.php?page=acme".into(),
    )?;
    check(
        reply.status == 303
            && reply.body
                == neutral_map([
                    (
                        "redirect",
                        speedyspec_operation_contracts::Value::from(
                            "edit-comments.php?p=3#comment-4",
                        ),
                    ),
                    ("location", speedyspec_operation_contracts::Value::Null),
                ]),
        || format!("{:?}", reply),
    )
}

fn case_data_callback_error_text_not_in_body(php: &Php, area: &AdminArea) -> Result<(), String> {
    for callback in [
        "function ($r) { throw new RuntimeException('secret /srv/app/db-password'); }",
        "function ($r) { return 1 / 0; }",
        "function ($r) { return (new DateTime('not a date at all')); }",
    ] {
        let reply = page_data(php, area, callback, "admin.php?page=acme".into())?;
        let body = format!("{:?}", reply);
        check(
            reply.status == 200
                && reply.body == neutral_map([])
                && !body.contains("secret")
                && !body.contains("zero")
                && !body.contains("DateTime"),
            || format!("{callback}: {body}"),
        )?;
    }
    Ok(())
}

fn case_data_callback_output_discarded(php: &Php, area: &AdminArea) -> Result<(), String> {
    let reply = page_data(
        php,
        area,
        "function ($r) { echo 'noise'; ob_start(); echo 'more'; return ['x' => 1]; }",
        "admin.php?page=acme".into(),
    )?;
    check(
        reply.body == neutral_map([("x", speedyspec_operation_contracts::Value::Int(1))]),
        || format!("{:?}", reply),
    )?;
    expect_php(php, "return ob_get_level();", Value::Int(0))
}

fn case_data_callback_logs_with_wp_debug(php: &Php, area: &AdminArea) -> Result<(), String> {
    let log = admin_root().join("data-callback.log");
    let _ = std::fs::remove_file(&log);
    reset(php)?;
    run(
        php,
        &format!(
            "define('WP_DEBUG', true); ini_set('error_log', '{}'); ini_set('log_errors', '1');",
            log.display()
        ),
    )?;
    expect_php(
        php,
        "return register_admin_page('admin.php?page=acme', ['title' => 'Acme', 'capability' => 'read', 'component' => 'acme/main', 'module' => 'm.js', 'data_callback' => function ($r) { throw new RuntimeException('boom'); }]);",
        Value::Bool(true),
    )?;
    let page = area
        .pages()
        .get(&AdminPath::new("admin.php?page=acme").unwrap())
        .ok_or("not registered")?;
    let PageData::Source(source) = page.data else {
        return Err("no data source".into());
    };
    // A page path that is not UTF-8 is kept as it is.
    let reply = source
        .data(&router_call(speedyspec_operation_contracts::Value::Binary(
            b"a\xffb".to_vec(),
        )))
        .map_err(|e| e.to_string())?;
    check(reply.body == neutral_map([]), || format!("{:?}", reply))?;
    let logged = std::fs::read(&log).map_err(|e| format!("no log: {e}"))?;
    // Leave nothing for later cases: a fresh request drops WP_DEBUG and the ini settings.
    let _ = std::fs::remove_file(&log);
    reset(php)?;
    let want = b"The data callback of a\xffb failed: boom";
    check(logged.windows(want.len()).any(|w| w == want), || {
        format!("{:?}", String::from_utf8_lossy(&logged))
    })
}

/// A release holding the reference's `class-wp-admin-page-redirect.php` prepares without the declaration, so requiring
/// it beside the native class is no redeclaration.
fn case_prepared_release_redirect_class(php: &Php, _: &AdminArea) -> Result<(), String> {
    let base = admin_root().join("release-prep");
    let _ = std::fs::remove_dir_all(&base);
    let release = base.join("release");
    let out = base.join("out");
    let includes = release.join("wp-admin/includes");
    let admin = release.join("wp-includes/admin");
    for dir in [&includes, &admin, &out] {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    let mut plugin = String::from("<?php\n");
    for name in speedyspec_admin_php::PORTED_FUNCTIONS {
        plugin.push_str(&format!("function {name}() {{\n}}\n"));
    }
    std::fs::write(includes.join("plugin.php"), plugin).map_err(|e| e.to_string())?;
    let class_file = release.join(speedyspec_admin_php::PAGE_REDIRECT_CLASS_FILE);
    std::fs::write(
        &class_file,
        "<?php\nfinal class WP_Admin_Page_Redirect {\n\tpublic function __construct( string $path ) {}\n}\n",
    )
    .map_err(|e| e.to_string())?;
    speedyspec_admin_php::prepare_release(&release, &out)?;
    reset(php)?;
    expect_php(
        php,
        &format!(
            "require {:?}; return (new WP_Admin_Page_Redirect('edit.php'))->get_path();",
            out.join(speedyspec_admin_php::PAGE_REDIRECT_CLASS_FILE)
                .display()
                .to_string()
        ),
        s("edit.php"),
    )?;
    let _ = std::fs::remove_dir_all(&base);
    Ok(())
}

/// A release whose `template.php`, `plugin.php` and `options.php` declare the settings API (in `wp-admin/includes/`,
/// and in `wp-includes/admin/` where newer WordPress moved them) prepares without those declarations: requiring every
/// file beside the natively declared functions is no redeclaration, and the files keep everything else.
fn case_cannot_redeclare_after_release_prep(php: &Php, _: &AdminArea) -> Result<(), String> {
    let base = admin_root().join("settings-release-prep");
    let _ = std::fs::remove_dir_all(&base);
    let release = base.join("release");
    let out = base.join("out");
    let function = |name: &str| {
        format!(
            "/**\n * {name}.\n */\nfunction {name}( $a = null ) {{\n\tif ( $a ) {{\n\t\treturn 1;\n\t}}\n}}\n\n"
        )
    };
    let mut files: Vec<(String, String)> = Vec::new();
    for dir in ["wp-admin/includes", "wp-includes/admin"] {
        for (file, names) in speedyspec_admin_php::SETTINGS_FUNCTIONS {
            let mut text = format!(
                "<?php\n{}",
                function(&format!(
                    "kept_{}_{}",
                    dir.replace(['/', '-'], "_"),
                    file.trim_end_matches(".php")
                ))
            );
            if dir == "wp-admin/includes" && *file == "plugin.php" {
                for name in speedyspec_admin_php::PORTED_FUNCTIONS {
                    text.push_str(&function(name));
                }
            }
            // The older layout has no wp_get_allowed_options() in options.php.
            for name in names
                .iter()
                .filter(|n| !(dir == "wp-admin/includes" && **n == "wp_get_allowed_options"))
            {
                text.push_str(&function(name));
            }
            let path = release.join(dir).join(file);
            std::fs::create_dir_all(path.parent().unwrap()).map_err(|e| e.to_string())?;
            files.push((format!("{dir}/{file}"), text.clone()));
            std::fs::write(&path, text).map_err(|e| e.to_string())?;
        }
    }
    std::fs::create_dir_all(&out).map_err(|e| e.to_string())?;
    speedyspec_admin_php::prepare_release(&release, &out)?;
    reset(php)?;
    // The settings area declares these natively; here they stand in for it.
    let mut declared = String::new();
    for (_, names) in speedyspec_admin_php::SETTINGS_FUNCTIONS {
        for name in *names {
            declared.push_str(&format!("function {name}() {{}}\n"));
        }
    }
    run(php, &declared)?;
    for (file, _) in &files {
        run(
            php,
            &format!("require_once {:?};", out.join(file).display().to_string()),
        )?;
        let kept = format!(
            "kept_{}_{}",
            file.rsplit_once('/').unwrap().0.replace(['/', '-'], "_"),
            file.rsplit_once('/').unwrap().1.trim_end_matches(".php")
        );
        expect_php(
            php,
            &format!("return function_exists('{kept}');"),
            Value::Bool(true),
        )?;
    }
    let _ = std::fs::remove_dir_all(&base);
    Ok(())
}

fn case_page_redirect_class(php: &Php, _: &AdminArea) -> Result<(), String> {
    reset(php)?;
    expect_php(
        php,
        "$r = new WP_Admin_Page_Redirect('a/../edit.php?x=1'); return [$r->get_path(), (new ReflectionClass($r))->isFinal()];",
        Value::Array(vec![
            (speedyspec_hooks::Key::Int(0), s("edit.php?x=1")),
            (speedyspec_hooks::Key::Int(1), Value::Bool(true)),
        ]),
    )?;
    expect_php(
        php,
        "return (new WP_Admin_Page_Redirect(''))->get_path();",
        s(""),
    )?;
    for unsafe_path in [
        "https://evil.example/",
        "//evil.example/x",
        "../../wp-config.php",
    ] {
        expect_php(
            php,
            &format!(
                "try {{ new WP_Admin_Page_Redirect('{unsafe_path}'); return 'no'; }} catch (InvalidArgumentException $e) {{ return $e->getMessage(); }}"
            ),
            s("An admin page redirect needs a path relative to the admin that stays in it."),
        )?;
    }
    // Bytes that are not UTF-8 pass through unchanged.
    expect_php(
        php,
        "return bin2hex((new WP_Admin_Page_Redirect(\"a\\xffb.php\"))->get_path());",
        s("61ff622e706870"),
    )
}

fn case_capability_callback(php: &Php, area: &AdminArea) -> Result<(), String> {
    reset(php)?;
    run(
        php,
        "register_admin_page('x.php', ['title' => 'X', 'capability' => 'read', 'component' => 'core/x', 'capability_callback' => function ($cap) { return $cap . '_more'; }]);",
    )?;
    let page = area
        .pages()
        .get(&AdminPath::new("x.php").unwrap())
        .ok_or("not registered")?;
    let filter = page.capability_filter.ok_or("no filter")?;
    check(filter.capability("read") == "read_more", || {
        "filter not applied".into()
    })
}

thread_local! {
    /// Whether [`rust_page_registrar`] registers `rust.php` as the next request starts.
    static RUST_PAGE: Cell<bool> = const { Cell::new(false) };
}

/// Page data from Rust: `{"from": "rust"}`.
struct RustData;

impl PageDataSource for RustData {
    fn data(&self, _: &AdminCall) -> Result<AdminReply, AdminError> {
        Ok(AdminReply::ok(neutral_map([(
            "from",
            speedyspec_operation_contracts::Value::from("rust"),
        )])))
    }
}

/// A Rust registrar that registers only the data of `rust.php` (R12), when [`RUST_PAGE`] says so.
fn rust_page_registrar(pages: &dyn PageRegistry, _: &dyn RouteRegistry) {
    if !RUST_PAGE.with(Cell::get) {
        return;
    }
    let _ = pages.register(AdminPage {
        path: AdminPath::new("rust.php").unwrap(),
        title: "Rust".into(),
        capability: "manage_options".into(),
        capability_filter: None,
        component: ComponentId::new("core/rust").unwrap(),
        module: None,
        menu: None,
        menu_current: None,
        text_domains: vec!["default".into()],
        script_translations: Vec::new(),
        parts: Vec::new(),
        data: PageData::Source(Rc::new(RustData)),
        writes: Vec::new(),
        legacy_queries: Vec::new(),
        screen_setup: None,
        screen_scripts: None,
        screen_render: None,
    });
}

/// A fresh request whose registrars registered the data of `rust.php`; the requests after it do not.
fn reset_with_rust_page(php: &Php) -> Result<(), String> {
    RUST_PAGE.with(|r| r.set(true));
    let reset = reset(php);
    RUST_PAGE.with(|r| r.set(false));
    reset
}

/// What the router gets from the data of the page at `path`: its body, `None` for no data.
fn data_of(
    area: &AdminArea,
    path: &str,
) -> Result<Option<speedyspec_operation_contracts::Value>, String> {
    let page = area
        .pages()
        .get(&AdminPath::new(path).unwrap())
        .ok_or("not registered")?;
    match page.data {
        PageData::None => Ok(None),
        PageData::Source(source) => source
            .data(&router_call(path.into()))
            .map(|reply| Some(reply.body))
            .map_err(|e| e.to_string()),
        PageData::Route(route) => Err(format!("a data route: {route:?}")),
    }
}

fn from_rust() -> Option<speedyspec_operation_contracts::Value> {
    Some(neutral_map([(
        "from",
        speedyspec_operation_contracts::Value::from("rust"),
    )]))
}

/// PHP registers a page whose data Rust registered without a `data_callback`: the page keeps the Rust data, and takes
/// everything else from PHP's registration.
fn case_rust_page_data_kept(php: &Php, area: &AdminArea) -> Result<(), String> {
    reset_with_rust_page(php)?;
    check(data_of(area, "rust.php")? == from_rust(), || {
        "the registrar's data".into()
    })?;
    expect_php(
        php,
        "return register_admin_page('rust.php', ['title' => 'From PHP', 'capability' => 'edit_rust', 'component' => 'core/rust-php', 'script_translations' => ['rust'], 'menu_current' => 'tools.php', 'legacy_queries' => ['action' => null], 'capability_callback' => function ($cap) { return $cap . '_more'; }, 'screen_setup' => function () {}, 'screen_scripts' => function () {}, 'screen_render' => function () {}]);",
        Value::Bool(true),
    )?;
    check(data_of(area, "rust.php")? == from_rust(), || {
        "the Rust data was not kept".into()
    })?;
    let page = area
        .pages()
        .get(&AdminPath::new("rust.php").unwrap())
        .ok_or("not registered")?;
    check(
        page.title == "From PHP"
            && page.capability == "edit_rust"
            && page.component.as_str() == "core/rust-php"
            && page.script_translations == ["rust"]
            && page.menu_current == Some(AdminPath::new("tools.php").unwrap())
            && page.legacy_queries == [("action".to_owned(), None)]
            && page
                .capability_filter
                .as_ref()
                .is_some_and(|f| f.capability("read") == "read_more")
            && page.screen_setup.is_some()
            && page.screen_scripts.is_some()
            && page.screen_render.is_some(),
        || format!("the other fields are not PHP's: {page:?}"),
    )?;
    // A second registration without data keeps it too.
    run(
        php,
        "register_admin_page('rust.php', ['title' => 'Again', 'capability' => 'read', 'component' => 'core/rust-php']);",
    )?;
    check(data_of(area, "rust.php")? == from_rust(), || {
        "the Rust data was not kept a second time".into()
    })?;
    // The next request's registrars did not register it: nothing is kept from this one.
    reset(php)?;
    run(
        php,
        "register_admin_page('rust.php', ['title' => 'X', 'capability' => 'read', 'component' => 'core/rust-php']);",
    )?;
    check(data_of(area, "rust.php")?.is_none(), || {
        "data kept from an earlier request".into()
    })
}

/// `'data_callback' => null` brings no data callback, as a missing key.
fn case_rust_page_data_kept_with_null(php: &Php, area: &AdminArea) -> Result<(), String> {
    reset_with_rust_page(php)?;
    expect_php(
        php,
        "return register_admin_page('rust.php', ['title' => 'From PHP', 'capability' => 'read', 'component' => 'core/rust', 'data_callback' => null]);",
        Value::Bool(true),
    )?;
    check(data_of(area, "rust.php")? == from_rust(), || {
        "the Rust data was not kept".into()
    })?;
    check(
        area.pages()
            .get(&AdminPath::new("rust.php").unwrap())
            .is_some_and(|page| page.title == "From PHP"),
        || "PHP's title".into(),
    )
}

/// A PHP registration with a `data_callback` replaces the Rust data (a plugin overrides it); a later one without a
/// callback then has no data, as for any page PHP registered.
fn case_rust_page_data_replaced(php: &Php, area: &AdminArea) -> Result<(), String> {
    reset_with_rust_page(php)?;
    expect_php(
        php,
        "return register_admin_page('rust.php', ['title' => 'From PHP', 'capability' => 'read', 'component' => 'core/rust', 'data_callback' => function ($r) { return ['from' => 'php']; }]);",
        Value::Bool(true),
    )?;
    let from_php = Some(neutral_map([(
        "from",
        speedyspec_operation_contracts::Value::from("php"),
    )]));
    check(data_of(area, "rust.php")? == from_php, || {
        "the PHP data callback did not replace the Rust data".into()
    })?;
    run(
        php,
        "register_admin_page('rust.php', ['title' => 'From PHP', 'capability' => 'read', 'component' => 'core/rust']);",
    )?;
    check(data_of(area, "rust.php")?.is_none(), || {
        "the Rust data came back".into()
    })?;
    // Unregistered and registered again: the page is PHP's own.
    reset_with_rust_page(php)?;
    run(php, "unregister_admin_page('rust.php');")?;
    run(
        php,
        "register_admin_page('rust.php', ['title' => 'From PHP', 'capability' => 'read', 'component' => 'core/rust']);",
    )?;
    check(data_of(area, "rust.php")?.is_none(), || {
        "the unregistered page's Rust data was kept".into()
    })
}

/// A page PHP registered with a data callback and then again without one has no data, as before.
fn case_php_page_data_not_kept(php: &Php, area: &AdminArea) -> Result<(), String> {
    reset(php)?;
    run(
        php,
        "register_admin_page('x.php', ['title' => 'X', 'capability' => 'read', 'component' => 'core/x', 'data_callback' => function ($r) { return ['x' => 1]; }]);",
    )?;
    check(data_of(area, "x.php")?.is_some(), || "no data".into())?;
    run(
        php,
        "register_admin_page('x.php', ['title' => 'X', 'capability' => 'read', 'component' => 'core/x']);",
    )?;
    check(data_of(area, "x.php")?.is_none(), || {
        "PHP's own data was kept".into()
    })?;
    run(
        php,
        "register_admin_page('y.php', ['title' => 'Y', 'capability' => 'read', 'component' => 'core/y', 'data_callback' => null]);",
    )?;
    check(data_of(area, "y.php")?.is_none(), || {
        "data from nowhere".into()
    })
}

fn case_unregister(php: &Php, area: &AdminArea) -> Result<(), String> {
    reset(php)?;
    run(
        php,
        "register_admin_page('x.php', ['title' => 'X', 'capability' => 'read', 'component' => 'core/x']);",
    )?;
    expect_php(
        php,
        "return unregister_admin_page('x.php');",
        Value::Bool(true),
    )?;
    expect_php(
        php,
        "return unregister_admin_page('x.php');",
        Value::Bool(false),
    )?;
    check(
        area.pages()
            .was_unregistered(&AdminPath::new("x.php").unwrap()),
        || "not remembered".into(),
    )
}

/// `wp_admin_redirect_target()` answers `['redirect' => ?string, 'location' => ?string]`, the other one null.
fn case_redirect_target(php: &Php, _: &AdminArea) -> Result<(), String> {
    reset(php)?;
    let target = |redirect: Option<&str>, location: Option<&str>| {
        let text = |t: Option<&str>| t.map_or(Value::Null, s);
        Value::Array(vec![
            (
                speedyspec_hooks::Key::Str("redirect".into()),
                text(redirect),
            ),
            (
                speedyspec_hooks::Key::Str("location".into()),
                text(location),
            ),
        ])
    };
    expect_php(
        php,
        "return wp_admin_redirect_target('edit.php?x=1#y', admin_url('edit-comments.php'));",
        target(Some("edit.php?x=1#y"), None),
    )?;
    expect_php(
        php,
        "return wp_admin_redirect_target('//evil.example/', admin_url('edit-comments.php'));",
        target(Some("edit-comments.php"), None),
    )?;
    expect_php(
        php,
        "return wp_admin_redirect_target('https://evil.example/', '');",
        target(Some(""), None),
    )?;
    expect_php(
        php,
        "return wp_admin_redirect_target('/?p=3', '');",
        target(None, Some("http://x.test/?p=3")),
    )?;
    expect_php(
        php,
        "return array_keys(wp_admin_redirect_target('edit.php', ''));",
        php_list(&["redirect", "location"]),
    )
}

/// A URL that is not UTF-8 is redirected byte for byte as WordPress redirects it (expected values from the reference
/// `wp_admin_redirect_target()` at 11dbcaa3c8, run in PHP with these stand-ins).
fn case_redirect_target_bytes(php: &Php, _: &AdminArea) -> Result<(), String> {
    reset(php)?;
    let b = |v: &[u8]| Value::Bytes(v.to_vec());
    let target = |redirect: Option<Value>, location: Option<Value>| {
        Value::Array(vec![
            (
                speedyspec_hooks::Key::Str("redirect".into()),
                redirect.unwrap_or(Value::Null),
            ),
            (
                speedyspec_hooks::Key::Str("location".into()),
                location.unwrap_or(Value::Null),
            ),
        ])
    };
    let cases = [
        (
            r#"wp_admin_redirect_target("edit.php?s=\xE9", admin_url('edit-comments.php'))"#,
            target(Some(b(b"edit.php?s=\xE9")), None),
        ),
        (
            r#"wp_admin_redirect_target("/?s=\xE9#\xFF", '')"#,
            target(None, Some(b(b"http://x.test/?s=\xE9#\xFF"))),
        ),
        (
            r#"wp_admin_redirect_target("a\xE9/../b\xFF.php", '')"#,
            target(Some(b(b"b\xFF.php")), None),
        ),
        (
            r#"wp_admin_redirect_target('//evil.example/', "\xFF.php")"#,
            target(Some(b(b"\xFF.php")), None),
        ),
        (
            r#"wp_admin_redirect_target("//\xE9vil.example/", '')"#,
            target(Some(s("")), None),
        ),
        (
            r#"wp_admin_redirect_target("http://x.test/wp-admin/caf\xC3\xA9.php", '')"#,
            target(Some(s("café.php")), None),
        ),
    ];
    for (call, want) in cases {
        expect_php(php, &format!("return {call};"), want)?;
    }
    Ok(())
}

fn case_help_tabs(php: &Php, area: &AdminArea) -> Result<(), String> {
    reset(php)?;
    expect_php(
        php,
        "return register_admin_help_tab('upload.php', ['id' => 'overview', 'title' => 'Overview', 'content' => '<p>Hi</p>', 'priority' => 5]);",
        Value::Bool(true),
    )?;
    expect_php(
        php,
        "return register_admin_help_tab('upload.php', ['id' => 'overview', 'title' => 'Again']);",
        Value::Bool(false),
    )?;
    expect_php(
        php,
        "return end($GLOBALS['wrong']);",
        s(
            "register_admin_help_tab|A help tab with the id <code>overview</code> is already registered for <code>upload.php</code>.|7.3.0",
        ),
    )?;
    expect_php(
        php,
        "return register_admin_help_tab('upload.php', ['id' => 'x', 'title' => 'X', 'context' => 'nowhere']);",
        Value::Bool(false),
    )?;
    run(
        php,
        "register_admin_help_sidebar('upload.php', '<p>More</p>');",
    )?;
    let path = AdminPath::new("upload.php").unwrap();
    let tabs = area
        .pages()
        .help_tabs(&path, speedyspec_admin_contracts::AdminContext::Site);
    check(
        tabs.len() == 1 && tabs[0].priority == 5 && tabs[0].content == "<p>Hi</p>",
        || format!("{tabs:?}"),
    )?;
    check(
        area.pages()
            .help_sidebar(&path, speedyspec_admin_contracts::AdminContext::Site)
            .as_deref()
            == Some("<p>More</p>"),
        || "no sidebar".into(),
    )?;
    expect_php(
        php,
        "return unregister_admin_help_tab('upload.php', 'overview');",
        Value::Bool(true),
    )?;
    expect_php(
        php,
        "return unregister_admin_help_tab('upload.php', 'overview');",
        Value::Bool(false),
    )
}

fn case_help_tab_other_area(php: &Php, area: &AdminArea) -> Result<(), String> {
    reset(php)?;
    expect_php(
        php,
        "return register_admin_help_tab('network/sites.php', ['id' => 'a', 'title' => 'A']);",
        Value::Bool(false),
    )?;
    expect_php(
        php,
        "return end($GLOBALS['wrong']);",
        s(
            "register_admin_help_tab|The path <code>network/sites.php</code> names another admin area than the context <code>site</code>.|7.3.0",
        ),
    )?;
    expect_php(
        php,
        "return register_admin_help_tab('network/sites.php', ['id' => 'a', 'title' => 'A', 'context' => 'network']);",
        Value::Bool(true),
    )?;
    let tabs = area.pages().help_tabs(
        &AdminPath::new("sites.php").unwrap(),
        speedyspec_admin_contracts::AdminContext::Network,
    );
    check(tabs.len() == 1, || format!("{tabs:?}"))
}

fn case_replacements_and_slots(php: &Php, area: &AdminArea) -> Result<(), String> {
    reset(php)?;
    expect_php(
        php,
        "return register_admin_component_replacement('core/upload', 'acme/upload.js', ['implements' => '1.0.0', 'priority' => 20]);",
        Value::Bool(true),
    )?;
    expect_php(
        php,
        "return register_admin_component_replacement('core/upload', 'acme/upload.js');",
        Value::Bool(false),
    )?;
    expect_php(
        php,
        "return register_admin_slot_module('core/upload', 'toolbar', 'acme/toolbar.js');",
        Value::Bool(true),
    )?;
    expect_php(
        php,
        "return register_admin_slot_module('', 'toolbar', 'acme/toolbar.js');",
        Value::Bool(false),
    )?;
    let r = area.pages().replacements();
    check(
        r.len() == 1 && r[0].priority == 20 && r[0].implements == "1.0.0",
        || format!("{r:?}"),
    )?;
    let slots = area.pages().slot_modules();
    check(
        slots.len() == 1 && slots[0].priority == 10 && slots[0].slot == "toolbar",
        || format!("{slots:?}"),
    )
}

fn case_add_menu_page(php: &Php, _: &AdminArea) -> Result<(), String> {
    reset(php)?;
    expect_php(
        php,
        "return add_menu_page('Acme', 'Acme', 'manage_options', 'acme');",
        s("toplevel_page_acme"),
    )?;
    expect_php(
        php,
        "return $GLOBALS['menu'][0];",
        php_list(&[
            "Acme",
            "manage_options",
            "acme",
            "Acme",
            "menu-top menu-icon-generic toplevel_page_acme",
            "toplevel_page_acme",
            "dashicons-admin-generic",
        ]),
    )?;
    expect_php(
        php,
        "return [$GLOBALS['admin_page_hooks']['acme'], $GLOBALS['_registered_pages']['toplevel_page_acme'], $GLOBALS['_parent_pages']['acme']];",
        php_values(vec![s("acme"), Value::Bool(true), Value::Bool(false)]),
    )?;
    expect_php(
        php,
        "add_menu_page('Two', 'Two', 'read', 'two', 'phpinfo', 'dashicons-x', 30); return [array_key_exists(30, $GLOBALS['menu']), $GLOBALS['menu'][30][6], has_action('toplevel_page_two')];",
        php_values(vec![Value::Bool(true), s("dashicons-x"), Value::Bool(true)]),
    )
}

fn case_menu_position_collision(php: &Php, _: &AdminArea) -> Result<(), String> {
    reset(php)?;
    run(php, "add_menu_page('A', 'A', 'read', 'a', '', '', 30);")?;
    let avoider = run(
        php,
        "return (string) (30 + (int) base_convert(substr(md5('b' . 'B'), -4), 16, 10) * 0.00001);",
    )?;
    expect_php(
        php,
        "add_menu_page('B', 'B', 'read', 'b', '', '', 30); $keys = array_keys($GLOBALS['menu']); return (string) $keys[1];",
        avoider,
    )
}

fn case_menu_position_non_numeric(php: &Php, _: &AdminArea) -> Result<(), String> {
    reset(php)?;
    expect_php(
        php,
        "add_menu_page('A', 'A', 'read', 'a', '', '', 'top'); return array_keys($GLOBALS['menu']);",
        php_values(vec![Value::Int(0)]),
    )?;
    expect_php(
        php,
        "return $GLOBALS['wrong'][0];",
        s(
            "add_menu_page|The seventh parameter passed to <code>add_menu_page()</code> should be numeric representing menu position.|6.0.0",
        ),
    )
}

fn case_submenu_before_parent(php: &Php, area: &AdminArea) -> Result<(), String> {
    reset(php)?;
    expect_php(
        php,
        "return add_submenu_page('acme', 'Sub', 'Sub', 'read', 'acme-sub');",
        s("admin_page_acme-sub"),
    )?;
    expect_php(
        php,
        "return $GLOBALS['submenu']['acme'][0];",
        php_list(&["Sub", "read", "acme-sub", "Sub"]),
    )?;
    // On admin_menu, as plugins add pages: wp-admin/menu.php re-parents only items added before it fires.
    run(
        php,
        "add_action('admin_menu', function () { add_menu_page('Acme', 'Acme', 'read', 'acme'); });",
    )?;
    let menu = area.menu().build(Some(1)).map_err(|e| e.to_string())?;
    let acme = menu
        .0
        .iter()
        .find(|e| e.label == "Acme")
        .ok_or_else(|| format!("{menu:?}"))?;
    check(
        acme.children.len() == 1 && acme.children[0].label == "Sub",
        || format!("{acme:?}"),
    )
}

fn case_submenu_without_capability(php: &Php, _: &AdminArea) -> Result<(), String> {
    reset(php)?;
    expect_php(
        php,
        "return add_submenu_page('tools.php', 'X', 'X', 'edit_users', 'x');",
        Value::Bool(false),
    )?;
    expect_php(
        php,
        "return [$GLOBALS['_wp_submenu_nopriv']['tools.php']['x'], $GLOBALS['_wp_nopriv_pages']['x'], isset($GLOBALS['submenu']['tools.php'])];",
        php_values(vec![
            Value::Bool(true),
            Value::Bool(true),
            Value::Bool(false),
        ]),
    )
}

fn case_submenu_position(php: &Php, _: &AdminArea) -> Result<(), String> {
    reset(php)?;
    run(
        php,
        "add_submenu_page('tools.php', 'A', 'A', 'read', 'a'); add_submenu_page('tools.php', 'B', 'B', 'read', 'b'); add_submenu_page('tools.php', 'C', 'C', 'read', 'c', '', 1); add_submenu_page('tools.php', 'D', 'D', 'read', 'd', '', -3);",
    )?;
    expect_php(
        php,
        "return implode(',', array_map(fn ($i) => $i[2], $GLOBALS['submenu']['tools.php'])) . '|' . implode(',', array_keys($GLOBALS['submenu']['tools.php']));",
        s("d,a,c,b|0,1,2,3"),
    )?;
    expect_php(
        php,
        "return isset($GLOBALS['_registered_pages']['admin_page_a']) && isset($GLOBALS['_registered_pages']['posts_page_a']) === false;",
        Value::Bool(true),
    )
}

fn case_wrappers(php: &Php, _: &AdminArea) -> Result<(), String> {
    reset(php)?;
    let wrappers = [
        ("add_management_page", "tools.php"),
        ("add_options_page", "options-general.php"),
        ("add_theme_page", "themes.php"),
        ("add_plugins_page", "plugins.php"),
        ("add_users_page", "profile.php"),
        ("add_dashboard_page", "index.php"),
        ("add_posts_page", "edit.php"),
        ("add_media_page", "upload.php"),
        ("add_links_page", "link-manager.php"),
        ("add_pages_page", "edit.php?post_type=page"),
        ("add_comments_page", "edit-comments.php"),
    ];
    for (function, parent) in wrappers {
        let slug = format!("w-{function}");
        run(php, &format!("{function}('W', 'W', 'read', '{slug}');"))?;
        expect_php(
            php,
            &format!("return $GLOBALS['_parent_pages']['{slug}'];"),
            s(parent),
        )?;
    }
    Ok(())
}

fn case_remove_menu_page(php: &Php, _: &AdminArea) -> Result<(), String> {
    reset(php)?;
    run(php, "add_menu_page('Acme', 'Acme', 'read', 'acme');")?;
    expect_php(php, "return remove_menu_page('nope');", Value::Bool(false))?;
    expect_php(php, "return remove_menu_page('acme')[2];", s("acme"))?;
    expect_php(php, "return count($GLOBALS['menu']);", Value::Int(0))
}

fn case_remove_submenu_page(php: &Php, _: &AdminArea) -> Result<(), String> {
    reset(php)?;
    run(php, "add_submenu_page('tools.php', 'A', 'A', 'read', 'a');")?;
    expect_php(
        php,
        "return remove_submenu_page('nope.php', 'a');",
        Value::Bool(false),
    )?;
    expect_php(
        php,
        "return remove_submenu_page('tools.php', 'b');",
        Value::Bool(false),
    )?;
    expect_php(
        php,
        "return remove_submenu_page('tools.php', 'a')[0];",
        s("A"),
    )?;
    expect_php(
        php,
        "return count($GLOBALS['submenu']['tools.php']);",
        Value::Int(0),
    )
}

fn case_menu_page_url(php: &Php, _: &AdminArea) -> Result<(), String> {
    reset(php)?;
    run(
        php,
        "add_menu_page('Acme', 'Acme', 'read', 'acme'); add_submenu_page('tools.php', 'T', 'T', 'read', 'tool');",
    )?;
    expect_php(
        php,
        "return menu_page_url('acme', false);",
        s("http://x.test/wp-admin/admin.php?page=acme"),
    )?;
    expect_php(
        php,
        "return menu_page_url('tool', false);",
        s("http://x.test/wp-admin/tools.php?page=tool"),
    )?;
    expect_php(php, "return menu_page_url('nope', false);", s(""))?;
    expect_php(
        php,
        "ob_start(); menu_page_url('acme'); return ob_get_clean();",
        s("http://x.test/wp-admin/admin.php?page=acme"),
    )
}

fn case_get_plugin_page_hook(php: &Php, _: &AdminArea) -> Result<(), String> {
    reset(php)?;
    run(
        php,
        "add_menu_page('Acme', 'Acme', 'read', 'acme', 'phpinfo');",
    )?;
    expect_php(
        php,
        "return get_plugin_page_hook('acme', '');",
        s("toplevel_page_acme"),
    )?;
    expect_php(
        php,
        "return get_plugin_page_hook('other', '');",
        Value::Null,
    )?;
    expect_php(
        php,
        "return get_plugin_page_hookname('acme-x.php', 'acme');",
        s("acme_page_acme-x"),
    )
}

fn case_admin_menu_once(php: &Php, area: &AdminArea) -> Result<(), String> {
    reset(php)?;
    run(
        php,
        "$GLOBALS['fired'] = 0; add_action('admin_menu', function () { $GLOBALS['fired']++; add_menu_page('Late', 'Late', 'read', 'late', 'phpinfo'); });",
    )?;
    let menu = area.menu().build(Some(1)).map_err(|e| e.to_string())?;
    area.menu().build(Some(1)).map_err(|e| e.to_string())?;
    expect_php(php, "return $GLOBALS['fired'];", Value::Int(1))?;
    check(
        menu.0
            .iter()
            .any(|e| e.path.as_str() == "admin.php?page=late"),
        || format!("{menu:?}"),
    )?;
    reset(php)?;
    run(
        php,
        "$GLOBALS['fired'] = 0; add_action('admin_menu', function () { $GLOBALS['fired']++; });",
    )?;
    area.menu().build(Some(1)).map_err(|e| e.to_string())?;
    expect_php(php, "return $GLOBALS['fired'];", Value::Int(1))
}

fn case_classic_and_pages_merge(php: &Php, area: &AdminArea) -> Result<(), String> {
    reset(php)?;
    run(
        php,
        "add_menu_page('Acme', 'Acme', 'read', 'acme', 'phpinfo'); register_admin_page('admin.php?page=acme', ['title' => 'Acme', 'capability' => 'read', 'component' => 'acme/main', 'module' => 'm.js', 'menu' => ['label' => 'Acme Native']]);",
    )?;
    let menu = area.menu().build(Some(1)).map_err(|e| e.to_string())?;
    let acme: Vec<_> = menu
        .0
        .iter()
        .filter(|e| e.path.as_str() == "admin.php?page=acme")
        .collect();
    check(acme.len() == 1 && acme[0].label == "Acme Native", || {
        format!("{menu:?}")
    })
}

fn case_count_bubble(php: &Php, area: &AdminArea) -> Result<(), String> {
    reset(php)?;
    run(
        php,
        "add_menu_page('Updates', 'Updates <span class=\"update-plugins count-3\"><span class=\"plugin-count\">3</span></span>', 'read', 'updates-x', 'phpinfo');",
    )?;
    let entries = area
        .classic_menu()
        .entries(Some(1))
        .map_err(|e| e.to_string())?;
    let e = entries
        .iter()
        .find(|e| e.path.as_str() == "admin.php?page=updates-x")
        .ok_or_else(|| format!("{entries:?}"))?;
    check(e.count == Some(3) && e.label == "Updates", || {
        format!("{e:?}")
    })
}

fn case_separators_skipped(php: &Php, area: &AdminArea) -> Result<(), String> {
    reset(php)?;
    run(
        php,
        "$GLOBALS['menu'][4] = ['', 'read', 'separator1', '', 'wp-menu-separator']; add_menu_page('Acme', 'Acme', 'read', 'acme');",
    )?;
    let entries = area
        .classic_menu()
        .entries(Some(1))
        .map_err(|e| e.to_string())?;
    // menu.php's own items are there too; no separator is an entry.
    let paths: Vec<&str> = entries.iter().map(|e| e.path.as_str()).collect();
    check(
        paths
            == [
                "index.php",
                "acme",
                "upload.php",
                "profile.php",
                "options-general.php",
            ],
        || format!("{paths:?}"),
    )
}

fn case_orphan_submenu(php: &Php, area: &AdminArea) -> Result<(), String> {
    reset(php)?;
    // Core's wp-admin/menu.php never runs, so options-general.php is in $submenu's keys but not in $menu: its items
    // go under the registered page at that path.
    run(
        php,
        "add_action('admin_menu', function () { add_options_page('Acme', 'Acme', 'manage_options', 'acme', 'phpinfo'); }); register_admin_page('options-general.php', ['title' => 'Settings', 'capability' => 'manage_options', 'component' => 'core/settings', 'menu' => ['label' => 'Settings']]);",
    )?;
    let menu = area.menu().build(Some(1)).map_err(|e| e.to_string())?;
    let settings = menu
        .0
        .iter()
        .find(|e| e.path.as_str() == "options-general.php")
        .ok_or_else(|| format!("{menu:?}"))?;
    check(
        settings.label == "Settings"
            && settings
                .children
                .iter()
                .map(|c| c.label.as_str())
                .collect::<Vec<_>>()
                == [
                    "General",
                    "Connectors",
                    "Writing",
                    "Reading",
                    "Discussion",
                    "Media",
                    "Permalinks",
                    "Acme",
                ],
        || format!("{settings:?}"),
    )
}

fn case_admin_menu_not_refired(php: &Php, area: &AdminArea) -> Result<(), String> {
    reset(php)?;
    run(
        php,
        "$GLOBALS['fired'] = 0; add_action('admin_menu', function () { $GLOBALS['fired']++; }); do_action('admin_menu', '');",
    )?;
    area.classic_menu()
        .entries(Some(1))
        .map_err(|e| e.to_string())?;
    expect_php(php, "return $GLOBALS['fired'];", Value::Int(1))
}

fn case_menu_order_filter(php: &Php, area: &AdminArea) -> Result<(), String> {
    reset(php)?;
    run(
        php,
        "add_action('admin_menu', function () { add_menu_page('Acme', 'Acme', 'read', 'acme', 'phpinfo', '', 30); add_menu_page('Beta', 'Beta', 'read', 'beta', 'phpinfo', '', 40); });
         add_filter('custom_menu_order', '__return_true');
         add_filter('menu_order', function ($order) { return array_reverse($order); });",
    )?;
    let entries = area
        .classic_menu()
        .entries(Some(1))
        .map_err(|e| e.to_string())?;
    let paths: Vec<&str> = entries.iter().map(|e| e.path.as_str()).collect();
    check(
        // The filter reverses the whole order, menu.php's items included.
        paths
            == [
                "options-general.php",
                "profile.php",
                "admin.php?page=beta",
                "admin.php?page=acme",
                "upload.php",
                "index.php",
            ],
        || format!("{paths:?}"),
    )?;
    // custom_menu_order renumbers the whole menu, menu.php's items and separators included, as WordPress does.
    expect_php(
        php,
        "return implode(',', array_keys($GLOBALS['menu']));",
        s("0,1,2,3,4,5,6,7,8"),
    )
}

fn case_natcase_sorted(php: &Php, area: &AdminArea) -> Result<(), String> {
    reset(php)?;
    // strnatcasecmp orders "26.5" before "26.1234" (5 < 1234), where a numeric sort would not.
    run(
        php,
        "$GLOBALS['menu']['26.1234'] = ['Late', 'read', 'late.php', '', 'menu-top', 'late', ''];
         $GLOBALS['menu']['26.5'] = ['Early', 'read', 'early.php', '', 'menu-top', 'early', ''];
         $GLOBALS['submenu']['b10.php'][0] = ['Ten', 'read', 'ten.php'];
         $GLOBALS['submenu']['B9.php'][0] = ['Nine', 'read', 'nine.php'];",
    )?;
    let entries = area
        .classic_menu()
        .entries(Some(1))
        .map_err(|e| e.to_string())?;
    let paths: Vec<&str> = entries.iter().map(|e| e.path.as_str()).collect();
    check(
        paths
            == [
                "index.php",
                "upload.php",
                "early.php",
                "late.php",
                "profile.php",
                "options-general.php",
                "B9.php",
                "b10.php",
            ],
        || format!("{paths:?}"),
    )?;
    expect_php(
        php,
        "return implode(',', array_keys($GLOBALS['menu']));",
        // menu.php's keys around them; the trailing separator (99) is dropped.
        s("2,4,10,26.5,26.1234,59,70,80"),
    )
}

fn case_globals_restored(php: &Php, area: &AdminArea) -> Result<(), String> {
    reset(php)?;
    run(
        php,
        "$GLOBALS['pagenow'] = 'edit.php'; $GLOBALS['plugin_page'] = 'acme'; $GLOBALS['typenow'] = 'post'; $GLOBALS['parent_file'] = 'edit.php';
         add_action('_admin_menu', function () { $GLOBALS['seen'][] = 'early'; });
         add_action('admin_menu', function () { $GLOBALS['seen'][] = var_export([$GLOBALS['pagenow'], $GLOBALS['plugin_page'], $GLOBALS['typenow'], $GLOBALS['parent_file']], true); });",
    )?;
    area.classic_menu()
        .entries(Some(1))
        .map_err(|e| e.to_string())?;
    expect_php(
        php,
        "return implode('|', $GLOBALS['seen']);",
        s("early|array (\n  0 => 'index.php',\n  1 => NULL,\n  2 => '',\n  3 => NULL,\n)"),
    )?;
    expect_php(
        php,
        "return implode(',', [$GLOBALS['pagenow'], $GLOBALS['plugin_page'], $GLOBALS['typenow'], $GLOBALS['parent_file']]);",
        s("edit.php,acme,post,edit.php"),
    )
}

fn case_entity_paths_decoded(php: &Php, area: &AdminArea) -> Result<(), String> {
    reset(php)?;
    run(
        php,
        "$GLOBALS['menu'][5] = ['Things', 'read', 'edit.php?post_type=a&amp;b', '', 'menu-top', 'things', ''];
         $GLOBALS['submenu']['edit.php?post_type=a&amp;b'][5] = ['All', 'read', 'edit.php?post_type=a&amp;b'];
         $GLOBALS['submenu']['edit.php?post_type=a&amp;b'][10] = ['New', 'read', 'post-new.php?post_type=a&amp;b'];",
    )?;
    let entries = area
        .classic_menu()
        .entries(Some(1))
        .map_err(|e| e.to_string())?;
    let things = entries
        .iter()
        .find(|e| e.label == "Things")
        .ok_or_else(|| format!("{entries:?}"))?;
    let children: Vec<&str> = things.children.iter().map(|c| c.path.as_str()).collect();
    check(
        things.path.as_str() == "edit.php?post_type=a&b"
            && children == ["edit.php?post_type=a&b", "post-new.php?post_type=a&b"],
        || format!("{entries:?}"),
    )
}

fn case_user_can_access(php: &Php, area: &AdminArea) -> Result<(), String> {
    use speedyspec_admin_contracts::ClassicAdmin;
    let page = AdminPath::new("options-general.php?page=acme").unwrap();
    reset(php)?;
    run(
        php,
        "add_action('admin_menu', function () { add_options_page('Acme', 'Acme', 'manage_options', 'acme', 'phpinfo'); });",
    )?;
    let admin = area.classic_admin();
    check(admin.user_can_access(&page, Some(1)), || {
        "refused a user with manage_options".into()
    })?;
    check(!admin.user_can_access(&page, None), || {
        "allowed a signed-out user".into()
    })?;
    check(
        !admin.user_can_access(
            &AdminPath::new("options-general.php?page=nope").unwrap(),
            Some(1),
        ),
        || "allowed an unregistered page".into(),
    )?;
    reset(php)?;
    run(
        php,
        "unset($GLOBALS['caps']['manage_options']); add_action('admin_menu', function () { add_options_page('Acme', 'Acme', 'manage_options', 'acme', 'phpinfo'); });",
    )?;
    check(
        !area.classic_admin().user_can_access(&page, Some(1)),
        || "allowed a user without manage_options".into(),
    )?;
    // A top-level page the user lacks the capability for: the menu marks it no-priv, as wp-admin/menu.php does.
    reset(php)?;
    run(
        php,
        "unset($GLOBALS['caps']['manage_options']); add_action('admin_menu', function () { add_menu_page('Top', 'Top', 'manage_options', 'top', 'phpinfo'); });",
    )?;
    check(
        !area
            .classic_admin()
            .user_can_access(&AdminPath::new("admin.php?page=top").unwrap(), Some(1)),
        || "allowed a top-level page without its capability".into(),
    )
}

fn case_plugin_page_hook(php: &Php, area: &AdminArea) -> Result<(), String> {
    use speedyspec_admin_contracts::ClassicAdmin;
    reset(php)?;
    run(
        php,
        "add_action('admin_menu', function () { add_menu_page('Acme', 'Acme', 'read', 'acme', 'phpinfo'); add_submenu_page('acme', 'Sub', 'Sub', 'read', 'acme-sub', 'phpinfo'); add_menu_page('Bare', 'Bare', 'read', 'bare'); });",
    )?;
    let admin = area.classic_admin();
    // As admin.php: a page without a callback has no hook (admin.php would include a plugin file instead).
    check(admin.plugin_page_hook("bare", "").is_none(), || {
        "a hook for a page without a callback".into()
    })?;
    check(
        admin.plugin_page_hook("acme", "").as_deref() == Some("toplevel_page_acme"),
        || format!("{:?}", admin.plugin_page_hook("acme", "")),
    )?;
    check(
        admin.plugin_page_hook("acme-sub", "").as_deref() == Some("acme_page_acme-sub"),
        || format!("{:?}", admin.plugin_page_hook("acme-sub", "")),
    )?;
    check(admin.plugin_page_hook("nope", "").is_none(), || {
        "a hook for an unregistered page".into()
    })
}

fn case_register_reference_paths(php: &Php, area: &AdminArea) -> Result<(), String> {
    reset(php)?;
    for path in ["/acme.php", "acme page.php", " lead.php"] {
        expect_php(
            php,
            &format!(
                "return register_admin_page('{path}', ['title' => 'A', 'capability' => 'read', 'component' => 'core/a{}']);",
                path.len()
            ),
            Value::Bool(true),
        )?;
        check(
            area.pages().get(&AdminPath::new(path).unwrap()).is_some(),
            || format!("{path} not stored as given"),
        )?;
    }
    Ok(())
}

fn case_help_tab_priority_zero(php: &Php, area: &AdminArea) -> Result<(), String> {
    reset(php)?;
    run(
        php,
        "register_admin_help_tab('upload.php', ['id' => 'a', 'title' => 'A', 'priority' => null]);
         register_admin_help_tab('upload.php', ['id' => 'b', 'title' => 'B', 'priority' => 'soon']);
         register_admin_help_tab('upload.php', ['id' => 'c', 'title' => 'C', 'priority' => '7 days']);
         register_admin_help_tab('upload.php', ['id' => 'd', 'title' => 'D']);",
    )?;
    let tabs = area.pages().help_tabs(
        &AdminPath::new("upload.php").unwrap(),
        speedyspec_admin_contracts::AdminContext::Site,
    );
    let priorities: Vec<(String, i64)> = tabs.iter().map(|t| (t.id.clone(), t.priority)).collect();
    let want = |id: &str| priorities.iter().find(|(i, _)| i == id).map(|(_, p)| *p);
    check(
        want("a") == Some(0)
            && want("b") == Some(0)
            && want("c") == Some(7)
            && want("d") == Some(10),
        || format!("{priorities:?}"),
    )
}

fn case_screen_callbacks_stored(php: &Php, area: &AdminArea) -> Result<(), String> {
    reset(php)?;
    expect_php(
        php,
        "return register_admin_page('acme.php', ['title' => 'A', 'capability' => 'read', 'component' => 'core/acme', 'screen_setup' => function ($id = '', $query = []) { $GLOBALS['ran'][] = 'setup'; }, 'screen_scripts' => function ($id = '', $query = []) { $GLOBALS['ran'][] = 'scripts'; }, 'screen_render' => function ($id = '', $query = []) { $GLOBALS['ran'][] = 'render'; }]);",
        Value::Bool(true),
    )?;
    let page = area
        .pages()
        .get(&AdminPath::new("acme.php").unwrap())
        .ok_or("not registered")?;
    let setup = page.screen_setup.ok_or("screen_setup not stored")?;
    let scripts = page.screen_scripts.ok_or("screen_scripts not stored")?;
    let render = page.screen_render.ok_or("screen_render not stored")?;
    setup
        .call("toplevel_page_acme", &BTreeMap::new())
        .map_err(|e| e.to_string())?;
    scripts
        .call("toplevel_page_acme", &BTreeMap::new())
        .map_err(|e| e.to_string())?;
    render
        .call("toplevel_page_acme", &BTreeMap::new())
        .map_err(|e| e.to_string())?;
    expect_php(
        php,
        "return implode(',', $GLOBALS['ran']);",
        s("setup,scripts,render"),
    )
}

fn case_screen_callback_gets_args(php: &Php, area: &AdminArea) -> Result<(), String> {
    reset(php)?;
    expect_php(
        php,
        "return register_admin_page('args.php', ['title' => 'A', 'capability' => 'read', 'component' => 'core/args', 'screen_setup' => function ($id = '', $query = []) { $GLOBALS['seen'] = $id . '|' . json_encode($query); }]);",
        Value::Bool(true),
    )?;
    let page = area
        .pages()
        .get(&AdminPath::new("args.php").unwrap())
        .ok_or("not registered")?;
    let setup = page.screen_setup.ok_or("screen_setup not stored")?;
    let query = BTreeMap::from([("page".to_owned(), "acme".to_owned())]);
    setup
        .call("toplevel_page_acme", &query)
        .map_err(|e| e.to_string())?;
    expect_php(
        php,
        "return $GLOBALS['seen'];",
        s("toplevel_page_acme|{\"page\":\"acme\"}"),
    )
}

fn case_component_is_any_string(php: &Php, area: &AdminArea) -> Result<(), String> {
    reset(php)?;
    expect_php(
        php,
        "return register_admin_page('plain.php', ['title' => 'P', 'capability' => 'read', 'component' => 'Plain_Component', 'module' => 'm.js']);",
        Value::Bool(true),
    )?;
    expect_php(
        php,
        "return register_admin_component_replacement('Plain_Component', 'acme/p.js', ['implements' => '1.0.0']);",
        Value::Bool(true),
    )?;
    let page = area
        .pages()
        .get(&AdminPath::new("plain.php").unwrap())
        .ok_or("not registered")?;
    check(page.component.as_str() == "Plain_Component", || {
        format!("{:?}", page.component)
    })
}

fn case_menu_label_unset_is_none(php: &Php, area: &AdminArea) -> Result<(), String> {
    reset(php)?;
    expect_php(
        php,
        "return register_admin_page('nolabel.php', ['title' => 'T', 'capability' => 'read', 'component' => 'core/x', 'menu' => ['position' => 5]]);",
        Value::Bool(true),
    )?;
    let page = area
        .pages()
        .get(&AdminPath::new("nolabel.php").unwrap())
        .ok_or("not registered")?;
    let label = page.menu.ok_or("no menu")?.label;
    check(label.is_none(), || format!("{label:?}"))
}

/// A `wp-admin/` with the screen files the legacy cases name, as `ABSPATH`.
fn admin_root() -> std::path::PathBuf {
    std::env::temp_dir().join(format!("ss-admin-php-{}", std::process::id()))
}

fn admin_files(php: &Php) -> Result<(), String> {
    let root = admin_root();
    let admin = root.join("wp-admin");
    std::fs::create_dir_all(&admin).map_err(|e| e.to_string())?;
    for file in [
        "options-general.php",
        "admin.php",
        "admin-ajax.php",
        "post.php",
    ] {
        std::fs::write(admin.join(file), "<?php\n").map_err(|e| e.to_string())?;
    }
    run(
        php,
        &format!(
            "if (!defined('ABSPATH')) {{ define('ABSPATH', '{}/'); }}",
            root.display()
        ),
    )?;
    Ok(())
}

/// The shell's `page_screen` (`_wp_admin_page_screen()`) and `menu_refuses_screen`
/// (`_wp_admin_menu_refuses_screen()`) over the classic menu.
fn case_page_screen_and_menu_refusal(php: &Php, area: &AdminArea) -> Result<(), String> {
    use speedyspec_admin_contracts::AdminContext;
    use speedyspec_admin_php::{AdminHosting, PhpShellHelpers};
    use speedyspec_admin_shell::ShellHelpers;
    reset(php)?;
    admin_files(php)?;
    run(
        php,
        "add_action('admin_menu', function () { add_menu_page('Acme', 'Acme', 'read', 'acme', 'phpinfo'); });
        $GLOBALS['submenu']['options-general.php'][10] = ['General', 'manage_options', 'options-general.php'];",
    )?;
    let helpers =
        PhpShellHelpers::new(AdminHosting::default()).with_classic_admin(area.classic_admin());
    let plugin = helpers.page_screen("admin.php?page=acme&tab=2", AdminContext::Site);
    check(
        plugin.screen_id == "toplevel_page_acme"
            && plugin.hook_suffix.as_deref() == Some("toplevel_page_acme")
            && plugin.plugin_page.as_deref() == Some("acme")
            && plugin.pagenow.as_deref() == Some("admin.php")
            && plugin.query.get("tab").map(String::as_str) == Some("2"),
        || format!("{plugin:?}"),
    )?;
    for (lookup, context, id) in [
        ("edit.php", AdminContext::Site, "edit-post"),
        ("edit.php?post_type=page", AdminContext::Site, "edit-page"),
        ("edit.php?post_type=nope", AdminContext::Site, "edit-post"),
        ("index.php", AdminContext::Site, "dashboard"),
        (
            "network/index.php",
            AdminContext::Network,
            "dashboard-network",
        ),
        ("options-general.php", AdminContext::Site, "options-general"),
    ] {
        let screen = helpers.page_screen(lookup, context);
        check(
            screen.screen_id == id && screen.plugin_page.is_none(),
            || format!("{lookup}: {screen:?}"),
        )?;
    }
    // The menu lets a user with manage_options in, and refuses one without; never another context, a path that is
    // no screen, or a signed-out user.
    check(
        !helpers.menu_refuses_screen("options-general.php", AdminContext::Site),
        || "refused with the capability".into(),
    )?;
    run(php, "unset($GLOBALS['caps']['manage_options']);")?;
    check(
        helpers.menu_refuses_screen("options-general.php", AdminContext::Site),
        || "not refused without the capability".into(),
    )?;
    check(
        !helpers.menu_refuses_screen("options-general.php", AdminContext::Network)
            && !helpers.menu_refuses_screen("admin-ajax.php", AdminContext::Site),
        || "refused another context or a non-screen".into(),
    )?;
    run(php, "$GLOBALS['user_id'] = 0;")?;
    check(
        !helpers.menu_refuses_screen("options-general.php", AdminContext::Site),
        || "refused a signed-out user".into(),
    )
}

fn case_resolve_legacy(php: &Php, area: &AdminArea) -> Result<(), String> {
    use speedyspec_admin_contracts::ClassicAdmin;
    use speedyspec_operation_contracts::Value as Neutral;
    reset(php)?;
    admin_files(php)?;
    run(
        php,
        "$GLOBALS['submenu']['options-general.php'][10] = ['General', 'manage_options', 'options-general.php'];",
    )?;
    let admin = area.classic_admin();
    let page = admin
        .resolve_legacy("options-general.php", Some(1))
        .ok_or("options-general.php did not resolve")?;
    let want = Neutral::map([
        (
            "path".to_owned(),
            Neutral::String("options-general.php".into()),
        ),
        ("title".to_owned(), Neutral::String("General".into())),
        (
            "component".to_owned(),
            Neutral::String("core/legacy".into()),
        ),
        (
            "legacy".to_owned(),
            Neutral::map([(
                "src".to_owned(),
                Neutral::String("/wp-admin/options-general.php".into()),
            )]),
        ),
    ]);
    check(page == want, || format!("{page:?}"))?;
    // An unlisted screen needs `read`; a request handler, a missing file or no user never resolves.
    check(
        admin.resolve_legacy("post.php?post=1", Some(1)).is_some(),
        || "post.php refused".into(),
    )?;
    check(
        admin.resolve_legacy("admin-ajax.php", Some(1)).is_none(),
        || "admin-ajax.php resolved".into(),
    )?;
    check(admin.resolve_legacy("nope.php", Some(1)).is_none(), || {
        "nope.php resolved".into()
    })?;
    check(
        admin.resolve_legacy("../wp-config.php", Some(1)).is_none(),
        || "traversal resolved".into(),
    )?;
    check(
        admin.resolve_legacy("options-general.php", None).is_none(),
        || "resolved signed out".into(),
    )?;
    reset(php)?;
    admin_files(php)?;
    run(
        php,
        "unset($GLOBALS['caps']['manage_options']); $GLOBALS['submenu']['options-general.php'][10] = ['General', 'manage_options', 'options-general.php'];",
    )?;
    check(
        area.classic_admin()
            .resolve_legacy("options-general.php", Some(1))
            .is_none(),
        || "resolved without manage_options".into(),
    )
}

fn case_importer_screen(php: &Php, area: &AdminArea) -> Result<(), String> {
    use speedyspec_admin_contracts::ClassicAdmin;
    use speedyspec_operation_contracts::Value as Neutral;
    reset(php)?;
    admin_files(php)?;
    run(
        php,
        "$GLOBALS['caps']['import'] = true; $GLOBALS['wp_importers']['wordpress'] = ['WordPress', 'Import posts', 'phpinfo'];",
    )?;
    let admin = area.classic_admin();
    let screen = admin
        .importer_screen("admin.php?import=wordpress")
        .ok_or("no importer screen")?;
    let field = |v: &Neutral, k: &str| match v {
        Neutral::Map(m) => m.get(k).cloned(),
        _ => None,
    };
    check(
        field(&screen, "menuCurrent") == Some(Neutral::String("import.php".into()))
            && field(&screen, "title") == Some(Neutral::String("Import".into())),
        || format!("{screen:?}"),
    )?;
    check(
        admin.resolve_legacy("admin.php?import=wordpress", Some(1)) == Some(screen),
        || "resolve_legacy differs from the importer screen".into(),
    )?;
    let invalid = admin
        .importer_screen("admin.php?import=no%20such")
        .ok_or("no answer for an invalid importer")?;
    check(
        field(&invalid, "redirect") == Some(Neutral::String("import.php?invalid=no%20such".into())),
        || format!("{invalid:?}"),
    )?;
    check(
        admin
            .resolve_legacy("admin.php?import=nope", Some(1))
            .is_none(),
        || "resolve_legacy gave an importer redirect".into(),
    )?;
    check(
        admin
            .importer_screen("admin.php?page=x&import=wordpress")
            .is_none(),
        || "a plugin page answered as an importer".into(),
    )?;
    reset(php)?;
    admin_files(php)?;
    let refused = area
        .classic_admin()
        .importer_screen("admin.php?import=wordpress")
        .ok_or("no answer without import")?;
    check(
        field(&refused, "code") == Some(Neutral::String("rest_forbidden".into())),
        || format!("{refused:?}"),
    )
}

fn case_importer_on_admin_init(php: &Php, area: &AdminArea) -> Result<(), String> {
    use speedyspec_admin_contracts::ClassicAdmin;
    use speedyspec_operation_contracts::Value as Neutral;
    reset(php)?;
    admin_files(php)?;
    // As the WordPress Importer registers itself.
    run(
        php,
        "$GLOBALS['caps']['import'] = true; add_action('admin_init', function () { $GLOBALS['wp_importers']['wordpress'] = ['WordPress', 'Import posts', 'phpinfo']; });",
    )?;
    let screen = area
        .classic_admin()
        .importer_screen("admin.php?import=wordpress")
        .ok_or("no importer screen")?;
    check(
        matches!(&screen, Neutral::Map(m) if m.contains_key("legacy")),
        || format!("{screen:?}"),
    )
}

fn case_admin_init_once(php: &Php, area: &AdminArea) -> Result<(), String> {
    reset(php)?;
    run(
        php,
        "$GLOBALS['order'] = []; add_action('admin_menu', function () { $GLOBALS['order'][] = 'admin_menu'; }); add_action('admin_init', function () { $GLOBALS['order'][] = 'admin_init:' . ($GLOBALS['pagenow'] ?? 'null'); });
         $GLOBALS['pagenow'] = 'edit.php';",
    )?;
    area.classic_menu()
        .entries(Some(1))
        .map_err(|e| e.to_string())?;
    area.classic_menu()
        .entries(Some(1))
        .map_err(|e| e.to_string())?;
    // After the menu, with the request's globals back.
    expect_php(
        php,
        "return implode(',', $GLOBALS['order']);",
        s("admin_menu,admin_init:edit.php"),
    )?;
    // Not again when something already fired it.
    reset(php)?;
    run(
        php,
        "$GLOBALS['inits'] = 0; add_action('admin_init', function () { $GLOBALS['inits']++; }); do_action('admin_init');",
    )?;
    area.classic_menu()
        .entries(Some(1))
        .map_err(|e| e.to_string())?;
    expect_php(php, "return $GLOBALS['inits'];", Value::Int(1))?;
    // Not for a user the dashboard refuses.
    reset(php)?;
    run(
        php,
        "$GLOBALS['inits'] = 0; $GLOBALS['denied'] = 0; add_action('admin_init', function () { $GLOBALS['inits']++; }); add_action('admin_page_access_denied', function () { $GLOBALS['denied']++; }); add_action('admin_menu', function () { $GLOBALS['_wp_menu_nopriv']['index.php'] = true; });",
    )?;
    area.classic_menu()
        .entries(Some(1))
        .map_err(|e| e.to_string())?;
    // As menu.php: admin_page_access_denied, then the wp_die() wp_admin_load_classic_menu() catches.
    expect_php(
        php,
        "return [$GLOBALS['inits'], $GLOBALS['denied']];",
        php_values(vec![Value::Int(0), Value::Int(1)]),
    )
}

const NATIVE_PAGES: &str = "register_admin_page('index.php', ['title' => 'Dashboard', 'capability' => 'read', 'component' => 'core/dashboard', 'menu' => ['label' => 'Dashboard', 'position' => 2]]);
     register_admin_page('upload.php', ['title' => 'Media', 'capability' => 'read', 'component' => 'core/upload', 'menu' => ['label' => 'Media', 'position' => 10]]);";

fn served(area: &AdminArea) -> Result<Vec<String>, String> {
    let menu = area.menu().build(Some(1)).map_err(|e| e.to_string())?;
    Ok(menu.0.iter().map(|e| e.path.as_str().to_owned()).collect())
}

fn case_served_menu_order(php: &Php, area: &AdminArea) -> Result<(), String> {
    reset(php)?;
    run(php, NATIVE_PAGES)?;
    run(
        php,
        "add_action('admin_menu', function () { add_menu_page('Acme', 'Acme', 'read', 'acme', 'phpinfo', '', 30); });
         add_filter('custom_menu_order', '__return_true');
         add_filter('menu_order', function ($order) { return ['upload.php', 'acme']; });",
    )?;
    let paths = served(area)?;
    // The core screens are in $menu as wp-admin/menu.php's items, so menu_order moves them like any other: its
    // items first, in its order, then the rest in the menu's order.
    check(
        paths
            == [
                "upload.php",
                "admin.php?page=acme",
                "index.php",
                "profile.php",
                "options-general.php",
            ],
        || format!("{paths:?}"),
    )
}

fn case_served_natcase(php: &Php, area: &AdminArea) -> Result<(), String> {
    reset(php)?;
    run(
        php,
        "register_admin_page('native.php', ['title' => 'Native', 'capability' => 'read', 'component' => 'core/native', 'menu' => ['label' => 'Native', 'position' => 26]]);
         $GLOBALS['menu']['26.1234'] = ['Late', 'read', 'late.php', '', 'menu-top', 'late', ''];
         $GLOBALS['menu']['26.5'] = ['Early', 'read', 'early.php', '', 'menu-top', 'early', ''];",
    )?;
    let paths = served(area)?;
    // A core screen wp-admin/menu.php does not list sits at its position's key, sorted with the others.
    check(
        paths
            == [
                "index.php",
                "upload.php",
                "native.php",
                "early.php",
                "late.php",
                "profile.php",
                "options-general.php",
            ],
        || format!("{paths:?}"),
    )
}

fn case_served_positions(php: &Php, area: &AdminArea) -> Result<(), String> {
    reset(php)?;
    run(php, NATIVE_PAGES)?;
    run(
        php,
        "add_action('admin_menu', function () { add_menu_page('Acme', 'Acme', 'read', 'acme', 'phpinfo', '', 3); add_menu_page('Last', 'Last', 'read', 'last', 'phpinfo'); add_submenu_page('upload.php', 'Tool', 'Tool', 'read', 'media-tool', 'phpinfo'); });",
    )?;
    let menu = area.menu().build(Some(1)).map_err(|e| e.to_string())?;
    let paths: Vec<&str> = menu.0.iter().map(|e| e.path.as_str()).collect();
    // As WordPress: Dashboard (2) first, the plugin at its position (3), Media (10), Profile (70), Settings (80),
    // the plugin with no position after core's last key (99).
    check(
        paths
            == [
                "index.php",
                "admin.php?page=acme",
                "upload.php",
                "profile.php",
                "options-general.php",
                "admin.php?page=last",
            ],
        || format!("{paths:?}"),
    )?;
    // Media's own items first (menu.php's Library and Add Media File), then the plugin's submenu page. No
    // wp-admin/upload.php in the stand-in release, so it links through admin.php, as _wp_admin_menu_sub_item_path()
    // decides.
    let media: Vec<&str> = menu.0[2].children.iter().map(|c| c.path.as_str()).collect();
    check(
        menu.0[2].label == "Media"
            && media == ["upload.php", "media-new.php", "admin.php?page=media-tool"],
        || format!("{:?}", menu.0[2]),
    )
}

fn case_served_integer_positions(php: &Php, area: &AdminArea) -> Result<(), String> {
    reset(php)?;
    run(
        php,
        "foreach (['a' => 10, 'b' => 5.5, 'c' => '3', 'd' => 5] as $name => $position) {
             register_admin_page(\"$name.php\", ['title' => $name, 'capability' => 'read', 'component' => \"acme/$name\", 'module' => 'm.js', 'menu' => ['label' => $name, 'position' => $position]]);
         }",
    )?;
    let paths = served(area)?;
    // `is_int()`: 5.5 and '3' are no position, so they are appended.
    // After the classic menu (Dashboard, Media, Profile, Settings), as merge_pages_into_menu() appends them.
    check(
        paths
            == [
                "index.php",
                "upload.php",
                "profile.php",
                "options-general.php",
                "d.php",
                "a.php",
                "b.php",
                "c.php",
            ],
        || format!("{paths:?}"),
    )
}

fn case_served_orphan_child(php: &Php, area: &AdminArea) -> Result<(), String> {
    reset(php)?;
    run(
        php,
        "register_admin_page('acme-reports.php', ['title' => 'Reports', 'capability' => 'read', 'component' => 'acme/reports', 'module' => 'm.js', 'menu' => ['label' => 'Reports', 'parent' => 'acme.php']]);",
    )?;
    let paths = served(area)?;
    check(
        paths
            == [
                "index.php",
                "upload.php",
                "profile.php",
                "options-general.php",
                "acme-reports.php",
            ],
        || format!("{paths:?}"),
    )
}

fn case_admin_init_redirect_guarded(php: &Php, area: &AdminArea) -> Result<(), String> {
    reset(php)?;
    // An activation welcome screen: redirect and exit on admin_init.
    run(
        php,
        "add_action('admin_init', function () { if (wp_redirect('http://x.test/wp-admin/welcome.php')) { exit; } });",
    )?;
    let built = area.classic_menu().entries(Some(1));
    check(built.is_err(), || {
        format!("the exit did not end the build: {built:?}")
    })?;
    expect_php(
        php,
        "$r = _wp_admin_admin_init_exit_response(); return [$r['code'], $r['message'], $r['data']['status'], $r['data']['location']];",
        php_values(vec![
            s("admin_init_redirect"),
            s("A plugin redirected the admin while it started."),
            Value::Int(409),
            s("http://x.test/wp-admin/welcome.php"),
        ]),
    )?;
    // The guard stays on for the shutdown handler; turned off here so this test's request ends quietly.
    run(php, "$GLOBALS['_wp_admin_init_guard'] = null;")?;
    // A hook that returns turns the guard off, and leaves redirects alone.
    reset(php)?;
    run(
        php,
        "add_action('admin_init', function () { $GLOBALS['ok'] = true; });",
    )?;
    area.classic_menu()
        .entries(Some(1))
        .map_err(|e| e.to_string())?;
    expect_php(
        php,
        "return _wp_admin_admin_init_exit_response();",
        Value::Null,
    )?;
    expect_php(
        php,
        "return has_filter('wp_redirect', '_wp_admin_redirect_filter');",
        Value::Bool(false),
    )
}

/// `wp_admin_core_page_data_callback`: `null` only for a site page whose data a registrar gave from Rust.
fn case_core_page_data_filter(php: &Php, _: &AdminArea) -> Result<(), String> {
    let filtered = |path: &str, context: &str| {
        format!(
            "return apply_filters('wp_admin_core_page_data_callback', 'core_data', '{path}', '{context}');"
        )
    };
    reset_with_rust_page(php)?;
    expect_php(php, &filtered("rust.php", "site"), Value::Null)?;
    expect_php(php, &filtered("rust.php", "network"), s("core_data"))?;
    expect_php(php, &filtered("other.php", "site"), s("core_data"))?;
    // A request whose registrars gave no Rust data.
    reset(php)?;
    expect_php(php, &filtered("rust.php", "site"), s("core_data"))
}

/// A theme that redirects to its welcome page and exits on `after_switch_theme`, in an `ss-admin-api/v1` request.
fn case_after_switch_theme_redirect(php: &Php, _: &AdminArea) -> Result<(), String> {
    reset(php)?;
    run(
        php,
        "$_GET['rest_route'] = '/ss-admin-api/v1/router';
         add_action('after_switch_theme', function () { if (wp_redirect('http://x.test/wp-admin/themes.php?page=welcome')) { exit; } });",
    )?;
    let switched = run(
        php,
        "do_action('after_switch_theme', 'Old', null); return 'returned';",
    );
    check(switched.is_err(), || {
        format!("the exit did not end the request: {switched:?}")
    })?;
    expect_php(
        php,
        "$r = _wp_admin_admin_init_exit_response(); return [$r['code'], $r['message'], $r['data']['status'], $r['data']['location']];",
        php_values(vec![
            s("admin_init_redirect"),
            s(
                "The activated theme, or a plugin, redirected the admin after the theme was switched.",
            ),
            Value::Int(409),
            s("http://x.test/wp-admin/themes.php?page=welcome"),
        ]),
    )?;
    // Turned off here so this test's request ends quietly.
    run(php, "$GLOBALS['_wp_admin_init_guard'] = null;")?;
    Ok(())
}

/// Callbacks that return: what they print is discarded, the guard ends and the redirect filter goes.
fn case_after_switch_theme_returns(php: &Php, _: &AdminArea) -> Result<(), String> {
    reset(php)?;
    run(
        php,
        "$_GET['rest_route'] = '/ss-admin-api/v1/router';
         add_action('after_switch_theme', function () { echo 'printed'; ob_start(); echo 'nested'; });",
    )?;
    expect_php(
        php,
        "$level = ob_get_level(); ob_start(); do_action('after_switch_theme', 'Old', null); $printed = ob_get_clean();
         return [$printed, ob_get_level() === $level, _wp_admin_admin_init_exit_response(), has_filter('wp_redirect', '_wp_admin_redirect_filter'), $GLOBALS['_ss_admin_after_switch_theme_level'] ?? null];",
        php_values(vec![
            s(""),
            Value::Bool(true),
            Value::Null,
            Value::Bool(false),
            Value::Null,
        ]),
    )
}

/// Any other request: the callbacks run as they would, unguarded.
fn case_after_switch_theme_elsewhere(php: &Php, _: &AdminArea) -> Result<(), String> {
    reset(php)?;
    run(
        php,
        "$_GET['rest_route'] = '/wp/v2/posts';
         add_action('after_switch_theme', function () { echo 'printed'; $GLOBALS['guarded'] = isset($GLOBALS['_wp_admin_init_guard']); });",
    )?;
    expect_php(
        php,
        "ob_start(); do_action('after_switch_theme', 'Old', null); return [ob_get_clean(), $GLOBALS['guarded']];",
        php_values(vec![s("printed"), Value::Bool(false)]),
    )
}

/// An admin API request in path form, with no `rest_route` query (`after_switch_theme` runs on `init`, before the
/// request is parsed): the pretty `/wp-json/…` and the PATHINFO `/index.php/wp-json/…` are both guarded.
fn case_after_switch_theme_rest_paths(php: &Php, _: &AdminArea) -> Result<(), String> {
    for uri in [
        "/wp-json/ss-admin-api/v1/router",
        "/index.php/wp-json/ss-admin-api/v1/router?path=themes.php",
    ] {
        reset(php)?;
        run(
            php,
            &format!(
                "unset($_GET['rest_route']); $_SERVER['REQUEST_URI'] = '{uri}';
                 add_action('after_switch_theme', function () {{ echo 'printed'; $GLOBALS['guarded'] = isset($GLOBALS['_wp_admin_init_guard']); }});"
            ),
        )?;
        expect_php(
            php,
            "ob_start(); do_action('after_switch_theme', 'Old', null); return [ob_get_clean(), $GLOBALS['guarded'], isset($GLOBALS['_wp_admin_init_guard'])];",
            php_values(vec![s(""), Value::Bool(true), Value::Bool(false)]),
        )
        .map_err(|e| format!("{uri}: {e}"))?;
    }
    Ok(())
}

/// A `rest_route` query that is not a string names no route, whatever the path says: unguarded, as in the reference.
fn case_after_switch_theme_non_string_route(php: &Php, _: &AdminArea) -> Result<(), String> {
    reset(php)?;
    run(
        php,
        "$_GET['rest_route'] = ['/ss-admin-api/v1/router']; $_SERVER['REQUEST_URI'] = '/wp-json/ss-admin-api/v1/router';
         add_action('after_switch_theme', function () { echo 'printed'; $GLOBALS['guarded'] = isset($GLOBALS['_wp_admin_init_guard']); });",
    )?;
    expect_php(
        php,
        "ob_start(); do_action('after_switch_theme', 'Old', null); return [ob_get_clean(), $GLOBALS['guarded']];",
        php_values(vec![s("printed"), Value::Bool(false)]),
    )
}

/// WordPress's own pair (`_wp_admin_guard_after_switch_theme()`, `_wp_admin_end_after_switch_theme_guard()`), hooked
/// on `after_switch_theme`, guards the switch: the Rust guard stands aside, so it is never guarded twice. (Without
/// the pair, the cases above: the Rust guard guards.)
fn case_after_switch_theme_wordpress_pair(php: &Php, _: &AdminArea) -> Result<(), String> {
    reset(php)?;
    run(
        php,
        "$_GET['rest_route'] = '/ss-admin-api/v1/router';
         if (!function_exists('_wp_admin_guard_after_switch_theme')) { function _wp_admin_guard_after_switch_theme() { $GLOBALS['php_guard'][] = 'start'; } }
         if (!function_exists('_wp_admin_end_after_switch_theme_guard')) { function _wp_admin_end_after_switch_theme_guard() { $GLOBALS['php_guard'][] = 'end'; } }
         add_action('after_switch_theme', '_wp_admin_guard_after_switch_theme', PHP_INT_MIN, 0);
         add_action('after_switch_theme', '_wp_admin_end_after_switch_theme_guard', PHP_INT_MAX, 0);
         add_action('after_switch_theme', function () { echo 'printed'; $GLOBALS['seen'] = [isset($GLOBALS['_wp_admin_init_guard']), isset($GLOBALS['_ss_admin_after_switch_theme_level']), $GLOBALS['php_guard']]; });",
    )?;
    expect_php(
        php,
        "ob_start(); do_action('after_switch_theme', 'Old', null); return [ob_get_clean(), $GLOBALS['seen'], $GLOBALS['php_guard']];",
        php_values(vec![
            s("printed"),
            php_values(vec![
                Value::Bool(false),
                Value::Bool(false),
                php_values(vec![s("start")]),
            ]),
            php_values(vec![s("start"), s("end")]),
        ]),
    )
}

fn case_editor_plugin_page_under_settings(php: &Php, area: &AdminArea) -> Result<(), String> {
    reset(php)?;
    run(
        php,
        "unset($GLOBALS['caps']['manage_options']); $GLOBALS['caps']['edit_posts'] = true;
         register_admin_page('options-general.php', ['title' => 'Settings', 'capability' => 'manage_options', 'component' => 'core/settings', 'menu' => ['label' => 'Settings', 'position' => 80]]);
         register_admin_page('options-writing.php', ['title' => 'Writing', 'capability' => 'manage_options', 'component' => 'core/writing', 'menu' => ['label' => 'Writing', 'parent' => 'options-general.php']]);
         add_action('admin_menu', function () { add_options_page('Acme', 'Acme', 'edit_posts', 'acme', 'phpinfo'); });",
    )?;
    let menu = area.menu().build(Some(1)).map_err(|e| e.to_string())?;
    // As WordPress: Settings stays for the editor, pointing at the one item they may open.
    let settings = menu
        .0
        .iter()
        .find(|e| e.label == "Settings")
        .ok_or_else(|| format!("{menu:?}"))?;
    let children: Vec<&str> = settings.children.iter().map(|c| c.label.as_str()).collect();
    check(
        settings.path.as_str() == "admin.php?page=acme" && children == ["Acme"],
        || format!("{settings:?}"),
    )
}

fn case_users_profile_back_compat(php: &Php, area: &AdminArea) -> Result<(), String> {
    reset(php)?;
    run(php, "$GLOBALS['caps']['list_users'] = true;")?;
    area.classic_menu()
        .entries(Some(1))
        .map_err(|e| e.to_string())?;
    expect_php(
        php,
        "return [$GLOBALS['_wp_real_parent_file']['profile.php'] ?? null, isset($GLOBALS['_wp_real_parent_file']['users.php'])];",
        php_values(vec![s("users.php"), Value::Bool(false)]),
    )?;
    reset(php)?;
    area.classic_menu()
        .entries(Some(1))
        .map_err(|e| e.to_string())?;
    expect_php(
        php,
        "return [$GLOBALS['_wp_real_parent_file']['users.php'] ?? null, isset($GLOBALS['_wp_real_parent_file']['profile.php'])];",
        php_values(vec![s("profile.php"), Value::Bool(false)]),
    )
}

fn php_values(values: Vec<Value>) -> Value {
    Value::Array(
        values
            .into_iter()
            .enumerate()
            .map(|(i, v)| (speedyspec_hooks::Key::Int(i as i64), v))
            .collect(),
    )
}

fn php_list(values: &[&str]) -> Value {
    php_values(values.iter().map(|v| s(v)).collect())
}

fn main() -> ExitCode {
    if let Err(err) = release_files() {
        println!("FAILED: the stand-in release: {err}");
        return ExitCode::FAILURE;
    }
    let container = Rc::new(Container::new());
    let hooks = WpHooksArea::new(container.clone(), Rc::new(MemoryHookStore::new()));
    let admin = AdminArea::new(container.clone(), request_object());
    admin.add_registrar(Rc::new(rust_page_registrar));
    admin.serve_extensions();
    bearer::set_container(container.clone());
    admin.set_hosting(hosting::hosting(true));
    let areas: Vec<Rc<dyn NativeArea>> = vec![
        Rc::new(hooks),
        Rc::new(admin.clone()),
        Rc::new(shell::CookieArea),
    ];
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
    if let Err(err) = php.eval("wordpress", WORDPRESS) {
        println!("FAILED: WordPress stand-ins: {err}");
        return ExitCode::FAILURE;
    }
    let mut failed = 0;
    for (name, case) in CASES {
        match case(&php, &admin) {
            Ok(()) => println!("ok: {name}"),
            Err(why) => {
                failed += 1;
                println!("FAILED: {name}: {why}");
            }
        }
    }
    drop(php);
    let _ = std::fs::remove_dir_all(admin_root());
    if failed == 0 {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}

/// A plugin screen fires `admin_init` itself, inside its screen: the menu built after it says so does not; it is owed
/// only while it has not fired; and the next request fires it with the menu again.
fn case_admin_init_deferred(php: &Php, area: &AdminArea) -> Result<(), String> {
    let helpers = PhpShellHelpers::new(AdminHosting::from_env(&[]).map_err(|e| e.to_string())?);
    let count_inits =
        "$GLOBALS['inits'] = 0; add_action('admin_init', function () { $GLOBALS['inits']++; });";
    reset(php)?;
    run(php, count_inits)?;
    check(helpers.defer_admin_init(), || "admin_init is owed".into())?;
    area.classic_menu()
        .entries(Some(1))
        .map_err(|e| e.to_string())?;
    expect_php(php, "return $GLOBALS['inits'];", Value::Int(0))?;
    // Already fired in this request: not owed.
    reset(php)?;
    run(php, "do_action('admin_init');")?;
    check(!helpers.defer_admin_init(), || {
        "admin_init already fired".into()
    })?;
    // The next request's menu fires it again.
    reset(php)?;
    run(php, count_inits)?;
    area.classic_menu()
        .entries(Some(1))
        .map_err(|e| e.to_string())?;
    expect_php(php, "return $GLOBALS['inits'];", Value::Int(1))
}

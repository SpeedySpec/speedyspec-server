//! The settings screens' PHP edge: `PhpSettingsHelpers` calls WordPress's helpers in PHP and keeps a plugin's die or
//! exception where `take_failure()` sees it; the legacy bridge fills `$_POST` and `$_REQUEST` and puts them back;
//! `AdminArea::settings_ports` resolves each optional area as `None` when nothing is bound; and a save run through the
//! settings operations shows `admin_init` the posted values, puts `$_POST` back after an error or a die, and answers a
//! redirect on `admin_init` with 409.
//!
//! PHP boots once per process, so this file has its own `main()` (`harness = false`).

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::process::ExitCode;
use std::rc::Rc;

use speedyspec_admin_contracts::{
    AdminCall, AdminError, ClassicEnvironment, RouteName, ScreenEntry,
};
use speedyspec_admin_php::{AdminArea, PhpClassicEnvironment};
use speedyspec_admin_settings::{
    ActionPrinter, SettingsPorts, SettingsPortsFactory, settings_operations,
};
use speedyspec_admin_shell::{ShellFailure, ShellPorts};
use speedyspec_container::Container;
use speedyspec_hooks::{Key, Value};
use speedyspec_hooks_memory::MemoryHooks;
use speedyspec_php::{BootOptions, NativeArea, Php};
use speedyspec_rest_contracts::RestMethod;
use speedyspec_wp_hooks_contracts::HookApi;
use speedyspec_wp_hooks_memory::MemoryHookStore;
use speedyspec_wp_hooks_php::WpHooksArea;
use speedyspec_wp_object_cache::{CurrentObjectCache, ObjectCachePorts};
use speedyspec_wp_options::{OptionsApi, OptionsDeps};
use speedyspec_wp_options_contracts::Options;
use speedyspec_wp_options_memory::MemoryOptionRepository;
use speedyspec_wp_options_php::PhpSanitizing;
use speedyspec_wp_settings_php::SettingsArea;

/// The WordPress functions the menu, the settings screens and the helpers call, as small stand-ins.
const WORDPRESS: &str = r#"
$GLOBALS['caps'] = ['read' => true, 'manage_options' => true];
$GLOBALS['options'] = ['blogname' => 'Old', 'blogdescription' => '', 'siteurl' => 'http://x.test', 'home' => 'http://x.test', 'admin_email' => 'a@x.test', 'users_can_register' => '0', 'default_role' => 'subscriber', 'timezone_string' => 'UTC', 'gmt_offset' => '0', 'date_format' => 'Y-m-d', 'time_format' => 'H:i', 'start_of_week' => '1', 'WPLANG' => '', 'site_icon' => '0', 'new_admin_email' => '', 'blog_charset' => 'UTF-8'];
$GLOBALS['log'] = [];
function __($text, $domain = 'default') { return $text; }
function _x($text, $context, $domain = 'default') { return "$text|$context"; }
function _n($single, $plural, $number, $domain = 'default') { return 1 == $number ? $single : $plural; }
function esc_html($text) { return htmlspecialchars($text, ENT_QUOTES); }
function esc_attr($text) { return htmlspecialchars($text, ENT_QUOTES); }
function esc_url($url) { return str_replace('&', '&#038;', $url); }
function sanitize_url($url) { return $url; }
function _doing_it_wrong($function_name, $message, $version) { $GLOBALS['wrong'][] = "$function_name|$message|$version"; }
function current_user_can($capability) { return !empty($GLOBALS['caps'][$capability]); }
function plugin_basename($file) { return trim($file, '/'); }
function sanitize_title($title) { return strtolower(preg_replace('/[^A-Za-z0-9]+/', '-', strip_tags($title))); }
function sanitize_html_class($class) { return preg_replace('/[^A-Za-z0-9_-]/', '', $class); }
function sanitize_text_field($text) { return trim(strip_tags($text)); }
function set_url_scheme($url) { return $url; }
function admin_url($path = '') { return 'http://x.test/wp-admin/' . $path; }
function home_url($path = '') { return 'http://x.test' . $path; }
function site_url($path = '') { return 'http://x.test' . $path; }
function add_query_arg(...$a) {
    if (is_array($a[0])) { $url = $a[1]; foreach ($a[0] as $k => $v) { $url .= (str_contains($url, '?') ? '&' : '?') . $k . '=' . $v; } return $url; }
    return $a[2] . (str_contains($a[2], '?') ? '&' : '?') . $a[0] . '=' . $a[1];
}
function get_current_user_id() { return 7; }
function is_user_logged_in() { return true; }
function post_type_exists($post_type) { return in_array($post_type, ['post', 'page'], true); }
function __return_true() { return true; }
function _default_wp_die_handler($message, $title = '', $args = array()) { echo 'died: ' . $message; }
function wp_die($message = '', $title = '', $args = array()) {
    $handler = apply_filters('wp_die_handler', '_default_wp_die_handler');
    call_user_func($handler, $message, $title, $args);
    die();
}
function wp_redirect($location, $status = 302) { $location = apply_filters('wp_redirect', $location, $status); if (!$location) { return false; } $GLOBALS['redirected'] = $location; return true; }
function is_multisite() { return false; }
function validate_file($file) { return preg_match('/\.\.|[\\\/:]/', $file) ? 1 : 0; }
function wp_strip_all_tags($text) { return trim(strip_tags($text)); }
function wp_kses_post($html) { return $html; }
function wp_kses($html, $allowed) { return strip_tags($html, array_keys($allowed)); }
function wp_validate_redirect($location, $fallback = '') { return 'x.test' === parse_url($location, PHP_URL_HOST) ? $location : $fallback; }
function remove_query_arg($key, $query = false) { return $query; }
function wp_removable_query_args() { return ['message']; }
function wp_unslash($value) { return is_array($value) ? array_map('wp_unslash', $value) : (is_string($value) ? stripslashes($value) : $value); }
function absint($number) { return abs((int) $number); }
function number_format_i18n($number, $decimals = 0) { return number_format((float) $number, $decimals); }
function is_main_site() { return true; }
function get_site() { return (object) ['deleted' => '0']; }
function get_transient($name) { return false; }
function set_transient($transient, $value, $expiration = 0) { return true; }
function wp_count_comments() { return (object) ['moderated' => 0, 'approved' => 0]; }
function wp_get_update_data() { return ['counts' => ['plugins' => 0, 'themes' => 0, 'wordpress' => 0, 'translations' => 0, 'total' => 0], 'title' => '']; }
function wp_is_block_theme() { return false; }
function current_theme_supports($feature) { $GLOBALS['log'][] = "current_theme_supports $feature"; return 'menus' === $feature; }
function wp_theme_has_theme_json() { return false; }
function wp_is_valid_icon_name($name) { return false; }
function get_post_types($args = [], $output = 'names') { return []; }
function get_post_type_object($name) { return null; }
function get_taxonomies($args = [], $output = 'names') { return []; }
function get_taxonomies_for_attachments($output = 'names') { return []; }
function load_default_textdomain($locale = null) { return true; }
function _deprecated_argument($function_name, $version, $message) {}
function get_option($option, $default = false) {
    $pre = apply_filters("pre_option_{$option}", false, $option, $default);
    if (false !== $pre) { return $pre; }
    return array_key_exists($option, $GLOBALS['options']) ? $GLOBALS['options'][$option] : $default;
}
function update_option($option, $value, $autoload = null) { $GLOBALS['options'][$option] = sanitize_option($option, $value); return true; }
function add_option($option, $value = '', $deprecated = '', $autoload = null) { $GLOBALS['options'][$option] = $value; return true; }
function delete_option($option) { unset($GLOBALS['options'][$option]); return true; }
function sanitize_option($option, $value) { return apply_filters("sanitize_option_{$option}", $value, $option, $value); }
function get_site_option($option, $default = false) { return 'site_name' === $option ? 'Network' : $default; }
function is_utf8_charset() { return true; }
function get_locale() { return 'en_US'; }
function get_user_locale() { return 'de_DE'; }
function date_i18n($format, $timestamp = false, $gmt = false) { return "date_i18n($format," . var_export($timestamp, true) . ',' . var_export($gmt, true) . ')'; }
function wp_date($format, $timestamp = null) { return "wp_date($format," . var_export($timestamp, true) . ')'; }
function translate_user_role($name) { return "role:$name"; }
function wp_get_timezone_choices($locale = null) {
    return [
        ['group' => 'Europe', 'options' => [['value' => 'Europe/Lisbon', 'label' => 'Lisbon ' . $locale]]],
        ['group' => 'Manual Offsets', 'options' => [['value' => 'UTC+5.75', 'label' => 'UTC+5:45']]],
    ];
}
function wp_sprintf($pattern, ...$args) { return apply_filters('wp_sprintf', vsprintf(preg_replace('/(%(?:\d+\$)?)l/', '${1}s', $pattern), array_map(fn ($a) => is_array($a) ? implode(', ', $a) : $a, $args)), $args); }
function wp_generate_password($length = 12, $special_chars = true) { return apply_filters('random_password', str_repeat($special_chars ? '!' : 'a', $length), $length, $special_chars); }
function wp_timezone_override_offset() { return 1.5; }
function get_post($id) { return 4 === $id ? (object) ['post_status' => 'draft'] : null; }
function get_post_status($id) { return apply_filters('get_post_status', 4 === $id ? 'draft' : false, $id); }
function get_permalink($id) { return 4 === $id ? 'http://x.test/?page_id=4' : false; }
class Test_Locale { public function get_weekday($day) { return ['Sunday', 'Monday'][$day] ?? ''; } }
$GLOBALS['wp_locale'] = new Test_Locale();
/* WP_HTML_Tag_Processor, reduced to what the helper reads: each start tag's attributes, the first of each name. */
class WP_HTML_Tag_Processor {
    private $tags = []; private $at = -1;
    public function __construct($html) {
        preg_match_all('/<([a-zA-Z][a-zA-Z0-9-]*)([^>]*)>/', $html, $found, PREG_SET_ORDER);
        foreach ($found as $tag) {
            $attributes = [];
            preg_match_all('/([^\s=\/]+)(?:\s*=\s*(?:"([^"]*)"|\'([^\']*)\'|([^\s>]+)))?/', $tag[2], $pairs, PREG_SET_ORDER);
            foreach ($pairs as $pair) {
                $name = strtolower($pair[1]);
                if (!array_key_exists($name, $attributes)) {
                    $attributes[$name] = count($pair) > 2 ? html_entity_decode(implode('', array_slice($pair, 2)), ENT_QUOTES) : true;
                }
            }
            $this->tags[] = [strtolower($tag[1]), $attributes];
        }
    }
    public function next_tag($query) { while (++$this->at < count($this->tags)) { if ($this->tags[$this->at][0] === strtolower($query)) { return true; } } return false; }
    public function get_attribute_names_with_prefix($prefix) { return array_keys($this->tags[$this->at][1]); }
    public function get_attribute($name) { return $this->tags[$this->at][1][$name] ?? null; }
}
"#;

/// `wp-includes/admin/menu-functions.php` as WordPress declares its functions, reduced, in the stand-in release.
const MENU_FUNCTIONS: &str = "<?php
function _add_themes_utility_last() {}
function _add_plugin_file_editor_to_tools() {}
function add_menu_classes($menu) { return $menu; }
";

fn release_root() -> std::path::PathBuf {
    std::env::temp_dir().join(format!("ss-admin-settings-{}", std::process::id()))
}

/// The stand-in release's `wp-includes/admin/menu-functions.php`.
fn release_files() -> Result<(), String> {
    let admin = release_root().join("wp-includes/admin");
    std::fs::create_dir_all(&admin).map_err(|e| e.to_string())?;
    std::fs::write(admin.join("menu-functions.php"), MENU_FUNCTIONS).map_err(|e| e.to_string())
}

/// The release's constants and the request as a settings save starts it.
fn release_constants() -> String {
    format!(
        "if (!defined('ABSPATH')) {{ define('ABSPATH', '{}/'); define('WPINC', 'wp-includes'); }}
         $_GET = ['rest_route' => '/ss-admin-api/v1/settings/general'];
         $_POST = ['posted' => 'before'];
         $_REQUEST = $_GET + $_POST;",
        release_root().display()
    )
}

/// User 7 may `read` and `manage_options`.
struct Manager;

impl speedyspec_operation_contracts::Identity for Manager {
    fn can(
        &self,
        user: Option<u64>,
        capability: &str,
        _: &[speedyspec_operation_contracts::Value],
    ) -> bool {
        user == Some(7) && ["read", "manage_options"].contains(&capability)
    }
}

/// What the settings routes never reach here.
struct Unreached;

impl speedyspec_admin_shell::DatabaseHealth for Unreached {
    fn answers(&self) -> bool {
        true
    }
}

impl speedyspec_wp_i18n_contracts::TranslationFileReader for Unreached {
    fn read(
        &self,
        _: &std::path::Path,
    ) -> Result<
        speedyspec_wp_i18n_contracts::RawTranslations,
        speedyspec_wp_i18n_contracts::ReadError,
    > {
        unreachable!("no settings route reads translation files")
    }
}

/// The admin area and the Hook API, as the runtime gives them to the settings ports.
#[derive(Clone)]
struct Env {
    admin: AdminArea,
    hooks: Rc<dyn HookApi>,
    /// The options the shell writes through: WordPress's own functions (`PhpOptions`), or the native options API.
    options: Rc<dyn Options>,
}

impl Env {
    fn shell(&self) -> ShellPorts {
        self.admin.shell_ports(
            Rc::new(Manager),
            self.options.clone(),
            Rc::new(speedyspec_admin_php::PhpMetadata),
            Rc::new(Unreached),
            Rc::new(Unreached),
            "0.0.0-test",
        )
    }

    fn ports(&self) -> SettingsPorts {
        self.admin.settings_ports(self.shell(), self.hooks.clone())
    }

    fn factory(&self) -> SettingsPortsFactory {
        let env = self.clone();
        Rc::new(move || env.ports())
    }
}

/// A route's answer as `{status, body}`.
fn answer_json(
    answer: Result<speedyspec_admin_contracts::AdminReply, AdminError>,
) -> serde_json::Value {
    match answer {
        Ok(reply) => serde_json::json!({ "status": reply.status, "body": to_json(&reply.body) }),
        Err(AdminError::Handler {
            code,
            message,
            status,
        }) => serde_json::json!({ "status": status, "body": { "code": code, "message": message } }),
        Err(AdminError::Unavailable { area }) => {
            serde_json::json!({ "status": 501, "body": { "area": area } })
        }
        Err(other) => serde_json::json!({ "status": 0, "body": other.to_string() }),
    }
}

fn to_json(value: &speedyspec_operation_contracts::Value) -> serde_json::Value {
    use speedyspec_operation_contracts::Value as V;
    match value {
        V::Null => serde_json::Value::Null,
        V::Bool(b) => serde_json::json!(b),
        V::Int(i) => serde_json::json!(i),
        V::Float(f) => serde_json::json!(f),
        V::String(s) => serde_json::json!(s),
        V::List(items) => serde_json::Value::Array(items.iter().map(to_json).collect()),
        V::Map(map) => {
            serde_json::Value::Object(map.iter().map(|(k, v)| (k.clone(), to_json(v))).collect())
        }
        other => serde_json::json!(format!("{other:?}")),
    }
}

/// The JSON body `{name: value, …}` as the REST server gives it.
fn body_of(json: &str) -> speedyspec_operation_contracts::Value {
    fn from(value: &serde_json::Value) -> speedyspec_operation_contracts::Value {
        use speedyspec_operation_contracts::Value as V;
        match value {
            serde_json::Value::Null => V::Null,
            serde_json::Value::Bool(b) => V::Bool(*b),
            serde_json::Value::Number(n) => n
                .as_i64()
                .map_or_else(|| V::Float(n.as_f64().unwrap_or(0.0)), V::Int),
            serde_json::Value::String(s) => V::String(s.clone()),
            serde_json::Value::Array(items) => V::List(items.iter().map(from).collect()),
            serde_json::Value::Object(map) => {
                V::Map(map.iter().map(|(k, v)| (k.clone(), from(v))).collect())
            }
        }
    }
    from(&serde_json::from_str(json).unwrap_or(serde_json::Value::Null))
}

/// Runs the settings operation `name` with `method` and the JSON `body`, as user 7, over `factory`.
fn route(
    factory: SettingsPortsFactory,
    name: &str,
    method: RestMethod,
    body: &str,
) -> Result<serde_json::Value, String> {
    let operation = settings_operations(factory)
        .into_iter()
        .find(|o| o.spec.name.as_str() == name)
        .ok_or_else(|| format!("no operation {name}"))?;
    let call = AdminCall {
        route: RouteName::new(name).map_err(|e| e.to_string())?,
        method,
        path_params: BTreeMap::new(),
        query: BTreeMap::new(),
        body: body_of(body),
        user: Some(7),
        headers: BTreeMap::new(),
        raw_body: body.as_bytes().to_vec(),
    };
    Ok(answer_json(operation.handler.handle(&call)))
}

const UPDATE: &str = "ss-admin-api/settings-general-update";

/// The test's own PHP functions: a settings save from PHP (`test_save( $body )`, for a served request whose
/// `admin_init` exits), and a Settings API field rendered on a classic screen (`test_field_exits()`).
struct Harness(Env);

thread_local! {
    /// The native options API over a memory table (`main` builds it over the Hook API PHP's `add_filter()` uses).
    static NATIVE: RefCell<Option<Rc<OptionsApi>>> = const { RefCell::new(None) };
    /// What `test_field_exits()` saw after the field's callback exited: the fields read again.
    static FIELDS_AFTER_EXIT: RefCell<Option<usize>> = const { RefCell::new(None) };
}

impl NativeArea for Harness {
    fn functions(&self) -> Vec<speedyspec_php::ext_php_rs::builders::FunctionBuilder<'static>> {
        let env = self.0.clone();
        let save = speedyspec_php::native::function("test_save", move |args| {
            let body = match args.first() {
                Some(Value::Str(body)) => body.clone(),
                _ => "{}".to_owned(),
            };
            let answer = route(env.factory(), UPDATE, RestMethod::Post, &body)
                .map_err(|e| speedyspec_php::native::NativeError::throw("Error", e))?;
            Ok(Value::Str(answer.to_string()))
        });
        let env = self.0.clone();
        let field = speedyspec_php::native::function("test_field_exits", move |_| {
            let ports = env.ports();
            let sections = ports.sections.clone().expect("the settings area is bound");
            let classic = PhpClassicEnvironment::new(None, None, None);
            let entry = ScreenEntry {
                screen_id: "options-general".into(),
                query: Default::default(),
                pagenow: None,
                hook_suffix: None,
                plugin_page: None,
                title: Some("General Settings".into()),
                parent_file: Some("options-general.php".into()),
                submenu_file: None,
                typenow: None,
                page_hook: None,
            };
            let scope = classic
                .enter(&entry, None)
                .map_err(|e| speedyspec_php::native::NativeError::throw("Error", e.to_string()))?;
            let part = sections.render_field("general", "default", "acme_exit");
            let after = sections.fields("general", "default").len();
            FIELDS_AFTER_EXIT.with(|f| *f.borrow_mut() = Some(after));
            drop(scope);
            Ok(Value::Str(format!("{part:?}")))
        });
        vec![save, field]
    }
}

struct Collected {
    status: u16,
    headers: Vec<String>,
    body: Vec<u8>,
    params: Vec<(String, String)>,
}

impl speedyspec_php::WebRequest for Collected {
    fn params(&self) -> &[(String, String)] {
        &self.params
    }
    fn read_body(&mut self, _buf: &mut [u8]) -> usize {
        0
    }
    fn send_headers(&mut self, status: u16, headers: &[String]) -> bool {
        self.status = status;
        self.headers = headers.to_vec();
        true
    }
    fn write(&mut self, data: &[u8]) -> bool {
        self.body.extend_from_slice(data);
        true
    }
}

/// Serves `code` (after the stand-ins) as a web request: the status and the body.
fn serve(php: &Php, code: &str) -> Result<(u16, String), String> {
    let dir = release_root().join("served");
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let script = dir.join("index.php");
    std::fs::write(
        &script,
        format!("<?php\n{WORDPRESS}\n{}\n{code}", release_constants()),
    )
    .map_err(|e| e.to_string())?;
    let mut request = Collected {
        status: 0,
        headers: Vec::new(),
        body: Vec::new(),
        params: vec![
            ("SCRIPT_FILENAME".into(), script.display().to_string()),
            ("REQUEST_METHOD".into(), "POST".into()),
            (
                "REQUEST_URI".into(),
                "/wp-json/ss-admin-api/v1/settings/general".into(),
            ),
        ],
    };
    let served = php.serve(&mut request, &script);
    served.result.map_err(|e| e.to_string())?;
    Ok((
        request.status,
        String::from_utf8_lossy(&request.body).into_owned(),
    ))
}

fn run(php: &Php, code: &str) -> Result<Value, String> {
    php.eval("case", code).map_err(|e| e.to_string())
}

fn check(ok: bool, why: impl FnOnce() -> String) -> Result<(), String> {
    if ok { Ok(()) } else { Err(why()) }
}

/// A fresh request with the stand-ins and the release.
fn reset(php: &Php) -> Result<(), String> {
    php.restart_request().map_err(|e| e.to_string())?;
    run(php, WORDPRESS)?;
    run(php, &release_constants())?;
    Ok(())
}

fn s(text: &str) -> Value {
    Value::Str(text.into())
}

fn none_failed(ports: &SettingsPorts) -> Result<(), String> {
    match ports.shell.helpers.take_failure() {
        None => Ok(()),
        Some(failure) => Err(format!("a helper failed: {failure:?}")),
    }
}

// ---- helpers_call_php -----------------------------------------------------------------------------------------------

/// Each helper calls WordPress's function (or PHP's) with the reference's arguments and reads its answer.
fn case_helpers_call_php(php: &Php, env: &Env) -> Result<(), String> {
    reset(php)?;
    let ports = env.ports();
    let h = ports.helpers.as_ref();
    check(h.get_site_option("site_name") == s("Network"), || {
        "get_site_option".into()
    })?;
    check(h.get_site_option("nothing") == Value::Bool(false), || {
        "get_site_option default".into()
    })?;
    check(h.is_utf8_charset(), || "is_utf8_charset".into())?;
    check(h.get_locale() == "en_US", || "get_locale".into())?;
    let got = h.date_i18n("Y", true);
    check(got == "date_i18n(Y,false,true)", || {
        format!("date_i18n {got}")
    })?;
    let got = h.wp_date("T", None);
    check(got == "wp_date(T,NULL)", || format!("wp_date {got}"))?;
    let got = h.wp_date("F", Some(86400));
    check(got == "wp_date(F,86400)", || format!("wp_date ts {got}"))?;
    let tags = h.html_tag_attributes(
        "<p><input type=\"radio\" name='blog_public' value=1 checked><INPUT Name=x name=y value=\"a&amp;b\"></p>",
        "input",
    );
    let want: Vec<Vec<(String, Option<String>)>> = vec![
        vec![
            ("type".into(), Some("radio".into())),
            ("name".into(), Some("blog_public".into())),
            ("value".into(), Some("1".into())),
            ("checked".into(), None),
        ],
        vec![
            ("name".into(), Some("x".into())),
            ("value".into(), Some("a&b".into())),
        ],
    ];
    check(tags == want, || format!("html_tag_attributes {tags:?}"))?;
    let zones = h.timezone_identifiers_list();
    check(
        zones.iter().any(|z| z == "UTC") && zones.iter().any(|z| z == "US/Eastern"),
        || format!("ALL_WITH_BC: {} zones", zones.len()),
    )?;
    let canonical = h.canonical_timezone_identifiers();
    check(
        canonical.iter().any(|z| z == "Europe/Lisbon")
            && !canonical.iter().any(|z| z == "US/Eastern"),
        || "canonical zones".into(),
    )?;
    check(h.esc_attr("a\"b") == "a&quot;b", || "esc_attr".into())?;
    check(h.sprintf("%s of %s", &["1", "2"]) == "1 of 2", || {
        "sprintf".into()
    })?;
    h.error_log("speedyspec admin settings test: error_log reaches PHP");
    check(
        h.translate_with_context("Y-m-d", "timezone date format") == "Y-m-d|timezone date format",
        || "_x".into(),
    )?;
    check(h.translate_plural("one", "many", 2) == "many", || {
        "_n".into()
    })?;
    check(h.weekday(1) == "Monday", || "weekday".into())?;
    check(h.translate_user_role("Editor") == "role:Editor", || {
        "translate_user_role".into()
    })?;
    let choices = h.timezone_choices();
    check(
        choices.len() == 2
            && choices[0].group == "Europe"
            && choices[0].options == [("Europe/Lisbon".to_owned(), "Lisbon de_DE".to_owned())]
            && choices[1].options == [("UTC+5.75".to_owned(), "UTC+5:45".to_owned())],
        || format!("timezone_choices {choices:?}"),
    )?;
    check(h.timezone_in_dst("UTC") == Some(false), || {
        "UTC is never in DST".into()
    })?;
    check(h.timezone_in_dst("Barry/Gary").is_none(), || {
        "a zone PHP refuses".into()
    })?;
    check(h.next_timezone_transition("UTC").is_none(), || {
        "UTC has no transition".into()
    })?;
    let next = h.next_timezone_transition("America/New_York");
    check(next.is_some_and(|t| t.timestamp > 0), || {
        format!("New York {next:?}")
    })?;
    run(
        php,
        "add_filter('sanitize_option_blogname', fn ($v) => trim($v));",
    )?;
    check(
        h.sanitize_option("blogname", s("  Site ")) == s("Site"),
        || "sanitize_option".into(),
    )?;
    run(php, "define('TEST_SETTINGS_CONSTANT', 'on');")?;
    check(
        h.constant("TEST_SETTINGS_CONSTANT") == Some(s("on")),
        || "constant".into(),
    )?;
    check(h.constant("TEST_SETTINGS_UNDEFINED").is_none(), || {
        "undefined constant".into()
    })?;
    let list = Value::Array(vec![(Key::Int(0), s("a")), (Key::Int(1), s("b"))]);
    let got = h.wp_sprintf("%1$s: %2$l", &[s("Pick"), list]);
    check(got == "Pick: a, b", || format!("wp_sprintf {got}"))?;
    check(h.wp_generate_password(4, false) == "aaaa", || {
        "wp_generate_password".into()
    })?;
    check(
        h.connectors_mask_api_key("sk-12345678")
            == "\u{2022}\u{2022}\u{2022}\u{2022}\u{2022}\u{2022}\u{2022}5678",
        || "mask".into(),
    )?;
    check(h.post_row_status(4).as_deref() == Some("draft"), || {
        "post_row_status".into()
    })?;
    check(h.post_row_status(5).is_none(), || "no post".into())?;
    check(h.get_post_status(4).as_deref() == Some("draft"), || {
        "get_post_status".into()
    })?;
    check(h.get_post_status(5).is_none(), || {
        "get_post_status false".into()
    })?;
    check(
        h.get_permalink(4).as_deref() == Some("http://x.test/?page_id=4"),
        || "get_permalink".into(),
    )?;
    check(h.get_permalink(5).is_none(), || {
        "get_permalink false".into()
    })?;
    check(h.current_theme_supports("menus"), || {
        "current_theme_supports".into()
    })?;
    check(!h.current_theme_supports("widgets"), || {
        "current_theme_supports false".into()
    })?;
    none_failed(&ports)
}

/// A plugin filter's `wp_die()` inside a helper is kept for `take_failure()` (as the die it was), and the helper answers
/// empty; an exception likewise, as `Thrown`.
fn case_helper_failures_kept(php: &Php, env: &Env) -> Result<(), String> {
    reset(php)?;
    let ports = env.ports();
    run(
        php,
        "add_filter('get_post_status', function () { wp_die('No status.', '', ['response' => 418]); });",
    )?;
    let status = ports.helpers.get_post_status(4);
    let failure = ports.shell.helpers.take_failure();
    check(
        status.is_none()
            && matches!(&failure, Some(ShellFailure::Died { message, status: 418 }) if message == "No status."),
        || format!("{status:?} {failure:?}"),
    )?;
    run(
        php,
        "add_filter('random_password', function () { throw new RuntimeException('no'); });",
    )?;
    let password = ports.helpers.wp_generate_password(8, true);
    let failure = ports.shell.helpers.take_failure();
    check(
        password.is_empty() && matches!(failure, Some(ShellFailure::Thrown { .. })),
        || format!("{password:?} {failure:?}"),
    )?;
    // A format that asks for more arguments than given: PHP's ArgumentCountError, uncaught in the reference (a fatal
    // error), kept as Thrown, the text empty.
    let text = ports.helpers.sprintf("%s and %s", &["one"]);
    let failure = ports.shell.helpers.take_failure();
    check(
        text.is_empty() && matches!(failure, Some(ShellFailure::Thrown { .. })),
        || format!("sprintf {text:?} {failure:?}"),
    )?;
    // The shell's own helpers and the settings helpers keep their failures in one place.
    run(
        php,
        "add_filter('allowed_options', function () { wp_die('Stop.'); });",
    )?;
    let allowed = ports
        .allowed
        .as_ref()
        .ok_or("allowed is bound")?
        .allowed_options();
    let failure = ports.shell.helpers.take_failure();
    check(
        allowed.is_err()
            && matches!(&failure, Some(ShellFailure::Died { message, .. }) if message == "Stop."),
        || format!("guarded allowed options {allowed:?} {failure:?}"),
    )
}

/// The preview's timezone: both `pre_option_*` callbacks at `PHP_INT_MAX` while the guard lives, removed when it drops,
/// on a normal drop and on a panic.
fn case_preview_timezone_removed(php: &Php, env: &Env) -> Result<(), String> {
    reset(php)?;
    let ports = env.ports();
    let read = "return get_option('timezone_string') . '|' . get_option('gmt_offset');";
    {
        let _guard = ports.helpers.preview_timezone("", s("5.75"));
        let got = run(php, read)?;
        check(got == s("|5.75"), || format!("manual offset {got:?}"))?;
    }
    check(run(php, read)? == s("UTC|0"), || {
        "removed after a drop".into()
    })?;
    {
        let _guard = ports.helpers.preview_timezone("Europe/Lisbon", Value::Null);
        let got = run(php, read)?;
        check(got == s("Europe/Lisbon|1.5"), || {
            format!("named zone {got:?}")
        })?;
        let at = run(
            php,
            "return has_filter('pre_option_gmt_offset', '_ss_admin_settings_preview_gmt_offset');",
        )?;
        check(at == Value::Int(i64::MAX), || format!("priority {at:?}"))?;
    }
    let helpers = ports.helpers.clone();
    let panicked = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let _guard = helpers.preview_timezone("Europe/Lisbon", Value::Null);
        panic!("the preview failed");
    }));
    check(panicked.is_err(), || "it panicked".into())?;
    check(run(php, read)? == s("UTC|0"), || {
        "removed after a panic".into()
    })?;
    none_failed(&ports)
}

/// Avatars forced on (`__return_true` at 100) while the guard lives.
fn case_force_show_avatars(php: &Php, env: &Env) -> Result<(), String> {
    reset(php)?;
    let ports = env.ports();
    let read = "return get_option('show_avatars', 'off');";
    {
        let _forced = ports.helpers.force_show_avatars();
        check(run(php, read)? == Value::Bool(true), || "forced on".into())?;
        let at = run(
            php,
            "return has_filter('pre_option_show_avatars', '__return_true');",
        )?;
        check(at == Value::Int(100), || format!("priority {at:?}"))?;
    }
    check(run(php, read)? == s("off"), || "removed".into())
}

/// The action prints what the printer answers while the guard lives; a printer's failure fails the action as it
/// failed (a die dies under the interception, an exception is thrown).
fn case_print_on_action(php: &Php, env: &Env) -> Result<(), String> {
    reset(php)?;
    let ports = env.ports();
    let printed = "ob_start(); try { do_action('test_list'); } catch (Throwable $e) { ob_end_clean(); return 'threw ' . get_class($e); } return ob_get_clean();";
    {
        let print: ActionPrinter = Rc::new(|| Ok("<ul>list</ul>".to_owned()));
        let _guard = ports
            .helpers
            .print_on_action("test_list", "acme_print_list", print);
        check(run(php, printed)? == s("<ul>list</ul>"), || {
            "printed".into()
        })?;
        // Added under the callback name given, so `has_action()` and `remove_action()` find it by that name.
        let found = run(php, "return has_action('test_list', 'acme_print_list');")?;
        check(found == Value::Int(10), || format!("has_action {found:?}"))?;
        let removed = run(php, "return remove_action('test_list', 'acme_print_list');")?;
        check(removed == Value::Bool(true), || {
            format!("remove_action {removed:?}")
        })?;
        check(run(php, printed)? == s(""), || "removed by name".into())?;
    }
    check(run(php, printed)? == s(""), || "removed".into())?;
    {
        let print: ActionPrinter = Rc::new(|| {
            Err(ShellFailure::Thrown {
                detail: "the list failed".into(),
            })
        });
        let _guard = ports
            .helpers
            .print_on_action("test_list", "acme_print_list", print);
        let got = run(php, printed)?;
        check(got == s("threw Error"), || format!("thrown {got:?}"))?;
    }
    {
        let print: ActionPrinter = Rc::new(|| {
            Err(ShellFailure::Died {
                message: "No list.".into(),
                status: 403,
            })
        });
        let _guard = ports
            .helpers
            .print_on_action("test_list", "acme_print_list", print);
        // Under a classic screen's interception, the die throws (the screen reports the action's error).
        let classic = PhpClassicEnvironment::new(None, None, None);
        let entry = ScreenEntry {
            screen_id: "options-discussion".into(),
            query: Default::default(),
            pagenow: None,
            hook_suffix: None,
            plugin_page: None,
            title: None,
            parent_file: None,
            submenu_file: None,
            typenow: None,
            page_hook: None,
        };
        let scope = classic.enter(&entry, None).map_err(|e| e.to_string())?;
        let ran = scope.do_action("test_list", &[]);
        drop(scope);
        check(
            matches!(&ran, Err(speedyspec_admin_contracts::Interrupted::Died { message, status: 403 }) if message == "No list."),
            || format!("died {ran:?}"),
        )?;
    }
    none_failed(&ports)
}

// ---- fill_post_slashes_and_restores ---------------------------------------------------------------------------------

/// The bridge: `$_POST` is what `settings_fields()` posts (`option_page`, `action`, and `_wp_http_referer` only when
/// the request has a referer; never a nonce) then the values, slashed; `$_REQUEST` is `array_merge( $_GET, $_POST )`
/// as `wp_magic_quotes()` builds it (a posted key wins, in the query's position); both put back on drop.
fn case_fill_post_slashes_and_restores(php: &Php, env: &Env) -> Result<(), String> {
    reset(php)?;
    run(
        php,
        "$_GET = ['page' => 'g', 'a' => 'from-get', 7 => 'numeric']; $_POST = ['old' => '1']; $_REQUEST = ['kept' => 'r']; unset($_SERVER['HTTP_REFERER']);",
    )?;
    let before = run(php, "return serialize([$_POST, $_REQUEST]);")?;
    let ports = env.ports();
    let values = vec![
        ("blogname".to_owned(), s("O'Reilly \"Books\"")),
        ("a".to_owned(), s("from-post")),
        (
            "list".to_owned(),
            Value::Array(vec![(Key::Int(0), s("x\\y"))]),
        ),
        ("count".to_owned(), Value::Int(3)),
        // The bridge's own keys are not taken from the values.
        ("option_page".to_owned(), s("other")),
        ("action".to_owned(), s("delete")),
    ];
    {
        let _bridge = ports.helpers.fill_post(&values, "general");
        let post = run(php, "return serialize($_POST);")?;
        let want = run(
            php,
            r#"return serialize(['option_page' => 'general', 'action' => 'update', 'blogname' => "O\\'Reilly \\\"Books\\\"", 'a' => 'from-post', 'list' => ['x\\\\y'], 'count' => 3]);"#,
        )?;
        check(post == want, || format!("$_POST {post:?}\n want {want:?}"))?;
        let request = run(
            php,
            "return implode(',', array_keys($_REQUEST)) . '|' . $_REQUEST['a'];",
        )?;
        check(
            request == s("page,a,0,option_page,action,blogname,list,count|from-post"),
            || format!("$_REQUEST {request:?}"),
        )?;
    }
    let after = run(php, "return serialize([$_POST, $_REQUEST]);")?;
    check(before == after, || {
        format!("not restored\n  before {before:?}\n  after  {after:?}")
    })?;
    // With a referer, `wp_referer_field()`'s `_wp_http_referer` (the referring page's path and query) after `action`.
    run(
        php,
        "$_SERVER['HTTP_REFERER'] = 'https://admin.example/wp-admin/options-general.php?x=1#top';",
    )?;
    {
        let _bridge = ports.helpers.fill_post(&[], "general");
        let post = run(php, "return serialize($_POST);")?;
        let want = run(
            php,
            "return serialize(['option_page' => 'general', 'action' => 'update', '_wp_http_referer' => '/wp-admin/options-general.php?x=1']);",
        )?;
        check(post == want, || format!("$_POST {post:?}\n want {want:?}"))?;
    }
    run(php, "unset($_SERVER['HTTP_REFERER']);")?;
    none_failed(&ports)
}

// ---- ports_resolve_optional_areas_as_none_when_unbound --------------------------------------------------------------

/// Only what is bound is resolved: here the settings area (allowed options, errors, sections); every other area is
/// `None`, so the screens call nothing for it. Each call gets its own collector of skipped areas.
fn case_ports_resolve_optional_areas(php: &Php, env: &Env) -> Result<(), String> {
    reset(php)?;
    let ports = env.ports();
    check(
        ports.allowed.is_some() && ports.errors.is_some() && ports.sections.is_some(),
        || "the settings area is bound".into(),
    )?;
    let unbound = [
        ("rows", ports.rows.is_none()),
        ("terms", ports.terms.is_none()),
        ("pages", ports.pages.is_none()),
        ("formats", ports.formats.is_none()),
        ("site_icons", ports.site_icons.is_none()),
        ("avatars", ports.avatars.is_none()),
        ("user_writes", ports.user_writes.is_none()),
        ("locales", ports.locales.is_none()),
        ("translations", ports.translations.is_none()),
        ("post_writes", ports.post_writes.is_none()),
        ("privacy", ports.privacy.is_none()),
    ];
    check(unbound.iter().all(|(_, none)| *none), || {
        format!("{unbound:?}")
    })?;
    let other = env.ports();
    ports.skipped.borrow_mut().push("i18n");
    check(
        !Rc::ptr_eq(&ports.skipped, &other.skipped) && other.skipped.borrow().is_empty(),
        || "each call has its own skipped collector".into(),
    )?;
    // Over a container with nothing bound, the settings area is unavailable too.
    let empty = AdminArea::new(Rc::new(Container::new()), Rc::new(|_| Value::Null));
    let bare = Env {
        admin: empty,
        hooks: env.hooks.clone(),
        options: env.options.clone(),
    }
    .ports();
    check(
        bare.allowed.is_none() && bare.errors.is_none() && bare.sections.is_none(),
        || "nothing bound".into(),
    )
}

/// With the settings area unbound, a save answers 501 `ss_admin_unavailable` for `settings` before anything runs.
fn case_settings_unbound_post_501(php: &Php, env: &Env) -> Result<(), String> {
    reset(php)?;
    run(
        php,
        "add_action('admin_init', function () { $GLOBALS['log'][] = 'admin_init'; });",
    )?;
    let empty = AdminArea::new(Rc::new(Container::new()), Rc::new(|_| Value::Null));
    let bare = Env {
        admin: empty,
        hooks: env.hooks.clone(),
        options: env.options.clone(),
    };
    let got = route(
        bare.factory(),
        UPDATE,
        RestMethod::Post,
        r#"{"blogname":"New"}"#,
    )?;
    check(
        got["status"] == 501
            && got["body"]["code"] == "ss_admin_unavailable"
            && got["body"]["data"]["area"] == "settings",
        || got.to_string(),
    )?;
    let state = run(
        php,
        "return implode(',', $GLOBALS['log']) . '|' . get_option('blogname');",
    )?;
    check(state == s("|Old"), || {
        format!("nothing ran or saved: {state:?}")
    })
}

// ---- the save, observed in PHP --------------------------------------------------------------------------------------

/// An `admin_init` callback reads the posted value: the bridge fills `$_POST` before the menu fires `admin_init`, and
/// `$_REQUEST` holds the posted value over the query's (`array_merge( $_GET, $_POST )`).
fn case_admin_init_sees_post(php: &Php, env: &Env) -> Result<(), String> {
    reset(php)?;
    run(
        php,
        "$_GET['blogname'] = 'from-get'; add_action('admin_init', function () { $GLOBALS['seen'][] = 'admin_init ' . ($_POST['blogname'] ?? '#unset') . ' ' . ($_POST['option_page'] ?? '#unset') . ' ' . ($_POST['action'] ?? '#unset') . ' ' . ($_REQUEST['blogname'] ?? '#unset'); });",
    )?;
    let got = route(
        env.factory(),
        UPDATE,
        RestMethod::Post,
        r#"{"blogname":"New \"one\""}"#,
    )?;
    check(got["status"] == 200, || got.to_string())?;
    let log = run(
        php,
        "return implode(',', $GLOBALS['seen'] ?? []) . '|' . get_option('blogname');",
    )?;
    check(
        log == s("admin_init New \\\"one\\\" general update New \\\"one\\\"|New \"one\""),
        || format!("{log:?}"),
    )?;
    let post = run(php, "return serialize($_POST);")?;
    check(
        post == run(php, "return serialize(['posted' => 'before']);")?,
        || format!("{post:?}"),
    )
}

/// `$_POST` and `$_REQUEST` come back after a save that ends in a settings error and after one a plugin's
/// `allowed_options` filter dies in.
fn case_post_restored_after_save_error_and_die(php: &Php, env: &Env) -> Result<(), String> {
    reset(php)?;
    let before = run(php, "return serialize([$_POST, $_REQUEST]);")?;
    run(
        php,
        "add_filter('sanitize_option_blogname', function ($value) { add_settings_error('blogname', 'bad', 'Bad title.'); return get_option('blogname'); });",
    )?;
    let got = route(
        env.factory(),
        UPDATE,
        RestMethod::Post,
        r#"{"blogname":"Bad"}"#,
    )?;
    check(got.to_string().contains("Bad title."), || {
        format!("the settings error is answered: {got}")
    })?;
    let after = run(php, "return serialize([$_POST, $_REQUEST]);")?;
    check(before == after, || {
        format!("after the error\n  before {before:?}\n  after  {after:?}")
    })?;
    reset(php)?;
    let before = run(php, "return serialize([$_POST, $_REQUEST]);")?;
    // A plugin's `allowed_options` filter dies while the save reads the screen's group: the guarded port keeps the die,
    // the request goes on, and the route answers it.
    run(
        php,
        "add_filter('allowed_options', function () { wp_die('Not today.', '', ['response' => 403]); });",
    )?;
    let got = route(
        env.factory(),
        UPDATE,
        RestMethod::Post,
        r#"{"blogname":"New"}"#,
    )?;
    check(
        got["status"] == 403 && got.to_string().contains("Not today."),
        || format!("the die answered: {got}"),
    )?;
    let after = run(
        php,
        "return serialize([$_POST, $_REQUEST]) . '|' . get_option('blogname');",
    )?;
    let want = Value::Str(format!(
        "{}|Old",
        match &before {
            Value::Str(s) => s.clone(),
            _ => String::new(),
        }
    ));
    check(after == want, || {
        format!("after the die\n  before {want:?}\n  after  {after:?}")
    })
}

/// A plugin's `sanitize_option_{option}` filter dies while the save writes the options: the route answers the die as
/// the shell answers it (its status and message), the options written before it stay written, and none after it is
/// written. Through WordPress's own `update_option()` (`PhpOptions`) and through the native options API.
fn case_sanitize_option_die_answered(php: &Php, env: &Env) -> Result<(), String> {
    const BODY: &str = r#"{"blogname":"New","blogdescription":"Tag","date_format":"d/m/Y"}"#;
    const DIES: &str = "add_filter('sanitize_option_blogdescription', function () { wp_die('No tagline.', '', ['response' => 403]); });";
    // WordPress's own option functions.
    reset(php)?;
    run(php, DIES)?;
    let got = route(env.factory(), UPDATE, RestMethod::Post, BODY)?;
    check(
        got["status"] == 403 && got.to_string().contains("No tagline."),
        || format!("the die answered: {got}"),
    )?;
    let state = run(
        php,
        "return get_option('blogname') . '|' . get_option('blogdescription') . '|' . get_option('date_format');",
    )?;
    check(state == s("New||Y-m-d"), || format!("written {state:?}"))?;
    // The native options API.
    reset(php)?;
    let native = NATIVE
        .with(|n| n.borrow().clone())
        .ok_or_else(|| "no native options API".to_owned())?;
    for (name, value) in [
        ("blogname", "Old"),
        ("blogdescription", ""),
        ("date_format", "Y-m-d"),
    ] {
        native
            .update_option(name, s(value), Value::Null)
            .map_err(|e| format!("seeding {name}: {e}"))?;
    }
    run(php, DIES)?;
    let over_native = Env {
        options: native.clone(),
        ..env.clone()
    };
    let got = route(over_native.factory(), UPDATE, RestMethod::Post, BODY)?;
    check(
        got["status"] == 403 && got.to_string().contains("No tagline."),
        || format!("the die answered over the native options API: {got}"),
    )?;
    let read = |name: &str| {
        native
            .get_option(name, None)
            .map_err(|e| format!("reading {name}: {e}"))
    };
    let state = (
        read("blogname")?,
        read("blogdescription")?,
        read("date_format")?,
    );
    check(state == (s("New"), s(""), s("Y-m-d")), || {
        format!("written over the native options API {state:?}")
    })
}

/// A save reads the allowed options once, where the reference does (after `admin_init`): its `allowed_options` filter
/// runs once on the fast path (nothing hooked, nothing between the read and the save) and once on the classic path
/// (after the `admin_init` callback).
fn case_allowed_options_read_once(php: &Php, env: &Env) -> Result<(), String> {
    const COUNT: &str = "add_filter('allowed_options', function ($groups) { $GLOBALS['seen'][] = 'allowed_options'; return $groups; });";
    for classic in [false, true] {
        reset(php)?;
        run(php, COUNT)?;
        if classic {
            run(
                php,
                "add_action('admin_init', function () { $GLOBALS['seen'][] = 'admin_init'; });",
            )?;
        }
        let got = route(
            env.factory(),
            UPDATE,
            RestMethod::Post,
            r#"{"blogname":"New"}"#,
        )?;
        check(got["status"] == 200, || got.to_string())?;
        let seen = run(
            php,
            "return implode(',', $GLOBALS['seen'] ?? []) . '|' . get_option('blogname');",
        )?;
        let want = if classic {
            "admin_init,allowed_options|New"
        } else {
            "allowed_options|New"
        };
        check(seen == s(want), || format!("classic {classic}: {seen:?}"))?;
    }
    Ok(())
}

/// A plugin that redirects and exits on `admin_init` during a save: the request ends with the guard's 409
/// `admin_init_redirect`, not the plugin's redirect.
fn case_admin_init_redirect_409(php: &Php, _env: &Env) -> Result<(), String> {
    let (status, body) = serve(
        php,
        "add_action('admin_init', function () { if (wp_redirect('http://x.test/wp-admin/welcome.php')) { exit; } });
         test_save('{\"blogname\":\"New\"}');
         echo 'unreached';",
    )?;
    let got: serde_json::Value =
        serde_json::from_str(&body).map_err(|e| format!("{e}: {status} {body}"))?;
    check(
        status == 409
            && got["code"] == "admin_init_redirect"
            && got["data"]["status"] == 409
            && got["data"]["location"] == "http://x.test/wp-admin/welcome.php",
        || format!("{status} {body}"),
    )
}

/// A Settings API field whose callback exits on a classic screen: the exit is noted (nothing more is read), and the
/// shutdown function answers with the screen's exit answer.
fn case_field_exit_noted(php: &Php, _env: &Env) -> Result<(), String> {
    FIELDS_AFTER_EXIT.with(|f| *f.borrow_mut() = None);
    let (status, body) = serve(
        php,
        "add_settings_field('acme_exit', 'Exit', function () { echo 'half'; exit; }, 'general', 'default');
         test_field_exits();
         echo 'unreached';",
    )?;
    let after = FIELDS_AFTER_EXIT.with(|f| *f.borrow());
    check(after == Some(0), || {
        format!("fields read after the exit: {after:?}")
    })?;
    check(
        status == 200 && body == r#"{"exited":true,"parts":[]}"#,
        || format!("{status} {body}"),
    )
}

type Case = fn(&Php, &Env) -> Result<(), String>;

const CASES: &[(&str, Case)] = &[
    ("helpers_call_php", case_helpers_call_php),
    ("helper_failures_kept", case_helper_failures_kept),
    ("preview_timezone_removed", case_preview_timezone_removed),
    ("force_show_avatars", case_force_show_avatars),
    ("print_on_action", case_print_on_action),
    (
        "fill_post_slashes_and_restores",
        case_fill_post_slashes_and_restores,
    ),
    (
        "ports_resolve_optional_areas_as_none_when_unbound",
        case_ports_resolve_optional_areas,
    ),
    ("settings_unbound_post_501", case_settings_unbound_post_501),
    ("admin_init_sees_post", case_admin_init_sees_post),
    (
        "post_restored_after_save_error_and_die",
        case_post_restored_after_save_error_and_die,
    ),
    (
        "sanitize_option_die_answered",
        case_sanitize_option_die_answered,
    ),
    ("allowed_options_read_once", case_allowed_options_read_once),
    ("admin_init_redirect_409", case_admin_init_redirect_409),
    ("field_exit_noted", case_field_exit_noted),
];

fn main() -> ExitCode {
    if let Err(err) = release_files() {
        println!("FAILED: the stand-in release: {err}");
        return ExitCode::FAILURE;
    }
    let container = Rc::new(Container::new());
    let hooks = WpHooksArea::new(container.clone(), Rc::new(MemoryHookStore::new()));
    let hook_api = hooks.api();
    // The settings area as the worker binds it.
    let settings = SettingsArea::new(hook_api.clone(), container.clone());
    settings.bind_defaults();
    let admin = AdminArea::new(container.clone(), Rc::new(|_| Value::Null));
    // The native options API as a worker with a database binds it (its PHP sanitizing), over a memory table.
    let native = Rc::new(OptionsApi::new(OptionsDeps {
        sanitizing: Rc::new(PhpSanitizing::new(hook_api.clone())),
        ..OptionsDeps::rust(
            hook_api.clone(),
            Rc::new(CurrentObjectCache::new(ObjectCachePorts::rust(), None)),
            Rc::new(MemoryOptionRepository::new()),
        )
    }));
    NATIVE.with(|n| *n.borrow_mut() = Some(native));
    let env = Env {
        admin: admin.clone(),
        hooks: hook_api as Rc<dyn HookApi>,
        options: Rc::new(speedyspec_admin_php::PhpOptions),
    };
    let areas: Vec<Rc<dyn NativeArea>> = vec![
        Rc::new(hooks),
        Rc::new(admin),
        Rc::new(settings),
        Rc::new(Harness(env.clone())),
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
    let _ = std::fs::remove_dir_all(release_root());
    if failed == 0 {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}

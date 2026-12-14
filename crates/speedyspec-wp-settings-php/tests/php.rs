//! The settings API's PHP functions, native over the Rust settings API, against WordPress's own: each parity case runs
//! the same PHP twice, once with the native functions and once with the release's functions renamed `ref_*` (taken
//! from the pinned release's `wp-admin/includes/template.php` and `plugin.php`), over the same stand-in helpers, and
//! compares what was printed, returned, logged and left in the globals.
//!
//! PHP boots once per process, so this file has its own `main()` (`harness = false`).

use std::process::ExitCode;
use std::rc::Rc;

use speedyspec_container::Container;
use speedyspec_hooks::{Key, Value};
use speedyspec_hooks_memory::MemoryHooks;
use speedyspec_php::{BootOptions, NativeArea, Php};
use speedyspec_wp_hooks_memory::MemoryHookStore;
use speedyspec_wp_hooks_php::WpHooksArea;
use speedyspec_wp_settings::groups_of;
use speedyspec_wp_settings_contracts::keys::{ALLOWED_OPTIONS, SETTINGS_ERRORS, SETTINGS_SECTIONS};
use speedyspec_wp_settings_contracts::{
    AllowedOptions, RenderedPart, SettingsError, SettingsErrors, SettingsSections,
};
use speedyspec_wp_settings_php::SettingsArea;

/// The WordPress helpers the settings functions call, as stand-ins both the native and the reference functions use.
const HELPERS: &str = r#"
$GLOBALS['log'] = [];
function settings_log($entry) { $GLOBALS['log'][] = $entry; }
function __($text, $domain = 'default') { settings_log("__:$text"); return $text; }
function esc_attr($text) { return htmlspecialchars((string) $text, ENT_QUOTES); }
function wp_kses_post($text) { return str_replace('<script>', '', (string) $text); }
function wp_unique_id($prefix = '') { return $prefix . (string) ++$GLOBALS['unique']; }
function _deprecated_argument($function_name, $version, $message) { settings_log("deprecated_argument:$function_name|$version|$message"); }
function _deprecated_hook($hook, $version, $replacement, $message) { settings_log("deprecated_hook:$hook|$version|$replacement|$message"); }
function wp_parse_str($input, &$result) { parse_str((string) $input, $result); }
function get_option($name, $default = false) { settings_log("get_option:$name"); return $GLOBALS['options'][$name] ?? $default; }
function get_site_option($name, $default = false) { settings_log("get_site_option:$name"); return $GLOBALS['site_options'][$name] ?? $default; }
function sanitize_option($name, $value) { settings_log("sanitize_option:$name"); if ('acme_checked' === $name) { add_settings_error($name, 'checked', 'Checked.'); } return $value; }
function get_transient($name) { settings_log("get_transient:$name"); return $GLOBALS['transients'][$name] ?? false; }
function delete_transient($name) { settings_log("delete_transient:$name"); unset($GLOBALS['transients'][$name]); return true; }
function wp_admin_notice($message, $args = array()) { echo '[notice ' . $message . ' ' . json_encode($args) . ']'; }
function wp_nonce_field($action) { echo '<input type="hidden" name="_wpnonce" value="' . md5($action) . '" />'; }
function is_utf8_charset() { return empty($GLOBALS['not_utf8']); }
function is_multisite() { return !empty($GLOBALS['multisite']); }
function settings_section_cb($section) { echo '<p>section ' . $section['id'] . '</p>'; }
function settings_field_cb($args) { echo '<input name="' . ($args['label_for'] ?? 'x') . '">'; }
function settings_throwing_cb($args) { echo 'half'; ob_start(); echo 'nested'; throw new RuntimeException('field broke'); }
"#;

/// The release's functions the native area replaces, renamed `ref_*`.
const REFERENCE: &[(&str, &[&str])] = &[
    (
        "wp-admin/includes/template.php",
        &[
            "add_settings_section",
            "add_settings_field",
            "do_settings_sections",
            "do_settings_fields",
            "add_settings_error",
            "get_settings_errors",
            "settings_errors",
        ],
    ),
    (
        "wp-admin/includes/plugin.php",
        &[
            "option_update_filter",
            "add_allowed_options",
            "settings_fields",
        ],
    ),
    ("wp-includes/functions.php", &["wp_parse_args"]),
];

/// The names renamed in the reference copies (`wp_parse_args` stays: the native functions call it too).
const RENAMED: &[&str] = &[
    "add_settings_section",
    "add_settings_field",
    "do_settings_sections",
    "do_settings_fields",
    "add_settings_error",
    "get_settings_errors",
    "settings_errors",
    "option_update_filter",
    "add_allowed_options",
    "settings_fields",
];

fn is_ident(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_'
}

/// `name(` renamed to `ref_name(` wherever it is a whole word.
fn rename(text: &str) -> String {
    let mut out = text.to_owned();
    for name in RENAMED {
        let needle = format!("{name}(");
        let mut result = String::new();
        let mut rest = out.as_str();
        while let Some(at) = rest.find(&needle) {
            let before = &rest[..at];
            let whole = before.as_bytes().last().is_none_or(|b| !is_ident(*b));
            result.push_str(before);
            if whole {
                result.push_str("ref_");
            }
            result.push_str(&needle);
            rest = &rest[at + needle.len()..];
        }
        result.push_str(rest);
        out = result;
    }
    out
}

/// The function `name` as the release declares it: `function name(` through the next `}` alone on a line.
fn extract(source: &str, name: &str) -> Result<String, String> {
    let lines: Vec<&str> = source.split_inclusive('\n').collect();
    let start = lines
        .iter()
        .position(|l| l.starts_with(&format!("function {name}(")))
        .ok_or_else(|| format!("the release has no {name}()"))?;
    let end = (start..lines.len())
        .find(|&i| lines[i].trim_end() == "}")
        .ok_or_else(|| format!("{name}() has no end"))?;
    Ok(lines[start..=end].concat())
}

fn reference_code() -> Result<String, String> {
    let release = speedyspec_compat::wordpress_release(&speedyspec_compat::pinned_wordpress())?;
    let mut code = String::new();
    for (file, names) in REFERENCE {
        let source = std::fs::read_to_string(release.join(file)).map_err(|e| e.to_string())?;
        for name in *names {
            let function = extract(&source, name)?;
            code.push_str(&if *name == "wp_parse_args" {
                function
            } else {
                rename(&function)
            });
            code.push('\n');
        }
    }
    Ok(code)
}

struct Harness {
    php: Php,
    container: Rc<Container>,
    reference: String,
}

impl Harness {
    fn run(&self, code: &str) -> Result<Value, String> {
        self.php.eval("case", code).map_err(|e| e.to_string())
    }

    /// A fresh request with the helpers and the reference functions declared.
    fn reset(&self) -> Result<(), String> {
        self.php.restart_request().map_err(|e| e.to_string())?;
        self.run(HELPERS)?;
        self.run(&self.reference)?;
        self.run("$GLOBALS['unique'] = 0;")?;
        Ok(())
    }

    /// Runs `code` with `{p}` the native functions' prefix (none) and then the reference's (`ref_`), each in a fresh
    /// request after `setup`, and compares what each printed, returned and logged, and the settings globals after.
    fn parity(&self, setup: &str, code: &str) -> Result<String, String> {
        let capture = |prefix: &str| -> Result<Value, String> {
            self.reset()?;
            self.run(setup)?;
            let body = code.replace("{p}", prefix);
            self.run(&format!(
                "ob_start(); $level = ob_get_level(); \
                 try {{ $returned = (function () {{ {body} }})(); }} catch (Throwable $e) {{ $returned = get_class($e) . ': ' . $e->getMessage(); }} \
                 while (ob_get_level() > $level) {{ ob_end_flush(); }} $printed = ob_get_clean(); \
                 return print_r([ \
                   'printed' => $printed, 'returned' => $returned, 'log' => $GLOBALS['log'], \
                   'sections' => $GLOBALS['wp_settings_sections'] ?? 'unset', \
                   'fields' => $GLOBALS['wp_settings_fields'] ?? 'unset', \
                   'errors' => $GLOBALS['wp_settings_errors'] ?? 'unset', \
                   'allowed' => $GLOBALS['allowed_options'] ?? 'unset', \
                   'transients' => $GLOBALS['transients'] ?? 'unset', \
                 ], true);"
            ))
        };
        let native = capture("")?;
        // `__FUNCTION__` in the renamed copies names `ref_*`.
        let reference = match capture("ref_")? {
            Value::Str(printed) => {
                Value::Str(printed.replace("deprecated_argument:ref_", "deprecated_argument:"))
            }
            other => other,
        };
        if native != reference {
            return Err(format!(
                "native and WordPress differ for\n{code}\n--- native\n{}\n--- WordPress\n{}",
                text(&native),
                text(&reference)
            ));
        }
        Ok(text(&native))
    }
}

fn text(v: &Value) -> String {
    match v {
        Value::Str(s) => s.clone(),
        other => format!("{other:?}"),
    }
}

fn check(ok: bool, why: impl FnOnce() -> String) -> Result<(), String> {
    if ok { Ok(()) } else { Err(why()) }
}

fn contains(haystack: &str, needle: &str) -> Result<(), String> {
    check(haystack.contains(needle), || {
        format!("{needle:?} not in\n{haystack}")
    })
}

fn list(items: Vec<Value>) -> Value {
    Value::Array(
        items
            .into_iter()
            .enumerate()
            .map(|(i, v)| (Key::Int(i as i64), v))
            .collect(),
    )
}

type Case = fn(&Harness) -> Result<(), String>;

const CASES: &[(&str, Case)] = &[
    ("functions_declared", case_functions_declared),
    ("too_few_arguments", case_too_few_arguments),
    ("ports_bound", case_ports_bound),
    (
        "add_and_get_settings_errors",
        case_add_and_get_settings_errors,
    ),
    (
        "get_settings_errors_reads_transient_after_update",
        case_transient_after_update,
    ),
    (
        "settings_errors_prints_like_wordpress",
        case_settings_errors_prints,
    ),
    (
        "add_settings_section_and_field_fill_globals",
        case_section_and_field_globals,
    ),
    ("section_args_defaults", case_section_args_defaults),
    (
        "do_settings_sections_output_matches",
        case_do_settings_sections,
    ),
    ("settings_fields_output_matches", case_settings_fields),
    ("render_field_throwable_is_error", case_render_throwable),
    (
        "plugin_editing_globals_directly_is_seen",
        case_plugin_edits_globals,
    ),
    (
        "add_allowed_options_and_option_update_filter_match",
        case_add_allowed_options,
    ),
    (
        "option_update_filter_runs_at_priority_10",
        case_option_update_filter_priority,
    ),
    (
        "removing_option_update_filter_drops_registered_groups",
        case_remove_option_update_filter,
    ),
    (
        "rest_api_init_recorders_bracket_registrations",
        case_rest_recorders,
    ),
    (
        "whitelist_options_deprecated_notice",
        case_whitelist_deprecated,
    ),
    (
        "wp_get_allowed_options_reads_the_site",
        case_allowed_reads_site,
    ),
];

fn case_functions_declared(h: &Harness) -> Result<(), String> {
    h.reset()?;
    for name in SettingsArea::FUNCTION_NAMES {
        let internal = h.run(&format!(
            "return function_exists('{name}') && (new ReflectionFunction('{name}'))->isInternal();"
        ))?;
        check(internal == Value::Bool(true), || {
            format!("{name} is not declared natively")
        })?;
    }
    let names: Vec<String> = SettingsArea::stubs().into_iter().map(|s| s.name).collect();
    check(names.len() == SettingsArea::FUNCTION_NAMES.len(), || {
        format!("{names:?}")
    })
}

fn case_too_few_arguments(h: &Harness) -> Result<(), String> {
    h.reset()?;
    let thrown = h.run(
        "try { add_settings_section('only'); return 'no'; } catch (ArgumentCountError $e) { return $e->getMessage(); }",
    )?;
    check(
        thrown
            == Value::Str(
                "Too few arguments to function add_settings_section(), 1 passed and at least 4 expected".into(),
            ),
        || format!("{thrown:?}"),
    )?;
    let thrown = h.run(
        "try { option_update_filter(); return 'no'; } catch (ArgumentCountError $e) { return $e->getMessage(); }",
    )?;
    check(
        thrown
            == Value::Str(
                "Too few arguments to function option_update_filter(), 0 passed and exactly 1 expected".into(),
            ),
        || format!("{thrown:?}"),
    )
}

fn case_ports_bound(h: &Harness) -> Result<(), String> {
    h.reset()?;
    h.container
        .make_port::<dyn AllowedOptions>(ALLOWED_OPTIONS)
        .map_err(|e| e.to_string())?;
    let errors = h
        .container
        .make_port::<dyn SettingsErrors>(SETTINGS_ERRORS)
        .map_err(|e| e.to_string())?;
    errors.add(SettingsError {
        setting: "general".into(),
        code: "rust".into(),
        message: "From Rust.".into(),
        kind: "warning".into(),
    });
    let php = h.run("return get_settings_errors('general');")?;
    contains(&format!("{php:?}"), "From Rust.")?;
    h.run("add_settings_error('general', 'php', 'From PHP.', 'info');")?;
    let all = errors.all();
    check(
        all.len() == 2 && all[1].code == "php" && all[1].kind == "info",
        || format!("{all:?}"),
    )?;
    h.container
        .make_port::<dyn SettingsSections>(SETTINGS_SECTIONS)
        .map_err(|e| e.to_string())?;
    Ok(())
}

fn case_add_and_get_settings_errors(h: &Harness) -> Result<(), String> {
    let out = h.parity(
        "",
        "{p}add_settings_error('general', 'one', 'First.'); \
         {p}add_settings_error('acme', 'two', 'Second.', 'updated'); \
         {p}add_settings_error('general', 3, 'Third.', 'warning'); \
         return [{p}get_settings_errors(), {p}get_settings_errors('general'), {p}get_settings_errors('none'), \
                 {p}get_settings_errors('acme_checked', true)];",
    )?;
    contains(&out, "[message] => Third.")?;
    contains(&out, "sanitize_option:acme_checked")?;
    // Nothing added: an empty array.
    h.parity("", "return {p}get_settings_errors();")?;
    h.parity(
        "$GLOBALS['wp_settings_errors'] = 'not a list';",
        "return {p}get_settings_errors();",
    )?;
    Ok(())
}

fn case_transient_after_update(h: &Harness) -> Result<(), String> {
    let setup = "$_GET['settings-updated'] = 'true'; \
                 $GLOBALS['transients']['settings_errors'] = [['setting' => 'general', 'code' => 'settings_updated', 'message' => 'Settings saved.', 'type' => 'success']];";
    let out = h.parity(
        setup,
        "{p}add_settings_error('acme', 'local', 'Local.'); return {p}get_settings_errors();",
    )?;
    contains(&out, "get_transient:settings_errors")?;
    contains(&out, "delete_transient:settings_errors")?;
    contains(&out, "Settings saved.")?;
    // Without settings-updated, or with a falsy one, the transient is not read.
    let out = h.parity(
        "$GLOBALS['transients']['settings_errors'] = [['setting' => 'a', 'code' => 'b', 'message' => 'c', 'type' => 'error']];",
        "return {p}get_settings_errors();",
    )?;
    check(!out.contains("get_transient"), || out.clone())?;
    h.parity(
        "$_GET['settings-updated'] = '0';",
        "return {p}get_settings_errors();",
    )?;
    // An empty transient is read once and left.
    h.parity(
        "$_GET['settings-updated'] = '1';",
        "return {p}get_settings_errors();",
    )?;
    Ok(())
}

fn case_settings_errors_prints(h: &Harness) -> Result<(), String> {
    let errors = "{p}add_settings_error('general', 'settings_updated', 'Saved.', 'updated'); \
                  {p}add_settings_error('general', 'bad_one', 'Bad.'); \
                  {p}add_settings_error('acme', 'custom', 'Custom.', ' notice-alt extra '); \
                  {p}add_settings_error('acme', 'warn', 'Careful.', 'warning'); \
                  {p}add_settings_error('acme', 'blank', 'Blank.', '');";
    let out = h.parity("", &format!("{errors} {{p}}settings_errors();"))?;
    contains(&out, "setting-error-settings_updated")?;
    h.parity("", &format!("{errors} {{p}}settings_errors('acme');"))?;
    h.parity(
        "$_GET['settings-updated'] = 'true';",
        &format!("{errors} {{p}}settings_errors('', false, true);"),
    )?;
    h.parity(
        "$_GET['settings-updated'] = '';",
        &format!("{errors} {{p}}settings_errors('', false, true);"),
    )?;
    h.parity("", "{p}settings_errors(); return 'nothing';")?;
    Ok(())
}

fn case_section_and_field_globals(h: &Harness) -> Result<(), String> {
    let out = h.parity(
        "",
        "{p}add_settings_section('main', 'Main', 'settings_section_cb', 'acme'); \
         {p}add_settings_section('old', 'Old', '', 'misc'); \
         {p}add_settings_section('priv', 'Private', '', 'privacy', ['section_class' => 'p']); \
         {p}add_settings_field('one', 'One', 'settings_field_cb', 'acme', 'main', ['label_for' => 'one']); \
         {p}add_settings_field('two', 'Two', 'settings_field_cb', 'acme'); \
         {p}add_settings_field('three', 'Three', 'settings_field_cb', 'misc', 'old'); \
         {p}add_settings_field('four', 'Four', 'settings_field_cb', 'privacy', 'priv', 'not an array'); \
         {p}add_settings_section(7, 'Numbered', null, '12'); \
         return null;",
    )?;
    contains(&out, "deprecated_argument:")?;
    contains(&out, "options group has been removed")?;
    Ok(())
}

fn case_section_args_defaults(h: &Harness) -> Result<(), String> {
    h.parity(
        "",
        "{p}add_settings_section('a', 'A', 'cb', 'p'); \
         {p}add_settings_section('b', 'B', 'cb', 'p', ['before_section' => '<div class=\"%s\">', 'extra' => 1, 'id' => 'over', 0 => 'zero']); \
         {p}add_settings_section('c', 'C', 'cb', 'p', 'section_class=q&after_section=end'); \
         {p}add_settings_section('d', 'D', 'cb', 'p', null);",
    )?;
    h.reset()?;
    h.run("add_settings_section('a', 'A', 'cb', 'p');")?;
    let section = h.run("return $GLOBALS['wp_settings_sections']['p']['a'];")?;
    let want = Value::Array(
        [
            ("id", "a"),
            ("title", "A"),
            ("callback", "cb"),
            ("before_section", ""),
            ("after_section", ""),
            ("section_class", ""),
        ]
        .into_iter()
        .map(|(k, v)| (Key::Str(k.into()), Value::Str(v.into())))
        .collect(),
    );
    check(section == want, || format!("{section:?}"))
}

fn case_do_settings_sections(h: &Harness) -> Result<(), String> {
    let setup = "add_settings_section('main', 'Main <em>title</em>', 'settings_section_cb', 'acme', ['before_section' => '<div class=\"%s\"><script>', 'after_section' => '</div>', 'section_class' => 'acme \"cls\"']); \
                 add_settings_section('plain', '', '', 'acme', ['before_section' => '<section>']); \
                 add_settings_section('empty', 'Empty', 'settings_section_cb', 'acme'); \
                 add_settings_field('one', 'One', 'settings_field_cb', 'acme', 'main', ['label_for' => 'one', 'class' => 'row \"x\"']); \
                 add_settings_field('two', 'Two', 'settings_field_cb', 'acme', 'main'); \
                 add_settings_field('three', 'Three', 'settings_field_cb', 'acme', 'plain', ['label_for' => '0']); \
                 add_settings_field('loose', 'Loose', 'settings_field_cb', 'acme', 'nowhere');";
    let out = h.parity(setup, "{p}do_settings_sections('acme');")?;
    contains(&out, "<table class=\"form-table\" role=\"presentation\">")?;
    contains(&out, "<h2 id=\"wp-settings-section-main-1\">")?;
    h.parity(setup, "{p}do_settings_fields('acme', 'main');")?;
    h.parity(setup, "{p}do_settings_fields('acme', 'nowhere');")?;
    h.parity(setup, "{p}do_settings_sections('none'); return 'nothing';")?;
    // A failing callback's exception reaches the caller, with what was printed before it.
    h.parity(
        "add_settings_section('s', 'S', '', 'bad'); add_settings_field('f', 'F', 'settings_throwing_cb', 'bad', 's');",
        "{p}do_settings_sections('bad');",
    )?;
    Ok(())
}

fn case_settings_fields(h: &Harness) -> Result<(), String> {
    let out = h.parity("", "{p}settings_fields('acme\\'s group');")?;
    contains(&out, "name='option_page' value='acme&#039;s group'")?;
    Ok(())
}

fn sections_port(h: &Harness) -> Result<Rc<dyn SettingsSections>, String> {
    h.container
        .make_port::<dyn SettingsSections>(SETTINGS_SECTIONS)
        .map_err(|e| e.to_string())
}

fn case_render_throwable(h: &Harness) -> Result<(), String> {
    h.reset()?;
    h.run(
        "add_settings_section('s', 'S', 'settings_section_cb', 'acme'); \
         add_settings_field('ok', 'OK', 'settings_field_cb', 'acme', 's', ['label_for' => 'ok']); \
         add_settings_field('bad', 'Bad', 'settings_throwing_cb', 'acme', 's'); \
         define('WP_DEBUG', true); ini_set('error_log', sys_get_temp_dir() . '/speedyspec-settings-' . getmypid() . '.log');",
    )?;
    let port = sections_port(h)?;
    let level = h.run("return ob_get_level();")?;
    let bad = port.render_field("acme", "s", "bad");
    check(
        bad == RenderedPart {
            html: String::new(),
            error: true,
        },
        || format!("{bad:?}"),
    )?;
    check(h.run("return ob_get_level();")? == level, || {
        "output buffers left open".into()
    })?;
    let logged = h.run(
        "$f = ini_get('error_log'); $t = (string) @file_get_contents($f); @unlink($f); return $t;",
    )?;
    contains(
        &text(&logged),
        "Settings API callback for field bad failed: field broke",
    )?;
    let ok = port.render_field("acme", "s", "ok");
    check(ok.html == "<input name=\"ok\">" && !ok.error, || {
        format!("{ok:?}")
    })?;
    let section = port.render_section("acme", "s");
    check(section.html == "<p>section s</p>" && !section.error, || {
        format!("{section:?}")
    })?;
    let missing = port.render_field("acme", "s", "none");
    check(missing.html.is_empty() && !missing.error, || {
        format!("{missing:?}")
    })
}

fn case_plugin_edits_globals(h: &Harness) -> Result<(), String> {
    h.reset()?;
    h.run(
        "global $wp_settings_sections, $wp_settings_fields, $wp_settings_errors; \
         $wp_settings_sections['acme']['direct'] = ['id' => 'direct', 'title' => 'Direct', 'callback' => '', 'before_section' => '<b class=\"%s\">', 'after_section' => '', 'section_class' => 'c']; \
         $wp_settings_fields['acme']['direct']['f'] = ['id' => 'f', 'title' => 'F', 'callback' => 'settings_field_cb', 'args' => ['label_for' => 'lf', 'class' => 'k']]; \
         $wp_settings_errors[] = ['setting' => 'acme', 'code' => 'direct', 'message' => 'Direct.', 'type' => 'info'];",
    )?;
    let port = sections_port(h)?;
    let sections = port.sections("acme");
    check(
        sections.len() == 1
            && sections[0].id == "direct"
            && sections[0].before_section == "<b class=\"%s\">"
            && sections[0].section_class == "c"
            && !sections[0].has_callback,
        || format!("{sections:?}"),
    )?;
    let fields = port.fields("acme", "direct");
    check(
        fields.len() == 1 && fields[0].label_for == "lf" && fields[0].class == "k",
        || format!("{fields:?}"),
    )?;
    let errors = h
        .container
        .make_port::<dyn SettingsErrors>(SETTINGS_ERRORS)
        .map_err(|e| e.to_string())?
        .all();
    check(errors.len() == 1 && errors[0].kind == "info", || {
        format!("{errors:?}")
    })?;
    let printed = h.run("ob_start(); do_settings_sections('acme'); return ob_get_clean();")?;
    contains(&text(&printed), "<label for=\"lf\">F</label>")
}

fn case_add_allowed_options(h: &Harness) -> Result<(), String> {
    h.parity(
        "$GLOBALS['new_allowed_options'] = ['general' => ['acme', 'blogname'], 'acme' => ['a', 'b'], 'odd' => 'scalar'];",
        "return [{p}option_update_filter(['general' => ['blogname'], 'acme' => 'x']), {p}option_update_filter([])];",
    )?;
    h.parity(
        "$GLOBALS['new_allowed_options'] = null;",
        "return {p}option_update_filter(['general' => ['blogname']]);",
    )?;
    // Without options, the global $allowed_options is changed.
    h.parity(
        "$GLOBALS['allowed_options'] = ['general' => ['blogname']];",
        "return [{p}add_allowed_options(['general' => ['x', 'blogname'], 'new' => ['y']]), {p}add_allowed_options(['more' => [1, '1']], '')];",
    )?;
    h.parity(
        "",
        "return {p}add_allowed_options(['g' => ['a']], ['g' => ['b'], 'h' => ['c']]);",
    )?;
    Ok(())
}

fn case_option_update_filter_priority(h: &Harness) -> Result<(), String> {
    h.reset()?;
    let priority = h.run("return has_filter('allowed_options', 'option_update_filter');")?;
    check(priority == Value::Int(10), || format!("{priority:?}"))?;
    h.run("$GLOBALS['new_allowed_options'] = ['acme' => ['acme_one']];")?;
    // A callback after it at 11 sees the registered group; one before it at 9 does not.
    h.run(
        "add_filter('allowed_options', function ($o) { $GLOBALS['seen9'] = isset($o['acme']); return $o; }, 9); \
         add_filter('allowed_options', function ($o) { $GLOBALS['seen11'] = isset($o['acme']); return $o; }, 11);",
    )?;
    let allowed = h.run("return wp_get_allowed_options();")?;
    check(
        groups_of(&allowed)
            .iter()
            .any(|(g, n)| g == "acme" && n == &["acme_one"]),
        || format!("{allowed:?}"),
    )?;
    let seen = h.run("return [$GLOBALS['seen9'], $GLOBALS['seen11']];")?;
    check(
        seen == list(vec![Value::Bool(false), Value::Bool(true)]),
        || format!("{seen:?}"),
    )?;
    // WordPress's own admin-filters.php line adds the same callback again: still one, at 10.
    h.run("add_filter('allowed_options', 'option_update_filter');")?;
    let allowed = h.run("return wp_get_allowed_options()['acme'];")?;
    check(allowed == list(vec![Value::Str("acme_one".into())]), || {
        format!("{allowed:?}")
    })
}

fn case_remove_option_update_filter(h: &Harness) -> Result<(), String> {
    h.reset()?;
    h.run("$GLOBALS['new_allowed_options'] = ['acme' => ['acme_one']];")?;
    let removed = h.run("return remove_filter('allowed_options', 'option_update_filter');")?;
    check(removed == Value::Bool(true), || format!("{removed:?}"))?;
    let has = h.run("return array_key_exists('acme', wp_get_allowed_options());")?;
    check(has == Value::Bool(false), || "the group was merged".into())?;
    // The next request hooks it again.
    h.reset()?;
    let priority = h.run("return has_filter('allowed_options', 'option_update_filter');")?;
    check(priority == Value::Int(10), || format!("{priority:?}"))
}

fn case_rest_recorders(h: &Harness) -> Result<(), String> {
    h.reset()?;
    let priorities = h.run(
        "return [has_action('rest_api_init', '_wp_admin_rest_allowed_options_start'), has_action('rest_api_init', '_wp_admin_rest_allowed_options_end')];",
    )?;
    check(
        priorities == list(vec![Value::Int(i64::MIN), Value::Int(i64::MAX)]),
        || format!("{priorities:?}"),
    )?;
    h.run(
        "$GLOBALS['new_allowed_options'] = ['general' => ['acme_both']]; \
         $GLOBALS['new_whitelist_options'] = &$GLOBALS['new_allowed_options']; \
         add_action('rest_api_init', function () { $GLOBALS['new_allowed_options']['general'][] = 'admin_email'; $GLOBALS['new_allowed_options']['general'][] = 'acme_both'; }); \
         do_action('rest_api_init');",
    )?;
    let port = h
        .container
        .make_port::<dyn AllowedOptions>(ALLOWED_OPTIONS)
        .map_err(|e| e.to_string())?;
    let general = |groups: Vec<(String, Vec<String>)>| {
        groups
            .into_iter()
            .find(|(g, _)| g == "general")
            .map(|(_, n)| n)
            .unwrap_or_default()
    };
    let full = general(port.allowed_options().map_err(|e| e.to_string())?);
    check(full.contains(&"admin_email".to_owned()), || {
        format!("{full:?}")
    })?;
    let classic = general(port.classic_allowed_options().map_err(|e| e.to_string())?);
    check(
        !classic.contains(&"admin_email".to_owned())
            && classic.iter().filter(|n| *n == "acme_both").count() == 1
            && classic.contains(&"blogname".to_owned()),
        || format!("{classic:?}"),
    )?;
    // Put back, through the reference too.
    let after = h.run(
        "return [$GLOBALS['new_allowed_options']['general'], $GLOBALS['new_whitelist_options']['general']];",
    )?;
    let both = format!("{after:?}");
    check(both.matches("admin_email").count() == 2, || both.clone())
}

fn case_whitelist_deprecated(h: &Harness) -> Result<(), String> {
    h.reset()?;
    h.run("wp_get_allowed_options();")?;
    let log = h.run("return implode(\"\\n\", $GLOBALS['log']);")?;
    // `__()` runs even with no callback; no notice without one.
    contains(
        &text(&log),
        "__:Please consider writing more inclusive code.",
    )?;
    check(!text(&log).contains("deprecated_hook"), || text(&log))?;
    h.reset()?;
    h.run(
        "add_filter('whitelist_options', function ($o) { $o['legacy'] = ['old']; return $o; }); \
         $GLOBALS['allowed'] = wp_get_allowed_options();",
    )?;
    let log = h.run("return implode(\"\\n\", $GLOBALS['log']);")?;
    contains(
        &text(&log),
        "deprecated_hook:whitelist_options|5.5.0|allowed_options|Please consider writing more inclusive code.",
    )?;
    let legacy = h.run("return $GLOBALS['allowed']['legacy'][0];")?;
    check(legacy == Value::Str("old".into()), || format!("{legacy:?}"))
}

fn case_allowed_reads_site(h: &Harness) -> Result<(), String> {
    h.reset()?;
    h.run(
        "$GLOBALS['options'] = ['blog_public' => '1', 'upload_path' => 'files']; \
         $GLOBALS['site_options'] = ['initial_db_version' => 30000]; $GLOBALS['not_utf8'] = true; \
         define('WP_HOME', 'https://example.test');",
    )?;
    let allowed = h.run("return wp_get_allowed_options();")?;
    let groups = groups_of(&allowed);
    let group = |g: &str| {
        groups
            .iter()
            .find(|(n, _)| n == g)
            .map(|(_, v)| v.clone())
            .unwrap_or_default()
    };
    let general = group("general");
    check(
        general.contains(&"siteurl".to_owned()) && !general.contains(&"home".to_owned()),
        || format!("{general:?}"),
    )?;
    check(group("writing").contains(&"ping_sites".to_owned()), || {
        "no ping_sites".into()
    })?;
    check(group("writing").contains(&"use_smilies".to_owned()), || {
        "no use_smilies".into()
    })?;
    check(
        group("reading").contains(&"blog_charset".to_owned()),
        || "no blog_charset".into(),
    )?;
    check(
        group("media").contains(&"upload_url_path".to_owned()),
        || "no upload paths".into(),
    )?;
    h.run("$GLOBALS['multisite'] = true;")?;
    let allowed = h.run("return wp_get_allowed_options();")?;
    check(
        !groups_of(&allowed)
            .iter()
            .any(|(g, n)| g == "general" && n.contains(&"siteurl".to_owned())),
        || "siteurl on a network site".into(),
    )
}

fn main() -> ExitCode {
    let reference = match reference_code() {
        Ok(code) => code,
        Err(err) => {
            println!("FAILED: the reference functions: {err}");
            return ExitCode::FAILURE;
        }
    };
    let container = Rc::new(Container::new());
    let hooks = WpHooksArea::new(container.clone(), Rc::new(MemoryHookStore::new()));
    let area = SettingsArea::new(hooks.api(), container.clone());
    area.bind_defaults();
    let areas: Vec<Rc<dyn NativeArea>> = vec![Rc::new(hooks), Rc::new(area)];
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
    let harness = Harness {
        php,
        container,
        reference,
    };
    let mut failed = 0;
    for (name, case) in CASES {
        match case(&harness) {
            Ok(()) => println!("ok: {name}"),
            Err(why) => {
                failed += 1;
                println!("FAILED: {name}: {why}");
            }
        }
    }
    drop(harness);
    if failed == 0 {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}

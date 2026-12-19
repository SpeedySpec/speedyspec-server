//! WordPress's text domain loading functions and `WP_Textdomain_Registry`, recorded from the pinned WordPress release
//! (`compat/i18n-loading`), replayed exactly through the native ones: every return value, every hook with its
//! arguments, `$l10n`'s domains and classes, `$l10n_unloaded`, the registry's arrays, the notices and PHP warnings.
//!
//! PHP boots once per process, so this file has its own `main()` (`harness = false`).

use std::process::ExitCode;
use std::rc::Rc;

use speedyspec_compat::{PhpRunner, area_wordpress, compat_dir, replay, wordpress_release};
use speedyspec_container::Container;
use speedyspec_hooks_memory::MemoryHooks;
use speedyspec_php::{BootOptions, NativeArea, Php};
use speedyspec_wp_hooks_contracts::HookValue;
use speedyspec_wp_hooks_memory::MemoryHookStore;
use speedyspec_wp_hooks_php::WpHooksArea;
use speedyspec_wp_i18n_php::{I18nArea, prepare_release};
use speedyspec_wp_utf8_php::Utf8Area;

const AREA: &str = "i18n-loading";

/// The functions and class under test, which must be the native ones (the class is the area's shell over natives,
/// declared by the area, not by a file of the release).
const NATIVE_CHECK: &str = r#"
$names = array('load_textdomain', 'unload_textdomain', 'load_default_textdomain', 'load_plugin_textdomain',
    'load_muplugin_textdomain', 'load_theme_textdomain', 'load_child_theme_textdomain', '_load_textdomain_just_in_time',
    'get_translations_for_domain', 'is_textdomain_loaded', 'has_translation', 'get_available_languages',
    'wp_get_installed_translations', 'wp_get_pomo_file_data', 'wp_get_l10n_php_file_data');
$php = array();
foreach ($names as $name) { if (!(new ReflectionFunction($name))->isInternal()) { $php[] = $name; } }
$file = (string) (new ReflectionClass('WP_Textdomain_Registry'))->getFileName();
if (!str_starts_with($file, 'speedyspec://')) { $php[] = 'WP_Textdomain_Registry'; }
return json_encode($php);
"#;

fn main() -> ExitCode {
    let release = match wordpress_release(&area_wordpress(AREA)) {
        Ok(root) => root,
        Err(why) => {
            println!("FAILED: the WordPress release: {why}");
            return ExitCode::FAILURE;
        }
    };
    let prepared = match prepare_release(&release, &release.with_file_name("wordpress-i18n-port")) {
        Ok(root) => root,
        Err(why) => {
            println!("FAILED: preparing the release: {why}");
            return ExitCode::FAILURE;
        }
    };
    let container = Rc::new(Container::new());
    let hooks = WpHooksArea::new(container.clone(), Rc::new(MemoryHookStore::new()));
    let i18n = I18nArea::new(container, hooks.api());
    let areas: Vec<Rc<dyn NativeArea>> = vec![Rc::new(hooks), Rc::new(Utf8Area), Rc::new(i18n)];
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
    let setup = format!(
        "define('SPEEDYSPEC_COMPAT_WP_ROOT', {:?}); define('SPEEDYSPEC_COMPAT_PORT', true); require {:?};",
        format!("{}/", prepared.display()),
        compat_dir()
            .join(AREA)
            .join("setup.php")
            .display()
            .to_string()
    );
    let mut runner = PhpRunner::new(php, move |php| {
        php.eval("speedyspec://compat/i18n-loading-setup", &setup)
            .map(|_| ())
            .map_err(|e| e.to_string())
    });

    let mut failed = false;
    let native = runner
        .php()
        .eval("speedyspec://compat/i18n-loading-native", NATIVE_CHECK);
    match &native {
        Ok(HookValue::Str(s)) if s == "[]" => {
            println!("ok: the_loading_functions_and_registry_are_native")
        }
        other => {
            failed = true;
            println!("FAILED: the_loading_functions_and_registry_are_native: {other:?}");
        }
    }

    let mismatches = replay(AREA, &mut runner);
    for mismatch in &mismatches {
        let text = mismatch.to_string();
        println!("  mismatch: {}", &text[..text.floor_char_boundary(900)]);
        if let (Some(e), Some(a)) = (&mismatch.expected, &mismatch.actual) {
            let (e, a) = (format!("{e:?}"), format!("{a:?}"));
            println!("    expected {}", &e[..e.floor_char_boundary(1500)]);
            println!("    actual   {}", &a[..a.floor_char_boundary(1500)]);
        }
    }
    if mismatches.is_empty() {
        println!("ok: replayed_scenarios_match_wordpress");
    } else {
        failed = true;
        println!(
            "FAILED: replayed_scenarios_match_wordpress: {} mismatches",
            mismatches.len()
        );
    }
    if failed {
        ExitCode::FAILURE
    } else {
        ExitCode::SUCCESS
    }
}

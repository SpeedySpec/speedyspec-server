//! The i18n seam's native text domain loading symbols, each against stock WordPress 7.2-RC2 in the embedded PHP. Only
//! symbols whose dependencies are all native are here (the guide's `bench-eligible` stage): eight of `l10n.php`'s
//! loading functions and eight of `WP_Textdomain_Registry`'s methods. `load_textdomain()`, the theme and plugin
//! loaders, `_load_textdomain_just_in_time()`, `get_translations_for_domain()` and
//! `WP_Textdomain_Registry::invalidate_mo_files_cache()` reach WordPress functions that are not native yet, so they
//! wait.
//!
//! The sides boot as `tests/compat_loading.rs` records and replays them, and both load `compat/i18n-loading/setup.php`
//! (its stand-ins for the options and theme functions are the same PHP on both sides; its watched hooks are not
//! added, so no listener is timed). `native` is the hooks, UTF-8, object cache and i18n areas over the release
//! speedyspec-wp-i18n-php prepares, with the runtime stripping the release's declarations of what the areas declare.
//! `wordpress` is RC2's own files (its Hook API, object cache, l10n classes, `l10n.php` and the registry) from the
//! unprepared release with no native areas. Both then make the registry and start the object cache as
//! `wp-settings.php` does. The language files are the WordPress tests' (`tests/php/data`).
//!
//! Each case is a symbol id (the guide's), a setup (untimed, run once) and a body. The body runs `n` times in a PHP
//! `for` loop that PHP times (`hrtime`), so the Rust-to-PHP call isn't measured; the loop's own cost is the same on
//! both sides. The registry's private methods are called through `bench_invoker()`, a closure bound to the class,
//! and the public ones too, for evenness; its cost is the same on both sides.
//!
//! Before anything is timed, a check process per side runs every case twice and prints both runs' results (paths
//! written as `{data}` and `{wp}`). The second run is the warm path the timed loop sits in. The two sides must print
//! the same, or the bench stops before timing anything.
//!
//! With `SPEEDYSPEC_BENCH_SIDE` unset this binary runs the checks, then itself once per side (`--check-only` stops
//! after the checks). Criterion writes `<group>/<side>/new/{benchmark,estimates}.json`, the group being
//! `<bench>/<symbol id>`, and a run manifest `seam_symbols.json` (when the run started, every case's group);
//! `scripts/bench-export.sh` collects them for the guide.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::rc::Rc;
use std::time::Duration;

use criterion::Criterion;
use speedyspec_container::Container;
use speedyspec_hooks_memory::MemoryHooks;
use speedyspec_php::{BootOptions, NativeArea, Php};
use speedyspec_wp_hooks_contracts::HookValue;
use speedyspec_wp_hooks_memory::MemoryHookStore;
use speedyspec_wp_hooks_php::WpHooksArea;
use speedyspec_wp_i18n_php::{I18nArea, prepare_release};
use speedyspec_wp_object_cache_php::ObjectCacheArea;
use speedyspec_wp_utf8_php::Utf8Area;

const AREA: &str = "i18n-loading";

struct Case {
    bench: &'static str,
    id: &'static str,
    setup: &'static str,
    body: &'static str,
}

/// A plugin's German translations, loaded as `bench`.
const LOADED: &str = "load_textdomain('bench', COMPAT_I18N_DATA . '/languages/plugins/internationalized-plugin-de_DE.mo', 'de_DE');";

/// The registry, and a closure that calls any of its methods (private ones included) in the class's scope.
const REGISTRY: &str = "$r = $GLOBALS['wp_textdomain_registry']; $call = bench_invoker($r);";

const CASES: &[Case] = &[
    Case {
        bench: "loading",
        id: "function:get_available_languages",
        setup: "$d = WP_LANG_DIR;",
        body: "get_available_languages($d)",
    },
    Case {
        bench: "loading",
        id: "function:wp_get_installed_translations",
        setup: "",
        body: "wp_get_installed_translations('plugins')",
    },
    Case {
        bench: "loading",
        id: "function:wp_get_pomo_file_data",
        setup: "$f = WP_LANG_DIR . '/de_DE.po';",
        body: "wp_get_pomo_file_data($f)",
    },
    Case {
        bench: "loading",
        id: "function:wp_get_l10n_php_file_data",
        setup: "$f = WP_LANG_DIR . '/de_DE.l10n.php';",
        body: "wp_get_l10n_php_file_data($f)",
    },
    Case {
        bench: "loading",
        id: "function:is_textdomain_loaded",
        setup: LOADED,
        body: "is_textdomain_loaded('bench')",
    },
    Case {
        bench: "loading",
        id: "function:has_translation",
        setup: LOADED,
        body: "has_translation('This is a dummy plugin', 'bench')",
    },
    Case {
        bench: "loading",
        id: "function:unload_textdomain",
        setup: "",
        body: "unload_textdomain('bench-never-loaded')",
    },
    Case {
        bench: "loading",
        id: "function:load_muplugin_textdomain",
        setup: "",
        body: "load_muplugin_textdomain('bench-mu', 'bench-mu/languages')",
    },
    Case {
        bench: "registry",
        id: "method:WP_Textdomain_Registry::init",
        setup: REGISTRY,
        body: "$call('init')",
    },
    Case {
        bench: "registry",
        id: "method:WP_Textdomain_Registry::get",
        setup: REGISTRY,
        body: "$call('get', 'internationalized-plugin', 'de_DE')",
    },
    Case {
        bench: "registry",
        id: "method:WP_Textdomain_Registry::has",
        setup: REGISTRY,
        body: "$call('has', 'internationalized-plugin')",
    },
    Case {
        bench: "registry",
        id: "method:WP_Textdomain_Registry::set",
        setup: REGISTRY,
        body: "$call('set', 'bench-set', 'de_DE', WP_LANG_DIR . '/plugins/')",
    },
    Case {
        bench: "registry",
        id: "method:WP_Textdomain_Registry::set_custom_path",
        setup: REGISTRY,
        body: "$call('set_custom_path', 'bench-custom', WP_LANG_DIR . '/plugins')",
    },
    Case {
        bench: "registry",
        id: "method:WP_Textdomain_Registry::get_language_files_from_path",
        setup: REGISTRY,
        body: "$call('get_language_files_from_path', WP_LANG_DIR . '/plugins/')",
    },
    Case {
        bench: "registry",
        id: "method:WP_Textdomain_Registry::get_paths_for_domain",
        setup: REGISTRY,
        body: "$call('get_paths_for_domain', 'internationalized-plugin')",
    },
    Case {
        bench: "registry",
        id: "method:WP_Textdomain_Registry::get_path_from_lang_dir",
        setup: REGISTRY,
        body: "$call('get_path_from_lang_dir', 'internationalized-plugin', 'de_DE')",
    },
];

/// After the setup file: the registry and the object cache as `wp-settings.php` makes them, and the invoker.
const HELPERS: &str = r#"
wp_cache_init();
$GLOBALS['wp_textdomain_registry'] = new WP_Textdomain_Registry();
$GLOBALS['wp_textdomain_registry']->init();

function bench_invoker(object $object): Closure
{
    return Closure::bind(static fn (string $method, mixed ...$args): mixed => $object->$method(...$args), null, get_class($object));
}
return true;
"#;

fn criterion_dir() -> PathBuf {
    let target = std::env::var_os("CARGO_TARGET_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target"));
    target.join("criterion")
}

fn literal(text: &str) -> String {
    format!("'{}'", text.replace('\\', "\\\\").replace('\'', "\\'"))
}

fn boot(side: &str) -> Php {
    let release = speedyspec_compat::wordpress_release(&speedyspec_compat::area_wordpress(AREA))
        .expect("the pinned release");
    let native = side == "native";
    let (root, areas, strip): (PathBuf, Vec<Rc<dyn NativeArea>>, Vec<PathBuf>) = if native {
        let prepared = prepare_release(&release, &release.with_file_name("wordpress-i18n-port"))
            .expect("the prepared release");
        let container = Rc::new(Container::new());
        let hooks = WpHooksArea::new(container.clone(), Rc::new(MemoryHookStore::new()));
        let i18n = I18nArea::new(container.clone(), hooks.api());
        let cache = ObjectCacheArea::new(container, None);
        let areas: Vec<Rc<dyn NativeArea>> = vec![
            Rc::new(hooks),
            Rc::new(Utf8Area),
            Rc::new(cache),
            Rc::new(i18n),
        ];
        // The prepared release links the files it leaves alone to the release's own, which PHP opens by their real
        // path, so both roots are stripped.
        (prepared.clone(), areas, vec![prepared, release])
    } else {
        // Stock's side: nothing is native, so nothing is stripped.
        (release, Vec::new(), Vec::new())
    };
    let php = Php::boot(BootOptions {
        hooks: Rc::new(MemoryHooks::new()),
        preload: &[],
        areas,
        strip_native_under: strip,
    })
    .expect("PHP boots");
    let setup = format!(
        "define('SPEEDYSPEC_COMPAT_WP_ROOT', {}); define('SPEEDYSPEC_COMPAT_PORT', {native}); require {}; return true;",
        literal(&format!("{}/", root.display())),
        literal(
            &speedyspec_compat::compat_dir()
                .join(AREA)
                .join("setup.php")
                .display()
                .to_string()
        ),
    );
    php.eval("speedyspec://bench/setup", &setup)
        .expect("WordPress's l10n loads");
    php.eval("speedyspec://bench/helpers", HELPERS)
        .expect("the registry and helpers");
    let which = php
        .eval(
            "speedyspec://bench/side",
            "return (new ReflectionFunction('load_textdomain'))->isInternal() ? 'native' : 'wordpress';",
        )
        .expect("the side answers");
    assert!(
        matches!(&which, HookValue::Str(s) if s == side),
        "{side} side runs {which:?}"
    );
    php
}

fn run(php: &Php, code: &str) -> String {
    match php.eval("speedyspec://bench/case", code) {
        Ok(HookValue::Str(s)) => s,
        other => panic!("{code}: {other:?}"),
    }
}

/// Prints every case's result twice (cold, then the warm path the timed loop sits in), one line each.
fn check(side: &str) {
    let php = boot(side);
    for case in CASES {
        let code = format!(
            "{} $a = compat_i18n_out({}); $b = compat_i18n_out({}); return json_encode(array($a, $b));",
            case.setup, case.body, case.body
        );
        println!("{}/{}: {}", case.bench, case.id, run(&php, &code));
    }
}

fn time(side: &str) {
    let php = boot(side);
    let mut criterion = Criterion::default()
        .output_directory(&criterion_dir())
        .warm_up_time(Duration::from_secs(1))
        .measurement_time(Duration::from_secs(3))
        .configure_from_args();
    for case in CASES {
        let mut group = criterion.benchmark_group(format!("{}/{}", case.bench, case.id));
        group.bench_function(side, |b| {
            b.iter_custom(|n| {
                let code = format!(
                    "{} $start = hrtime(true); for ($i = 0; $i < {n}; $i++) {{ {}; }} return (string) (hrtime(true) - $start);",
                    case.setup, case.body
                );
                Duration::from_nanos(run(&php, &code).parse().expect("nanoseconds"))
            });
        });
        group.finish();
    }
}

fn main() {
    if let Ok(side) = std::env::var("SPEEDYSPEC_BENCH_SIDE") {
        if std::env::args().any(|a| a == "--check-only") {
            check(&side);
        } else {
            time(&side);
        }
        return;
    }
    let me = std::env::current_exe().expect("this binary");
    let checked: Vec<String> = ["native", "wordpress"]
        .iter()
        .map(|side| {
            let out = Command::new(&me)
                .env("SPEEDYSPEC_BENCH_SIDE", side)
                .arg("--check-only")
                .output()
                .expect("the check runs");
            assert!(
                out.status.success(),
                "{side} check: {}",
                String::from_utf8_lossy(&out.stderr)
            );
            String::from_utf8(out.stdout).expect("UTF-8")
        })
        .collect();
    if checked[0] != checked[1] {
        for (n, w) in checked[0].lines().zip(checked[1].lines()) {
            if n != w {
                eprintln!("differ:\n  native:    {n}\n  wordpress: {w}");
            }
        }
        std::process::exit(1);
    }
    println!("{} cases answer the same on both sides", CASES.len());
    if std::env::args().any(|a| a == "--check-only") {
        return;
    }

    let dir = criterion_dir();
    std::fs::create_dir_all(&dir).expect("the criterion directory");
    let started = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .expect("after 1970")
        .as_secs_f64();
    let groups: Vec<String> = CASES
        .iter()
        .map(|c| format!("{}/{}", c.bench, c.id))
        .collect();
    std::fs::write(
        dir.join("seam_symbols.json"),
        serde_json::json!({ "started": started, "groups": groups }).to_string(),
    )
    .expect("the run manifest");
    let passthrough: Vec<String> = std::env::args()
        .skip(1)
        .filter(|a| a != "--bench")
        .collect();
    for side in ["native", "wordpress"] {
        let status = Command::new(&me)
            .env("SPEEDYSPEC_BENCH_SIDE", side)
            .arg("--bench")
            .args(&passthrough)
            .status()
            .expect("the side runs");
        assert!(status.success(), "{side} side failed");
    }
}

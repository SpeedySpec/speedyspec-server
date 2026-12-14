//! The native `wp_kses_post()` against the pinned WordPress release's own kses.php in the same embedded PHP (goal: at
//! least 5x), on the benchmark corpus. Run on demand: `SPEEDYSPEC_KSES_BENCH=1 cargo test --release -p speedyspec-wp-kses-php
//! --test bench_php`.
//!
//! `SPEEDYSPEC_BENCH_REPORT=<path>` also writes a JSON report (`speedyspec_wp_text_corpus::BenchReport`) of the 26
//! kses.php symbols (of the 59 eligible: a symbol is reported only when everything it reaches, including string callbacks and default-filters.php hook callbacks, is native), each timed against WordPress's own PHP on the inputs below. Those rows are
//! report-only: they never fail the run. `wp_kses_post()`'s gate is unchanged.
//!
//! The release's kses.php is loaded a second time inside `namespace Legacy`, its string callbacks pointed at the
//! `Legacy\` functions, so both run side by side over the same globals and hooks.

use std::rc::Rc;

use speedyspec_container::Container;
use speedyspec_container_php::ContainerArea;
use speedyspec_hooks_memory::MemoryHooks;
use speedyspec_php::{BootOptions, NativeArea, Php};
use speedyspec_php_ext::{Key, Value, twins_area};
use speedyspec_wp_hooks_memory::MemoryHookStore;
use speedyspec_wp_hooks_php::WpHooksArea;
use speedyspec_wp_kses_php::{KsesArea, PORTED_FUNCTIONS, prepare_release};
use speedyspec_wp_kses_testkit::{bench_page, bench_snippets};
use speedyspec_wp_text_corpus::{BenchReport, BenchRow, Estimate};

const GOAL: f64 = 5.0;

/// Samples per symbol and input group (each is the mean time of a call over several passes).
const SAMPLES: usize = 30;

/// How a report symbol is called: `{F}` stands for the function (native, or `Legacy\` for WordPress's own),
/// `$d` for one input, `$A` for `wp_kses_allowed_html( 'post' )` and `$P` for `wp_allowed_protocols()`.
enum Inputs {
    /// Called on each of the benchmark snippets and on the page.
    Text,
    /// Called once with fixed arguments: the function takes no text.
    Fixed,
}

/// The 26 kses.php symbols the report covers (of the 59 eligible: a symbol is reported only when everything it
/// reaches, including string callbacks and default-filters.php hook callbacks, is native), and how each is called.
const REPORT: &[(&str, &str, Inputs)] = &[
    ("wp_kses_allowed_html", "{F}('post')", Inputs::Fixed),
    (
        "_wp_kses_allow_note_mention_span",
        "{F}(array('p' => array()), 'pre_comment_content')",
        Inputs::Fixed,
    ),
    ("wp_kses_version", "{F}()", Inputs::Fixed),
    ("wp_kses_uri_attributes", "{F}()", Inputs::Fixed),
    (
        "wp_kses_attr_parse",
        "{F}('<a href=\"https://example.com/a?b=1\" class=\"x y\" title=\"T\" disabled>')",
        Inputs::Fixed,
    ),
    (
        "wp_kses_hair_parse",
        "{F}(' href=\"https://example.com/a?b=1\" class=\"x y\" title=\"T\" disabled data-x=1')",
        Inputs::Fixed,
    ),
    (
        "wp_kses_check_attr_val",
        "{F}('abcdef', '', 'maxlen', '10')",
        Inputs::Fixed,
    ),
    ("wp_kses_bad_protocol", "{F}($d, $P)", Inputs::Text),
    ("wp_kses_no_null", "{F}($d)", Inputs::Text),
    ("wp_kses_stripslashes", "{F}($d)", Inputs::Text),
    (
        "wp_kses_array_lc",
        "{F}(array('A' => array('HREF' => true, 'Class' => true), 'IMG' => array('SRC' => true)))",
        Inputs::Fixed,
    ),
    ("wp_kses_bad_protocol_once", "{F}($d, $P)", Inputs::Text),
    (
        "wp_kses_bad_protocol_once2",
        "{F}('https', $P)",
        Inputs::Fixed,
    ),
    ("wp_kses_normalize_entities", "{F}($d)", Inputs::Text),
    (
        "wp_kses_named_entities",
        "{F}(array('&nbsp;', 'nbsp'))",
        Inputs::Fixed,
    ),
    (
        "wp_kses_xml_named_entities",
        "{F}(array('&amp;', 'amp'))",
        Inputs::Fixed,
    ),
    (
        "wp_kses_normalize_entities2",
        "{F}(array('&#038;', '038'))",
        Inputs::Fixed,
    ),
    (
        "wp_kses_normalize_entities3",
        "{F}(array('&#x26;', '26'))",
        Inputs::Fixed,
    ),
    ("valid_unicode", "{F}(8364)", Inputs::Fixed),
    ("wp_kses_decode_entities", "{F}($d)", Inputs::Text),
    (
        "_wp_kses_decode_entities_chr",
        "{F}(array('&#65;', '65'))",
        Inputs::Fixed,
    ),
    (
        "_wp_kses_decode_entities_chr_hexdec",
        "{F}(array('&#x41;', '41'))",
        Inputs::Fixed,
    ),
    ("kses_remove_filters", "{F}()", Inputs::Fixed),
    (
        "_wp_add_global_attributes",
        "{F}(array('a' => array('href' => true), 'p' => array(), 'img' => array('src' => true)))",
        Inputs::Fixed,
    ),
    (
        "_wp_kses_restricts_attribute_values",
        "{F}(array('href' => array('maxlen' => 10), 'class' => true))",
        Inputs::Fixed,
    ),
    (
        "_wp_kses_directive_binds_value_restricted_attribute",
        "{F}('data-wp-bind--href', array('href' => array('maxlen' => 10), 'class' => true))",
        Inputs::Fixed,
    ),
];

/// Starts the PHP of a timed or compared call: the shared arguments.
const PRELUDE: &str = "$A = wp_kses_allowed_html('post'); $P = wp_allowed_protocols();";

/// Whether the native and legacy calls return the same on every input in `$GLOBALS['bench_docs']`; on the first
/// difference (or a throw), what happened.
fn agree(native: &str, legacy: &str) -> Result<(), String> {
    let code = format!(
        "{PRELUDE} try {{ foreach ($GLOBALS['bench_docs'] as $d) {{ $n = {native}; $l = {legacy}; if ($n !== $l) {{ return var_export([$d, $n, $l], true); }} }} }} catch (\\Throwable $e) {{ return get_class($e) . ': ' . $e->getMessage(); }} return true;"
    );
    match speedyspec_php::eval("agree", &code) {
        Ok(Value::Bool(true)) => Ok(()),
        other => Err(format!("{other:?}")),
    }
}

/// `SAMPLES` timings (nanoseconds per call) of the native and the legacy call, taken alternately so both see the same
/// machine load. A sample is the mean over enough passes of the inputs to last a couple of milliseconds.
fn samples(native: &str, legacy: &str) -> Result<(Vec<f64>, Vec<f64>), String> {
    let code = format!(
        "{PRELUDE} $docs = $GLOBALS['bench_docs']; $c = count($docs);
        $t = hrtime(true); foreach ($docs as $d) {{ {native}; }} $one = max(hrtime(true) - $t, 1);
        $reps = max(1, min(100000, (int) (2000000 / $one)));
        $n = []; $l = [];
        for ($s = 0; $s < {SAMPLES}; $s++) {{
            $t = hrtime(true);
            for ($rep = 0; $rep < $reps; $rep++) {{ foreach ($docs as $d) {{ {native}; }} }}
            $n[] = (hrtime(true) - $t) / (1.0 * $reps * $c);
            $t = hrtime(true);
            for ($rep = 0; $rep < $reps; $rep++) {{ foreach ($docs as $d) {{ {legacy}; }} }}
            $l[] = (hrtime(true) - $t) / (1.0 * $reps * $c);
        }}
        return [$n, $l];"
    );
    let floats = |value: &Value| match value {
        Value::Array(items) => items
            .iter()
            .map(|(_, v)| match v {
                Value::Float(f) => Ok(*f),
                other => Err(format!("{other:?}")),
            })
            .collect::<Result<Vec<f64>, String>>(),
        other => Err(format!("{other:?}")),
    };
    match speedyspec_php::eval("samples", &code) {
        Ok(Value::Array(pair)) if pair.len() == 2 => Ok((floats(&pair[0].1)?, floats(&pair[1].1)?)),
        other => Err(format!("{other:?}")),
    }
}

/// Whether the runtime declares `symbol` natively: the global function is internal, or a PHP declaration the
/// runtime evaluates (`speedyspec://` code, the facade over the native), not WordPress's own file.
fn is_native(symbol: &str) -> bool {
    let code = format!(
        "$f = new ReflectionFunction('{symbol}'); return $f->isInternal() || str_starts_with((string) $f->getFileName(), 'speedyspec://');"
    );
    matches!(speedyspec_php::eval("native", &code), Ok(Value::Bool(true)))
}

/// The report rows of one symbol on one input group: timed, or kept with `agree: false`.
fn row(symbol: &str, group: &str, template: &str) -> BenchRow {
    let native = template.replace("{F}", symbol);
    let legacy = template.replace("{F}", &format!("Legacy\\{symbol}"));
    if !is_native(symbol) {
        eprintln!("report-only: {symbol} is not declared natively; its {group} row is not timed");
        return BenchRow::untimed(symbol, group, false, agree(&native, &legacy).is_ok());
    }
    if let Err(why) = agree(&native, &legacy) {
        eprintln!("report-only: native and legacy {symbol} differ on {group}: {why}");
        return BenchRow::disagreeing(symbol, group);
    }
    match samples(&native, &legacy) {
        Ok((mut n, mut l)) => BenchRow {
            symbol: symbol.to_string(),
            group: group.to_string(),
            native_ns: Estimate::from_samples(&mut n),
            wordpress_ns: Estimate::from_samples(&mut l),
            agree: true,
            native: true,
        },
        Err(why) => {
            eprintln!("report-only: {symbol} on {group} could not be timed: {why}");
            BenchRow::disagreeing(symbol, group)
        }
    }
}

fn set_docs(docs: &[Vec<u8>]) {
    let list = Value::Array(
        docs.iter()
            .enumerate()
            .map(|(i, d)| (Key::Int(i as i64), Value::Bytes(d.clone())))
            .collect(),
    );
    speedyspec_php::set_global("bench_docs", &list).unwrap();
}

/// The release's kses.php as PHP code in `namespace Legacy`, its own functions' string callbacks namespaced too.
fn legacy_kses(source: &str) -> String {
    let mut code = source.trim_start_matches("<?php").to_string();
    for name in PORTED_FUNCTIONS {
        code = code.replace(&format!("'{name}'"), &format!("'Legacy\\\\{name}'"));
    }
    format!(
        "namespace Legacy; use WP_HTML_Tag_Processor; use WP_HTML_Decoder; {code}\nreturn true;"
    )
}

fn seconds(code: &str) -> f64 {
    match speedyspec_php::eval("bench", code) {
        Ok(Value::Float(f)) => f,
        other => panic!("{other:?}"),
    }
}

fn main() {
    if std::env::var_os("SPEEDYSPEC_KSES_BENCH").is_none() {
        println!("skipped: set SPEEDYSPEC_KSES_BENCH=1 to run the PHP benchmark");
        return;
    }
    let release = speedyspec_compat::wordpress_release(&speedyspec_compat::area_wordpress("kses"))
        .expect("the pinned release");
    let out = tempfile::tempdir().unwrap();
    let root = prepare_release(&release, &out.path().join("wordpress")).unwrap();
    let container = Rc::new(Container::new());
    let hooks = WpHooksArea::new(container.clone(), Rc::new(MemoryHookStore::new()));
    let kses = KsesArea::new(container.clone(), hooks.api());
    let areas: Vec<Rc<dyn NativeArea>> = vec![
        twins_area(),
        Rc::new(ContainerArea::new("bench", container)),
        Rc::new(hooks),
        Rc::new(kses),
    ];
    let php = Php::boot(BootOptions {
        hooks: Rc::new(MemoryHooks::new()),
        preload: &[],
        areas,
        strip_native_under: Vec::new(),
    })
    .expect("PHP boots");
    php.restart_request().unwrap();
    let setup = format!(
        "define('ABSPATH', {:?}); define('WPINC', 'wp-includes');
        function current_user_can($capability, ...$args) {{ return false; }}
        add_filter('pre_option', function () {{ return ''; }});
        add_filter('pre_wp_load_alloptions', function () {{ return ['blog_charset' => 'UTF-8']; }});
        foreach (['load', 'compat-utf8', 'compat', 'utf8', 'class-wp-token-map', 'formatting', 'functions', 'kses'] as $f) {{
            require ABSPATH . WPINC . \"/$f.php\";
        }}
        foreach (['html5-named-character-references', 'class-wp-html-attribute-token', 'class-wp-html-span',
            'class-wp-html-doctype-info', 'class-wp-html-text-replacement', 'class-wp-html-decoder',
            'class-wp-html-tag-processor'] as $f) {{
            require ABSPATH . WPINC . \"/html-api/$f.php\";
        }}
        return true;",
        format!("{}/", root.display())
    );
    speedyspec_php::eval("setup", &setup).expect("the release loads");
    let source = std::fs::read_to_string(release.join("wp-includes/kses.php")).unwrap();
    speedyspec_php::eval("legacy", &legacy_kses(&source)).expect("legacy kses loads");

    let iterations = std::env::var("KSES_BENCH_ITERATIONS")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(20);
    let corpora = [("snippets", bench_snippets()), ("page", vec![bench_page()])];
    println!(
        "{:<10} {:>12} {:>12} {:>8} {:>6} {:>5}",
        "corpus", "native MB/s", "legacy MB/s", "ratio", "goal", "met"
    );
    let mut missed = false;
    for (name, docs) in corpora {
        let bytes: usize = docs.iter().map(Vec::len).sum();
        let list = Value::Array(
            docs.iter()
                .enumerate()
                .map(|(i, d)| (Key::Int(i as i64), Value::Bytes(d.clone())))
                .collect(),
        );
        speedyspec_php::set_global("bench_docs", &list).unwrap();
        // Both must agree before either is timed.
        let same = speedyspec_php::eval(
            "agree",
            "foreach ($GLOBALS['bench_docs'] as $d) { if (wp_kses_post($d) !== Legacy\\wp_kses_post($d)) { return false; } } return true;",
        );
        assert!(
            matches!(same, Ok(Value::Bool(true))),
            "native and legacy differ on {name}: {same:?}"
        );
        let timed = |f: &str| {
            seconds(&format!(
                "$docs = $GLOBALS['bench_docs']; $t = hrtime(true);
                for ($i = 0; $i < {iterations}; $i++) {{ foreach ($docs as $d) {{ {f}($d); }} }}
                return (hrtime(true) - $t) / 1e9;"
            ))
        };
        let native = (0..3)
            .map(|_| timed("wp_kses_post"))
            .fold(f64::MAX, f64::min);
        let legacy = (0..3)
            .map(|_| timed("Legacy\\wp_kses_post"))
            .fold(f64::MAX, f64::min);
        let mb = |s: f64| (bytes * iterations) as f64 / s / 1e6;
        let ratio = legacy / native;
        missed |= ratio < GOAL;
        println!(
            "{name:<10} {:>12.1} {:>12.1} {ratio:>8.1} {GOAL:>6.0} {:>5}",
            mb(native),
            mb(legacy),
            if ratio >= GOAL { "yes" } else { "NO" }
        );
    }
    // Report-only: every kses.php symbol, never part of the gate.
    if std::env::var_os("SPEEDYSPEC_BENCH_REPORT").is_some() {
        let mut rows = Vec::new();
        for (symbol, template, inputs) in REPORT {
            match inputs {
                Inputs::Text => {
                    set_docs(&bench_snippets());
                    rows.push(row(symbol, "snippets", template));
                    set_docs(&[bench_page()]);
                    rows.push(row(symbol, "page", template));
                }
                Inputs::Fixed => {
                    set_docs(&[Vec::new()]);
                    rows.push(row(symbol, "fixed", template));
                }
            }
        }
        let report = BenchReport::current(rows, &speedyspec_wp_kses_testkit::wordpress());
        report.write_if_requested().expect("the report is written");
    }
    if missed {
        std::process::exit(1);
    }
}

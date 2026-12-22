//! The native formatting functions against the pinned WordPress release's own formatting.php in the same embedded PHP, on the
//! corpus's inputs, called from PHP as WordPress calls them. Run on demand:
//! `SPEEDYSPEC_TEXT_BENCH=1 cargo test --release -p speedyspec-wp-text-php --test bench_php` (add
//! `SPEEDYSPEC_TEXT_BENCH_ONLY=<function>` to time one function).
//!
//! `SPEEDYSPEC_BENCH_REPORT=<path>` also writes a JSON report (`speedyspec_wp_text_corpus::BenchReport`) of the 42
//! formatting.php symbols in `REPORT`, each timed against WordPress's own PHP on the corpus's inputs (the full
//! recorded arguments; five symbols the corpus never calls use fixed arguments). Rows of symbols with no gate are
//! report-only and never fail the run; a symbol whose results differ keeps its row with `agree: false`. The gates
//! below are unchanged.
//!
//! The release's formatting.php is loaded a second time inside `namespace Legacy`, its string callbacks pointed at
//! the `Legacy\` functions, so both run side by side over the same globals, settings and hooks.
//!
//! Gates: every function at least as fast as PHP on every input group, less a 5% margin for noise on a loaded
//! machine (0.95x); three documented exceptions, `wp_rel_nofollow` (0.9x: plan 4 measured it level with PHP, its time is
//! slashing the whole text) and `esc_textarea` on short inputs (0.8x: WordPress's own body calls `get_option()` on
//! every call, which the native must make through PHP, and on a few bytes that call costs more than the escaping);
//! `wp_strip_all_tags` on short inputs (0.65x: the fast path's check that its handler hasn't been rebound costs
//! about a fifth of a call on a few bytes);
//! and the `the_content` chain at least 3.5x. The chain's 5x target is reported.
//!
//! Formatting's callbacks added by name run as Rust callbacks. The chain, and a `pre_user_url`-style pair
//! (`wp_strip_all_tags` then `sanitize_url`) on short URLs, are also timed against the same callbacks registered
//! through `WP_Hook::add_filter()`, which keeps them PHP callables: the swap must reach 0.95x of that or better.
//! `SPEEDYSPEC_TEXT_BENCH_ONLY=chain` times only the chains and the pair.

use std::rc::Rc;

use speedyspec_container::Container;
use speedyspec_container_php::ContainerArea;
use speedyspec_hooks_memory::MemoryHooks;
use speedyspec_php::{BootOptions, NativeArea, Php};
use speedyspec_php_ext::{Key, Value, twins_area};
use speedyspec_wp_hooks_memory::MemoryHookStore;
use speedyspec_wp_hooks_php::WpHooksArea;
use speedyspec_wp_kses_php::KsesArea;
use speedyspec_wp_text_corpus::{
    BenchReport, BenchRow, Estimate, Php as Recorded, cases, inputs, page, to_value,
};
use speedyspec_wp_text_php::{TextArea, prepare_release};

/// The chain's floor and its target (spec).
const CHAIN_FLOOR: f64 = 3.5;
const CHAIN_TARGET: f64 = 5.0;
/// Rust callbacks against the same callbacks kept as PHP callables: never slower, less noise.
const SWAP_FLOOR: f64 = 0.95;

/// The functions timed, and the corpus function whose inputs each uses.
const FUNCTIONS: &[&str] = &[
    "esc_html",
    "esc_attr",
    "esc_textarea",
    "esc_url",
    "sanitize_key",
    "sanitize_title",
    "sanitize_title_with_dashes",
    "sanitize_text_field",
    "sanitize_file_name",
    "sanitize_html_class",
    "is_email",
    "sanitize_email",
    "remove_accents",
    "wptexturize",
    "wpautop",
    "shortcode_unautop",
    "capital_P_dangit",
    "convert_chars",
    "force_balance_tags",
    "wp_strip_all_tags",
    "convert_smilies",
    "make_clickable",
    "wp_rel_nofollow",
];

/// Samples per symbol and input group (each is the mean time of a call over several passes).
const SAMPLES: usize = 30;

/// Where a report symbol's inputs come from.
enum Inputs {
    /// Every usable recorded call, with its full arguments, called as `{F}(...$d)`.
    Corpus,
    /// The strings of wpautop's inputs as `$d`, with the template's other arguments fixed.
    Text,
    /// One call with fixed arguments.
    Fixed,
}

/// The 42 formatting.php symbols the report covers (of the 68 eligible: a symbol is reported only when everything it
/// reaches, including string callbacks and default-filters.php hook callbacks, is native). The ones also in `FUNCTIONS` are timed on that gate's inputs;
/// the rest by their template (`{F}` is the function, native or `Legacy\`, `$d` an input).
const REPORT: &[(&str, &str, Inputs)] = &[
    ("wp_html_split", "{F}(...$d)", Inputs::Corpus),
    ("get_html_split_regex", "{F}()", Inputs::Fixed),
    ("wp_replace_in_html_tags", "{F}(...$d)", Inputs::Corpus),
    ("shortcode_unautop", "", Inputs::Corpus),
    ("wp_specialchars_decode", "{F}(...$d)", Inputs::Corpus),
    ("sanitize_key", "", Inputs::Corpus),
    ("sanitize_sql_orderby", "{F}(...$d)", Inputs::Corpus),
    ("sanitize_html_class", "", Inputs::Corpus),
    ("sanitize_locale_name", "{F}(...$d)", Inputs::Corpus),
    ("convert_invalid_entities", "{F}(...$d)", Inputs::Corpus),
    ("force_balance_tags", "", Inputs::Corpus),
    ("zeroise", "{F}(...$d)", Inputs::Corpus),
    ("backslashit", "{F}(...$d)", Inputs::Corpus),
    ("trailingslashit", "{F}(...$d)", Inputs::Corpus),
    ("untrailingslashit", "{F}(...$d)", Inputs::Corpus),
    (
        "antispambot",
        "[mt_srand(7), {F}('someone@example.com', 1)][1]",
        Inputs::Fixed,
    ),
    ("_split_str_by_whitespace", "{F}($d, 100)", Inputs::Text),
    ("sanitize_email", "", Inputs::Corpus),
    ("ent2ncr", "{F}(...$d)", Inputs::Corpus),
    ("_deep_replace", "{F}(...$d)", Inputs::Corpus),
    ("htmlentities2", "{F}(...$d)", Inputs::Corpus),
    ("tag_escape", "{F}(...$d)", Inputs::Corpus),
    ("wp_make_link_relative", "{F}(...$d)", Inputs::Corpus),
    (
        "wp_parse_str",
        "[{F}('a=1&b[]=2&c=%20x', $r), $r][1]",
        Inputs::Fixed,
    ),
    ("normalize_whitespace", "{F}(...$d)", Inputs::Corpus),
    ("wp_basename", "{F}(...$d)", Inputs::Corpus),
    ("sanitize_mime_type", "{F}(...$d)", Inputs::Corpus),
    ("wp_slash", "{F}(...$d)", Inputs::Corpus),
    ("wp_spaces_regexp", "{F}()", Inputs::Fixed),
    ("url_shorten", "{F}(...$d)", Inputs::Corpus),
    ("sanitize_hex_color", "{F}(...$d)", Inputs::Corpus),
    ("sanitize_hex_color_no_hash", "{F}(...$d)", Inputs::Corpus),
    ("maybe_hash_hex_color", "{F}(...$d)", Inputs::Corpus),
    // Phase 1: eligible once the callbacks and helpers they reach are native.
    ("wpautop", "", Inputs::Corpus),
    ("wp_iso_descrambler", "{F}(...$d)", Inputs::Corpus),
    (
        "_autop_newline_preservation_helper",
        "{F}(...$d)",
        Inputs::Corpus,
    ),
    ("_make_email_clickable_cb", "{F}(...$d)", Inputs::Corpus),
    ("_wp_iso_convert", "{F}(...$d)", Inputs::Corpus),
    ("_get_wptexturize_split_regex", "{F}()", Inputs::Fixed),
    (
        "_get_wptexturize_shortcode_regex",
        "{F}(['caption', 'gallery', 'embed'])",
        Inputs::Fixed,
    ),
    (
        "_wptexturize_pushpop_element",
        "[$s = ['pre'], {F}('</pre>', $s, ['pre', 'code']), {F}('<code>', $s, ['pre', 'code']), $s][3]",
        Inputs::Fixed,
    ),
    (
        "wptexturize_primes",
        "{F}(\"He said '5'' and 'six' at 9' \", \"'\", '&#8242;', '&#8216;', '&#8217;')",
        Inputs::Fixed,
    ),
];

/// Whether a recorded value can be passed back to PHP as an argument.
fn plain(value: &Recorded) -> bool {
    match value {
        Recorded::Other(_) | Recorded::Threw { .. } => false,
        Recorded::Array(pairs) => pairs.iter().all(|(_, v)| plain(v)),
        _ => true,
    }
}

/// `SAMPLES` timings (nanoseconds per call) of the native and the legacy call over `$GLOBALS['bench_docs']`, taken
/// alternately so both see the same machine load. A sample is the mean over enough passes to last a couple of
/// milliseconds.
fn samples(native: &str, legacy: &str) -> Result<(Vec<f64>, Vec<f64>), String> {
    let code = format!(
        "$docs = $GLOBALS['bench_docs']; $c = count($docs);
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

/// The report row of a symbol on one input group (already in `$GLOBALS['bench_docs']`): compared, then timed, or kept
/// with `agree: false`.
fn row(symbol: &str, group: &str, native: &str, legacy: &str) -> BenchRow {
    if !is_native(symbol) {
        eprintln!("report-only: {symbol} is not declared natively; its {group} row is not timed");
        return BenchRow::untimed(symbol, group, false, agree(native, legacy).is_ok());
    }
    if let Err(why) = agree(native, legacy) {
        eprintln!("report-only: native and legacy {symbol} differ on {group}: {why}");
        return BenchRow::disagreeing(symbol, group);
    }
    match samples(native, legacy) {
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

/// Sets `$GLOBALS['bench_docs']` to a list of argument lists.
fn set_arg_docs(docs: &[Vec<Value>]) {
    let list = Value::Array(
        docs.iter()
            .enumerate()
            .map(|(i, args)| {
                let args = args
                    .iter()
                    .enumerate()
                    .map(|(j, a)| (Key::Int(j as i64), a.clone()))
                    .collect();
                (Key::Int(i as i64), Value::Array(args))
            })
            .collect(),
    );
    speedyspec_php::set_global("bench_docs", &list).unwrap();
}

/// The report rows of a symbol with no gate of its own.
fn rows_for(symbol: &str, template: &str, source: &Inputs) -> Vec<BenchRow> {
    let native = template.replace("{F}", symbol);
    let legacy = template.replace("{F}", &format!("Legacy\\{symbol}"));
    let mut rows = Vec::new();
    match source {
        Inputs::Fixed => {
            set_docs(&[Vec::new()]);
            rows.push(row(symbol, "fixed", &native, &legacy));
        }
        Inputs::Text => {
            let (posts, short): (Vec<_>, Vec<_>) = inputs("wpautop")
                .into_iter()
                .partition(|(s, _)| s.contains("/whole_posts/"));
            let strip =
                |v: Vec<(String, Vec<u8>)>| v.into_iter().map(|(_, b)| b).collect::<Vec<_>>();
            set_docs(&strip(short));
            rows.push(row(symbol, "short", &native, &legacy));
            set_docs(&strip(posts));
            rows.push(row(symbol, "whole_posts", &native, &legacy));
            set_docs(&[page("wpautop")]);
            rows.push(row(symbol, "page", &native, &legacy));
        }
        Inputs::Corpus => {
            let usable: Vec<_> = cases(symbol)
                .into_iter()
                .filter(|c| !c.args.is_empty() && c.args.iter().all(plain) && plain(&c.returned))
                .collect();
            assert!(
                !usable.is_empty(),
                "the corpus has no usable cases for {symbol}"
            );
            let args = |c: &speedyspec_wp_text_corpus::Case| c.args.iter().map(to_value).collect();
            let posts: Vec<Vec<Value>> = usable
                .iter()
                .filter(|c| c.scenario.contains("/whole_posts/"))
                .map(args)
                .collect();
            let short: Vec<Vec<Value>> = usable
                .iter()
                .filter(|c| {
                    !c.scenario.contains("/whole_posts/") && !c.scenario.contains("backtrack")
                })
                .map(args)
                .collect();
            if !short.is_empty() {
                set_arg_docs(&short);
                rows.push(row(symbol, "short", &native, &legacy));
            }
            if !posts.is_empty() {
                set_arg_docs(&posts);
                rows.push(row(symbol, "whole_posts", &native, &legacy));
                let mut first = posts[0].clone();
                first[0] = Value::Bytes(page(symbol));
                set_arg_docs(&[first]);
                rows.push(row(symbol, "page", &native, &legacy));
            }
        }
    }
    rows
}

/// Every function formatting.php declares (each gets a `Legacy\` twin, and its string callbacks are rewritten).
fn declared(source: &str) -> Vec<String> {
    source
        .lines()
        .filter_map(|l| l.strip_prefix("function "))
        .filter_map(|rest| rest.split('(').next())
        .map(|name| name.trim().to_string())
        .collect()
}

/// The release's formatting.php as PHP code in `namespace Legacy`.
fn legacy_formatting(source: &str) -> String {
    let mut code = source.trim_start_matches("<?php").to_string();
    // Names also used as hook names (`apply_filters( 'sanitize_title', ... )`) stay as they are.
    let hooks: Vec<String> = source
        .match_indices("apply_filters(")
        .filter_map(|(at, _)| {
            source[at + "apply_filters(".len()..]
                .trim_start()
                .strip_prefix('\'')
        })
        .filter_map(|rest| rest.split('\'').next())
        .map(str::to_string)
        .collect();
    for name in declared(source).into_iter().filter(|n| !hooks.contains(n)) {
        code = code.replace(&format!("'{name}'"), &format!("'Legacy\\\\{name}'"));
    }
    format!("namespace Legacy; use WP_HTML_Tag_Processor; use WP_Http; {code}\nreturn true;")
}

/// The best of three time-boxed runs of `call` over the inputs in `$GLOBALS['bench_docs']`: bytes per second.
fn rate(call: &str, bytes: usize) -> f64 {
    let code = format!(
        "$docs = $GLOBALS['bench_docs']; $n = 0; $t = hrtime(true);
        do {{ foreach ($docs as $d) {{ {call}; }} $n++; }} while (hrtime(true) - $t < 300000000);
        return [$n, (hrtime(true) - $t) / 1e9];"
    );
    (0..3)
        .map(|_| match speedyspec_php::eval("bench", &code) {
            Ok(Value::Array(items)) => {
                let n = match &items[0].1 {
                    Value::Int(n) => *n as f64,
                    other => panic!("{other:?}"),
                };
                let s = match &items[1].1 {
                    Value::Float(s) => *s,
                    other => panic!("{other:?}"),
                };
                bytes as f64 * n / s
            }
            other => panic!("{other:?}"),
        })
        .fold(0.0, f64::max)
}

/// `a` against `b` over the inputs in `$GLOBALS['bench_docs']`, timed in alternating 0.1-second rounds (eight of
/// each) so both see the same machine load: the best rate of each, in bytes per second.
fn rate_pair(a: &str, b: &str, bytes: usize) -> (f64, f64) {
    let round = |call: &str| {
        let code = format!(
            "$docs = $GLOBALS['bench_docs']; $n = 0; $t = hrtime(true);
            do {{ foreach ($docs as $d) {{ {call}; }} $n++; }} while (hrtime(true) - $t < 100000000);
            return [$n, (hrtime(true) - $t) / 1e9];"
        );
        match speedyspec_php::eval("bench", &code) {
            Ok(Value::Array(items)) => match (&items[0].1, &items[1].1) {
                (Value::Int(n), Value::Float(s)) => bytes as f64 * *n as f64 / s,
                other => panic!("{other:?}"),
            },
            other => panic!("{other:?}"),
        }
    };
    (0..8).fold((0.0, 0.0), |(best_a, best_b), _| {
        (f64::max(best_a, round(a)), f64::max(best_b, round(b)))
    })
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

/// Whether native and legacy agree on every input; on the first difference, the input and both results.
fn agree(native: &str, legacy: &str) -> Result<(), String> {
    let code = format!(
        "foreach ($GLOBALS['bench_docs'] as $d) {{ $n = {native}; $l = {legacy}; if ($n !== $l) {{ return var_export([$d, $n, $l], true); }} }} return true;"
    );
    match speedyspec_php::eval("agree", &code) {
        Ok(Value::Bool(true)) => Ok(()),
        other => Err(format!("{other:?}")),
    }
}

fn main() {
    if std::env::var_os("SPEEDYSPEC_TEXT_BENCH").is_none() {
        println!("skipped: set SPEEDYSPEC_TEXT_BENCH=1 to run the PHP benchmark");
        return;
    }
    let release =
        speedyspec_compat::wordpress_release(&speedyspec_compat::area_wordpress("formatting"))
            .expect("the pinned release");
    let out = tempfile::tempdir().unwrap();
    let root = prepare_release(&release, &out.path().join("wordpress")).unwrap();
    let container = Rc::new(Container::new());
    let hooks = WpHooksArea::new(container.clone(), Rc::new(MemoryHookStore::new()));
    let kses = KsesArea::new(container.clone(), hooks.api());
    let text = TextArea::new(container.clone(), hooks.api(), kses.api());
    let areas: Vec<Rc<dyn NativeArea>> = vec![
        twins_area(),
        Rc::new(ContainerArea::new("bench", container)),
        Rc::new(hooks),
        Rc::new(kses),
        Rc::new(text),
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
        "define('SPEEDYSPEC_COMPAT_WP_ROOT', {:?}); define('SPEEDYSPEC_COMPAT_PORT', true); require {:?}; return true;",
        format!("{}/", root.display()),
        speedyspec_compat::compat_dir()
            .join("formatting/setup.php")
            .display()
            .to_string()
    );
    speedyspec_php::eval("setup", &setup).expect("the release loads");
    let source = std::fs::read_to_string(release.join("wp-includes/formatting.php")).unwrap();
    speedyspec_php::eval("legacy", &legacy_formatting(&source)).expect("legacy formatting loads");

    println!(
        "{:<28} {:<12} {:>13} {:>13} {:>7} {:>6}",
        "function", "group", "native MB/s", "legacy MB/s", "ratio", "met"
    );
    let mut missed = Vec::new();
    let report_wanted = std::env::var_os("SPEEDYSPEC_BENCH_REPORT").is_some();
    let mut report_rows: Vec<BenchRow> = Vec::new();
    // SPEEDYSPEC_TEXT_BENCH_ONLY=name times one function (and skips the chain).
    let only = std::env::var("SPEEDYSPEC_TEXT_BENCH_ONLY").ok();
    for function in FUNCTIONS
        .iter()
        .filter(|f| only.as_deref().is_none_or(|o| o == **f))
    {
        let posts: Vec<Vec<u8>> = inputs(function)
            .into_iter()
            .filter(|(s, _)| s.contains("/whole_posts/"))
            .map(|(_, b)| b)
            .collect();
        let mut groups: Vec<(&str, Vec<Vec<u8>>)> = Vec::new();
        // The short inputs, less the crafted PCRE backtrack cases: they measure the documented backtrack-limit break
        // (PHP gives up where the port finishes), not throughput.
        let short: Vec<Vec<u8>> = inputs(function)
            .into_iter()
            .filter(|(s, _)| !s.contains("/whole_posts/") && !s.contains("backtrack"))
            .map(|(_, b)| b)
            .collect();
        if !short.is_empty() {
            groups.push(("short", short));
        }
        if !posts.is_empty() {
            groups.push(("whole_posts", posts));
            groups.push(("page", vec![page(function)]));
        }
        for (group, docs) in groups {
            let floor = match (*function, group) {
                ("wp_rel_nofollow", _) => 0.9,
                ("esc_textarea", "short") => 0.8,
                ("wp_strip_all_tags", "short") => 0.65,
                _ => 0.95,
            };
            set_docs(&docs);
            let (native, legacy) = (format!("{function}($d)"), format!("Legacy\\{function}($d)"));
            if let Err(why) = agree(&native, &legacy) {
                // Still a failure of the gate, but the report keeps the row.
                eprintln!("native and legacy {function} differ on {group}: {why}");
                missed.push(format!("{function}/{group} differs"));
                if REPORT.iter().any(|(s, _, _)| s == function) {
                    report_rows.push(BenchRow::disagreeing(function, group));
                }
                continue;
            }
            if REPORT.iter().any(|(s, _, _)| s == function) && report_wanted {
                report_rows.push(row(function, group, &native, &legacy));
            }
            let bytes: usize = docs.iter().map(Vec::len).sum();
            let (n, l) = (rate(&native, bytes), rate(&legacy, bytes));
            let ratio = n / l;
            let met = ratio >= floor;
            if !met {
                missed.push(format!("{function}/{group} {ratio:.2}x"));
            }
            println!(
                "{function:<28} {group:<12} {:>13.1} {:>13.1} {ratio:>6.2}x {:>6}",
                n / 1e6 * 0.953_674_3,
                l / 1e6 * 0.953_674_3,
                if met { "yes" } else { "NO" }
            );
        }
    }

    if report_wanted {
        for (symbol, template, source) in REPORT {
            let gated = FUNCTIONS.contains(symbol);
            if !gated && only.as_deref().is_none_or(|o| o == *symbol) {
                report_rows.extend(rows_for(symbol, template, source));
            }
        }
        let report = BenchReport::current(report_rows, &speedyspec_wp_text_corpus::wordpress());
        report.write_if_requested().expect("the report is written");
    }
    if only.as_deref().is_some_and(|o| o != "chain") {
        if !missed.is_empty() {
            eprintln!("FAIL: under the gate: {}", missed.join(", "));
            std::process::exit(1);
        }
        return;
    }
    // the_content's formatting chain, as default-filters.php registers it: natives added by name (Rust callbacks),
    // the same natives through WP_Hook::add_filter() (PHP callables), and legacy.
    speedyspec_php::eval(
        "chain",
        r#"$GLOBALS['wp_filter']['bench_unswapped'] = new WP_Hook();
        $GLOBALS['wp_filter']['bench_pair_unswapped'] = new WP_Hook();
        $chain = [['wptexturize', 10], ['wpautop', 10], ['shortcode_unautop', 10], ['capital_P_dangit', 11], ['convert_smilies', 20]];
        foreach ($chain as [$f, $p]) {
            add_filter('bench_native', $f, $p);
            add_filter('bench_legacy', 'Legacy\\' . $f, $p);
            $GLOBALS['wp_filter']['bench_unswapped']->add_filter('bench_unswapped', $f, $p, 1);
        }
        foreach (['wp_strip_all_tags', 'sanitize_url'] as $f) {
            add_filter('bench_pair', $f);
            $GLOBALS['wp_filter']['bench_pair_unswapped']->add_filter('bench_pair_unswapped', $f, 10, 1);
        }
        return true;"#,
    )
    .unwrap();
    let posts: Vec<Vec<u8>> = inputs("wptexturize")
        .into_iter()
        .filter(|(s, _)| s.contains("/whole_posts/"))
        .map(|(_, b)| b)
        .collect();
    for (group, docs) in [("whole_posts", posts), ("page", vec![page("wptexturize")])] {
        set_docs(&docs);
        let (native, legacy) = (
            "apply_filters('bench_native', $d)",
            "apply_filters('bench_legacy', $d)",
        );
        if let Err(why) = agree(native, legacy) {
            panic!("the native and legacy chains differ on {group}: {why}");
        }
        let unswapped = "apply_filters('bench_unswapped', $d)";
        if let Err(why) = agree(native, unswapped) {
            panic!("the swapped and unswapped chains differ on {group}: {why}");
        }
        let bytes: usize = docs.iter().map(Vec::len).sum();
        let ratio = rate(native, bytes) / rate(legacy, bytes);
        let (n, u) = rate_pair(native, unswapped, bytes);
        let swap = n / u;
        if ratio < CHAIN_FLOOR {
            missed.push(format!("the_content/{group} {ratio:.2}x"));
        }
        if swap < SWAP_FLOOR {
            missed.push(format!("the_content/{group} swap {swap:.2}x"));
        }
        println!(
            "{:<28} {group:<12} {:>13} {:>13} {ratio:>6.2}x {:>6}  (target {CHAIN_TARGET}x: {}; swapped/unswapped {swap:.2}x)",
            "the_content chain",
            "",
            "",
            if ratio >= CHAIN_FLOOR && swap >= SWAP_FLOOR {
                "yes"
            } else {
                "NO"
            },
            if ratio >= CHAIN_TARGET {
                "met"
            } else {
                "not met"
            }
        );
    }
    // A pre_user_url-style pair on short URLs: where the crossing costs most against the work.
    let urls: Vec<Vec<u8>> = inputs("esc_url")
        .into_iter()
        .filter(|(s, _)| !s.contains("/whole_posts/") && !s.contains("backtrack"))
        .map(|(_, b)| b)
        .collect();
    set_docs(&urls);
    let (swapped, unswapped) = (
        "apply_filters('bench_pair', $d)",
        "apply_filters('bench_pair_unswapped', $d)",
    );
    if let Err(why) = agree(swapped, unswapped) {
        panic!("the swapped and unswapped URL pairs differ: {why}");
    }
    let bytes: usize = urls.iter().map(Vec::len).sum();
    let (n, u) = rate_pair(swapped, unswapped, bytes);
    let swap = n / u;
    if swap < SWAP_FLOOR {
        missed.push(format!("url_pair swap {swap:.2}x"));
    }
    println!(
        "{:<28} {:<12} {:>13} {:>13} {swap:>6.2}x {:>6}  (swapped/unswapped)",
        "url pair",
        "short",
        "",
        "",
        if swap >= SWAP_FLOOR { "yes" } else { "NO" }
    );
    if !missed.is_empty() {
        eprintln!("FAIL: under the gate: {}", missed.join(", "));
        std::process::exit(1);
    }
}

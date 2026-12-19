//! The html seam's native symbols, each against stock WordPress 7.2-RC2 in the embedded PHP. Only symbols whose
//! dependencies are all native are here (the guide's `bench-eligible` stage): `WP_HTML_Decoder`'s methods, which reach
//! the HTML5 named character reference table and `mb_chr()`, and `WP_HTML_Doctype_Info::from_doctype_token()`, which
//! reaches nothing.
//!
//! `native` boots the html area and loads nothing; `wordpress` boots no native area and loads RC2's own
//! `class-wp-token-map.php`, the HTML5 table and the html-api class files from the unprepared release.
//!
//! Each case is a bench (`decoder` or `doctype`, one guide graph each), a symbol id (the guide's), a setup (untimed,
//! run once) and a body. The body runs `n` times in a PHP `for` loop that PHP times (`hrtime`), so the Rust-to-PHP call
//! isn't measured; the loop's own cost is the same on both sides.
//!
//! Before anything is timed, a check process per side runs every case once and prints the result's fingerprint. The
//! two sides must print the same, or the bench stops before timing anything.
//!
//! With `SPEEDYSPEC_BENCH_SIDE` unset this binary runs the checks, then itself once per side (`--check-only` stops
//! after the checks). Criterion writes `<bench>/<symbol id>/<side>/new/{benchmark,estimates}.json`, and a run manifest
//! `seam_symbols.json` (when the run started, every case's group) that the guide's export reads.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::rc::Rc;
use std::time::Duration;

use criterion::Criterion;
use speedyspec_hooks::Value;
use speedyspec_hooks_memory::MemoryHooks;
use speedyspec_php::{BootOptions, NativeArea, Php};
use speedyspec_wp_html_php::HtmlArea;

/// A paragraph of post text as editors write it: entities, numeric references, an ambiguous ampersand.
const TEXT: &str = "$t = 'Fish &amp; chips &mdash; &ldquo;the best in town&rdquo; &#8212; served with peas &amp; \
    a lemon wedge. Prices from &pound;9 &ndash; &pound;14. Q&A on Fridays; R&D nights &#x1F41F; &notin; menu &hellip; \
    caf&eacute; open 9&ndash;5 &copy; 2026';";

struct Case {
    bench: &'static str,
    id: &'static str,
    setup: &'static str,
    body: &'static str,
}

const CASES: &[Case] = &[
    Case {
        bench: "decoder",
        id: "method:WP_HTML_Decoder::decode_text_node",
        setup: TEXT,
        body: "WP_HTML_Decoder::decode_text_node($t)",
    },
    Case {
        bench: "decoder",
        id: "method:WP_HTML_Decoder::decode_attribute",
        setup: "$t = 'https://example.com/?a=1&amp;b=2&copy=3&lang=en&notit;x&amp;utm_source=feed&#38;q=caf&eacute;';",
        body: "WP_HTML_Decoder::decode_attribute($t)",
    },
    Case {
        bench: "decoder",
        id: "method:WP_HTML_Decoder::decode",
        setup: TEXT,
        body: "WP_HTML_Decoder::decode('data', $t)",
    },
    Case {
        bench: "decoder",
        id: "method:WP_HTML_Decoder::read_character_reference",
        setup: "$t = 'menu &CounterClockwiseContourIntegral; end';",
        body: "WP_HTML_Decoder::read_character_reference('data', $t, 5, $len)",
    },
    Case {
        bench: "decoder",
        id: "method:WP_HTML_Decoder::code_point_to_utf8_bytes",
        setup: "$c = 0x1F41F;",
        body: "WP_HTML_Decoder::code_point_to_utf8_bytes($c)",
    },
    Case {
        bench: "decoder",
        id: "method:WP_HTML_Decoder::attribute_starts_with",
        setup: "$t = 'JaVa&#x53;cRiPt&colon;alert(document.cookie)';",
        body: "WP_HTML_Decoder::attribute_starts_with($t, 'javascript:', 'ascii-case-insensitive')",
    },
    Case {
        bench: "doctype",
        id: "method:WP_HTML_Doctype_Info::from_doctype_token",
        setup: "$t = '<!DOCTYPE html PUBLIC \"-//W3C//DTD XHTML 1.0 Transitional//EN\" \"http://www.w3.org/TR/xhtml1/DTD/xhtml1-transitional.dtd\">';",
        body: "WP_HTML_Doctype_Info::from_doctype_token($t)",
    },
];

fn criterion_dir() -> PathBuf {
    let target = std::env::var_os("CARGO_TARGET_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target"));
    target.join("criterion")
}

fn boot(side: &str) -> Php {
    let areas: Vec<Rc<dyn NativeArea>> = if side == "native" {
        vec![Rc::new(HtmlArea)]
    } else {
        Vec::new()
    };
    let php = Php::boot(BootOptions {
        hooks: Rc::new(MemoryHooks::new()),
        preload: &[],
        areas,
        strip_native_under: Vec::new(),
    })
    .expect("PHP boots");
    if side == "wordpress" {
        let release = speedyspec_compat::wordpress_release(&speedyspec_compat::pinned_wordpress())
            .expect("the pinned release");
        let wpinc = release.join("wp-includes");
        let mut load = format!(
            "require {:?}; require {:?};",
            wpinc.join("class-wp-token-map.php").display().to_string(),
            wpinc
                .join("html-api/html5-named-character-references.php")
                .display()
                .to_string()
        );
        for name in speedyspec_wp_html_php::CLASS_FILES {
            load.push_str(&format!(
                "require {:?};",
                release.join(name).display().to_string()
            ));
        }
        php.eval("speedyspec://bench/load", &format!("{load} return true;"))
            .expect("WordPress's HTML API loads");
    }
    let internal = php
        .eval("speedyspec://bench/side", "return (new ReflectionClass('WP_HTML_Decoder'))->isInternal() ? 'native' : 'wordpress';")
        .expect("the side answers");
    assert!(
        matches!(&internal, Value::Str(s) if s == side),
        "{side} side runs {internal:?}"
    );
    php
}

fn run(php: &Php, code: &str) -> String {
    match php.eval("speedyspec://bench/case", code) {
        Ok(Value::Str(s)) => s,
        other => panic!("{code}: {other:?}"),
    }
}

/// Prints every case's result, one line each.
fn check(side: &str) {
    let php = boot(side);
    for case in CASES {
        let code = format!(
            "{} $r = {}; return json_encode(is_object($r) ? array(get_class($r), get_object_vars($r)) : $r);",
            case.setup, case.body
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

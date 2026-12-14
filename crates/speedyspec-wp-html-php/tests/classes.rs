//! The native HTML API classes against WordPress's own: `tests/data/run-cases.php` describes each class by reflection
//! and runs behaviour cases (typed constructors, coercion, errors and their messages, subclasses, the decoder and the
//! DOCTYPE parser). `tests/data/record.php` recorded WordPress 7.2-RC2's answers into `tests/data/expected.json`;
//! here the same script runs against the native area and must answer the same.
//!
//! PHP boots once per process, so this test has its own `main()` (`harness = false`).

use std::path::Path;
use std::rc::Rc;

use speedyspec_hooks::Value;
use speedyspec_hooks_memory::MemoryHooks;
use speedyspec_php::{BootOptions, NativeArea, Php};
use speedyspec_wp_html_php::HtmlArea;

fn main() {
    let php = Php::boot(BootOptions {
        hooks: Rc::new(MemoryHooks::new()),
        preload: &[],
        areas: vec![Rc::new(HtmlArea) as Rc<dyn NativeArea>],
        strip_native_under: Vec::new(),
    })
    .expect("PHP boots");

    let data = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data");
    let runner = data.join("run-cases.php");
    let answer = php
        .eval(
            "speedyspec://test/html-classes",
            &format!("return require {:?};", runner.display().to_string()),
        )
        .expect("the cases run");
    let Value::Str(answer) = answer else {
        panic!("run-cases.php answered {answer:?}");
    };
    let actual: serde_json::Value = serde_json::from_str(&answer).expect("JSON");
    let expected: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(data.join("expected.json")).unwrap())
            .unwrap();

    let mut failed = 0;
    for section in ["classes", "cases"] {
        let (want, got) = (&expected[section], &actual[section]);
        for (key, want) in want.as_object().unwrap() {
            let got = &got[key];
            if got == want {
                println!("ok: {section}: {key}");
            } else {
                failed += 1;
                eprintln!("FAIL: {section}: {key}\n  WordPress: {want}\n  native:    {got}");
            }
        }
    }
    if failed > 0 {
        eprintln!("{failed} differ");
        std::process::exit(1);
    }
}

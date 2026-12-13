//! `from_doctype_token` against WordPress's own `WP_HTML_Doctype_Info::from_doctype_token()`, recorded over the data
//! providers of WordPress's `wpHtmlDoctypeInfo.php` and variants built from them (`data/doctypes.json`, by
//! `data/record-doctypes.php`), and the contracts' conformance cases.

use std::path::Path;

use serde_json::Value;
use speedyspec_wp_html::{Doctype, from_doctype_token};
use speedyspec_wp_html_contracts::conformance::check_doctype;

fn hex(value: &Value) -> Option<Vec<u8>> {
    let text = value.as_str()?;
    Some(
        (0..text.len())
            .step_by(2)
            .map(|i| u8::from_str_radix(&text[i..i + 2], 16).expect("hex"))
            .collect(),
    )
}

#[test]
fn matches_wordpress() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/doctypes.json");
    let recorded: Value = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
    let cases = recorded["cases"].as_array().unwrap();
    assert!(cases.len() > 1000, "the recording lost cases");
    let mut failures = Vec::new();
    for case in cases {
        let html = hex(&case["html"]).unwrap();
        let got = from_doctype_token(&html).map(|info| {
            (
                info.name,
                info.public_identifier,
                info.system_identifier,
                info.indicated_compatibility_mode.as_str().to_owned(),
            )
        });
        let want = case["info"].as_array().map(|f| {
            (
                hex(&f[0]),
                hex(&f[1]),
                hex(&f[2]),
                f[3].as_str().unwrap().to_owned(),
            )
        });
        if got != want {
            failures.push(format!(
                "{:?}: got {got:?}, want {want:?}",
                String::from_utf8_lossy(&html)
            ));
        }
    }
    assert!(
        failures.is_empty(),
        "{} of {} differ:\n{}",
        failures.len(),
        cases.len(),
        failures.join("\n")
    );
}

#[test]
fn passes_the_contracts_conformance_cases() {
    let failures = check_doctype(&Doctype);
    assert!(failures.is_empty(), "{failures:#?}");
}

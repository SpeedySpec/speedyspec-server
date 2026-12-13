//! `breaks.json`, the scenarios whose answer differs from WordPress on purpose: each names a scenario that exists and
//! stays disabled, with the difference and its reason.

use std::path::Path;

use serde_json::Value;
use speedyspec_admin_parity::scenario::load_dir;

#[test]
fn every_break_names_a_disabled_scenario_and_says_why() {
    let crate_dir = Path::new(env!("CARGO_MANIFEST_DIR"));
    let text = std::fs::read_to_string(crate_dir.join("breaks.json")).unwrap();
    let document: Value = serde_json::from_str(&text).unwrap();
    let breaks = document["breaks"].as_array().expect("a `breaks` list");
    assert!(!breaks.is_empty());
    for entry in breaks {
        let id = entry["scenario"].as_str().expect("a `scenario`");
        for field in ["category", "crate", "input", "php", "port", "reason"] {
            assert!(
                entry[field].as_str().is_some_and(|s| !s.is_empty()),
                "{id}: no `{field}`"
            );
        }
        let (dir, name) = id.rsplit_once('/').expect("`<scenario dir>/<name>`");
        let scenarios = load_dir(&crate_dir.join("scenarios").join(dir)).unwrap();
        let found = scenarios
            .iter()
            .find(|file| file.path.file_stem().is_some_and(|stem| stem == name))
            .unwrap_or_else(|| panic!("{id}: no such scenario"));
        assert!(
            !found.scenario.enabled,
            "{id} is a break: it stays disabled"
        );
    }
}

//! The checked-in PHPStorm stubs match the area's PHP functions. Rewrite them with `SPEEDYSPEC_UPDATE_STUBS=1`.

use speedyspec_php_stubs::{check_or_update, render};
use speedyspec_wp_settings_php::SettingsArea;

#[test]
fn stubs_up_to_date() {
    let path =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("stubs/speedyspec-wp-settings.php");
    check_or_update(
        &path,
        &render("SpeedySpec settings API", &SettingsArea::stubs()),
    )
    .unwrap();
}

#[test]
fn every_function_has_one_stub() {
    let names: Vec<String> = SettingsArea::stubs().into_iter().map(|s| s.name).collect();
    let mut sorted = names.clone();
    sorted.sort();
    sorted.dedup();
    assert_eq!(sorted.len(), names.len(), "a function stubbed twice");
    let declared: Vec<String> = SettingsArea::FUNCTION_NAMES
        .iter()
        .map(|n| n.to_string())
        .collect();
    assert!(speedyspec_php_stubs::missing(&declared, &SettingsArea::stubs()).is_empty());
    assert_eq!(names.len(), declared.len());
}

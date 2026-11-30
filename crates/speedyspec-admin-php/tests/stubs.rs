//! The checked-in PHPStorm stubs match the area's PHP functions. Rewrite them with `SPEEDYSPEC_UPDATE_STUBS=1`.

use speedyspec_admin_php::AdminArea;
use speedyspec_php_stubs::{check_or_update, render};

#[test]
fn stubs_up_to_date() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("stubs/speedyspec-admin.php");
    check_or_update(&path, &render("SpeedySpec admin API", &AdminArea::stubs())).unwrap();
}

#[test]
fn every_function_has_one_stub() {
    let names: Vec<String> = AdminArea::stubs().into_iter().map(|s| s.name).collect();
    let mut sorted = names.clone();
    sorted.sort();
    sorted.dedup();
    assert_eq!(sorted.len(), names.len(), "a function stubbed twice");
    let declared: Vec<String> = AdminArea::FUNCTION_NAMES
        .iter()
        .map(|n| n.to_string())
        .collect();
    assert!(speedyspec_php_stubs::missing(&declared, &AdminArea::stubs()).is_empty());
    assert_eq!(names.len(), declared.len());
}

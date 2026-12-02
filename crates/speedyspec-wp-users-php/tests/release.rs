//! The prepared release declares none of what the area declares: `capabilities.php` has none of the twelve ported
//! functions left, and both role class files declare nothing; `user_can()` and the rest stay WordPress's.

use speedyspec_wp_users_php::{
    CAPABILITIES_FILE, PORTED_FUNCTIONS, ROLE_CLASS_FILES, ROLE_CLASS_STUB, prepare_release,
};

fn main() {
    let release = speedyspec_compat::wordpress_release(&speedyspec_compat::area_wordpress(
        "users-capabilities",
    ))
    .expect("the pinned release");
    let out = release.with_file_name("wordpress-users-release-test");
    let root = prepare_release(&release, &out).expect("prepares");
    // Preparing the same copy again (another area's chain) changes nothing.
    prepare_release(&release, &out).expect("prepares again");
    let capabilities =
        std::fs::read_to_string(root.join(CAPABILITIES_FILE)).expect("capabilities.php");
    let mut failures = 0;
    for name in PORTED_FUNCTIONS {
        if capabilities.contains(&format!("\nfunction {name}(")) {
            eprintln!("FAIL: {name}() is still in the prepared capabilities.php");
            failures += 1;
        }
    }
    for kept in [
        "function user_can(",
        "function current_user_can(",
        "function author_can(",
        "function user_can_for_site(",
    ] {
        if !capabilities.contains(kept) {
            eprintln!("FAIL: the prepared capabilities.php lost {kept}");
            failures += 1;
        }
    }
    for file in ROLE_CLASS_FILES {
        let text = std::fs::read_to_string(root.join(file)).expect("a role class file");
        if text != ROLE_CLASS_STUB || text.contains("class WP_Role") {
            eprintln!("FAIL: {file} is not the stub");
            failures += 1;
        }
    }
    if failures > 0 {
        std::process::exit(1);
    }
    println!("ok: prepared_release_declares_nothing_twice");
}

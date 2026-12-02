//! The prepared release declares none of what the area declares: `capabilities.php` has none of the twelve ported
//! functions left, both role class files and `class-wp-user.php` declare nothing, and none of the user functions is
//! left in `user.php`, `capabilities.php` or `ms-functions.php`. `current_user_can()`, pluggable.php's guarded
//! `get_userdata()`, `get_user_by()` and `cache_users()`, and `wp_insert_user()` stay WordPress's.

use speedyspec_wp_users_php::{
    CAPABILITIES_FILE, PORTED_FUNCTIONS, ROLE_CLASS_FILES, ROLE_CLASS_STUB, USER_CLASS_FILE,
    USER_CLASS_STUB, USER_FUNCTIONS, prepare_release,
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
        "function current_user_can(",
        "function current_user_can_for_site(",
    ] {
        if !capabilities.contains(kept) {
            eprintln!("FAIL: the prepared capabilities.php lost {kept}");
            failures += 1;
        }
    }
    for (file, names) in USER_FUNCTIONS {
        let text = std::fs::read_to_string(root.join(file)).expect("a user functions file");
        for name in *names {
            if text.contains(&format!("\nfunction {name}(")) {
                eprintln!("FAIL: {name}() is still in the prepared {file}");
                failures += 1;
            }
        }
    }
    let class = std::fs::read_to_string(root.join(USER_CLASS_FILE)).expect("class-wp-user.php");
    if class != USER_CLASS_STUB || class.contains("class WP_User") {
        eprintln!("FAIL: {USER_CLASS_FILE} is not the stub");
        failures += 1;
    }
    let pluggable =
        std::fs::read_to_string(root.join("wp-includes/pluggable.php")).expect("pluggable.php");
    for kept in ["get_userdata", "get_user_by", "cache_users"] {
        if !pluggable.contains(&format!("if ( ! function_exists( '{kept}' ) ) :"))
            || !pluggable.contains(&format!("\tfunction {kept}("))
        {
            eprintln!("FAIL: the prepared pluggable.php lost its guarded {kept}()");
            failures += 1;
        }
    }
    let user = std::fs::read_to_string(root.join("wp-includes/user.php")).expect("user.php");
    if !user.contains("\nfunction wp_insert_user(") {
        eprintln!("FAIL: the prepared user.php lost wp_insert_user()");
        failures += 1;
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

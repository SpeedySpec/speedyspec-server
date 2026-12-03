//! The prepared release declares none of what the area declares: `capabilities.php` has none of the twelve ported
//! functions left, both role class files and `class-wp-user.php` declare nothing, and none of the user functions is
//! left in `user.php` or `capabilities.php`. `ms-functions.php` keeps its three user functions, each a one-line body
//! over its native, so they exist only where WordPress loads that file (on multisite). pluggable.php's guarded
//! `get_userdata()`, `get_user_by()`, `cache_users()`, `wp_set_current_user()`, `wp_get_current_user()` and
//! `is_user_logged_in()`, and `wp_insert_user()`, stay WordPress's. A copy an earlier preparation stripped with phase
//! 2's list loses the current-user functions too.

use speedyspec_wp_users_php::{
    CAPABILITIES_FILE, MULTISITE_FILE, MULTISITE_FUNCTIONS, PORTED_FUNCTIONS, ROLE_CLASS_FILES,
    ROLE_CLASS_STUB, USER_CLASS_FILE, USER_CLASS_STUB, USER_FUNCTIONS, prepare_release,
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
    for name in [
        "current_user_can",
        "current_user_can_for_site",
        "user_can",
        "author_can",
        "user_can_for_site",
    ] {
        if capabilities.contains(&format!("\nfunction {name}(")) {
            eprintln!("FAIL: {name}() is still in the prepared capabilities.php");
            failures += 1;
        }
    }
    let user_file = std::fs::read_to_string(root.join("wp-includes/user.php")).expect("user.php");
    for name in [
        "get_current_user_id",
        "setup_userdata",
        "_wp_get_current_user",
    ] {
        if user_file.contains(&format!("\nfunction {name}(")) {
            eprintln!("FAIL: {name}() is still in the prepared user.php");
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
    let multisite = std::fs::read_to_string(root.join(MULTISITE_FILE)).expect("ms-functions.php");
    for (name, args) in MULTISITE_FUNCTIONS {
        let body = format!(
            "\nfunction {name}( {params} ) {{\n\treturn \\SpeedySpec\\WpUsers\\Native\\{name}( {args} );\n}}\n",
            params = match *name {
                "add_user_to_blog" => "$blog_id, $user_id, $role",
                "remove_user_from_blog" => "$user_id, $blog_id = 0, $reassign = 0",
                _ => "$user = null",
            }
        );
        if multisite.matches(&format!("\nfunction {name}(")).count() != 1
            || !multisite.contains(&body)
        {
            eprintln!(
                "FAIL: {name}() is not a one-line native body in the prepared {MULTISITE_FILE}"
            );
            failures += 1;
        }
    }
    if !multisite.contains("\nfunction wpmu_create_user(") {
        eprintln!("FAIL: the prepared {MULTISITE_FILE} lost wpmu_create_user()");
        failures += 1;
    }
    let class = std::fs::read_to_string(root.join(USER_CLASS_FILE)).expect("class-wp-user.php");
    if class != USER_CLASS_STUB || class.contains("class WP_User") {
        eprintln!("FAIL: {USER_CLASS_FILE} is not the stub");
        failures += 1;
    }
    let pluggable =
        std::fs::read_to_string(root.join("wp-includes/pluggable.php")).expect("pluggable.php");
    for kept in [
        "get_userdata",
        "get_user_by",
        "cache_users",
        "wp_set_current_user",
        "wp_get_current_user",
        "is_user_logged_in",
    ] {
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

    // A copy phase 2's preparation already stripped (its user.php and capabilities.php without phase 2's functions)
    // loses the current-user functions too.
    let older = release.with_file_name("wordpress-users-release-test-phase-2");
    let _ = std::fs::remove_dir_all(&older);
    prepare_release(&release, &older).expect("prepares");
    for (file, phase_two, phase_three) in [
        (
            "wp-includes/user.php",
            &["get_user_option", "wp_get_password_hint"][..],
            &[
                "get_current_user_id",
                "setup_userdata",
                "_wp_get_current_user",
            ][..],
        ),
        (
            CAPABILITIES_FILE,
            &["user_can", "author_can", "user_can_for_site"][..],
            &["current_user_can", "current_user_can_for_site"][..],
        ),
    ] {
        // What phase 2 left: the release's file without phase 2's functions only.
        let original = std::fs::read_to_string(release.join(file)).expect("the release's file");
        let mut stripped = original.clone();
        for name in phase_two {
            stripped =
                speedyspec_wp_users_php::strip_functions(&stripped, file, &[name]).expect("strips");
        }
        std::fs::write(older.join(file), &stripped).expect("writes");
        prepare_release(&release, &older).expect("prepares the older copy");
        let text = std::fs::read_to_string(older.join(file)).expect("the prepared file");
        for name in phase_three {
            if text.contains(&format!("\nfunction {name}(")) {
                eprintln!("FAIL: {name}() is left in an older preparation's {file}");
                failures += 1;
            }
        }
    }
    if failures > 0 {
        std::process::exit(1);
    }
    println!("ok: prepared_release_declares_nothing_twice");
}

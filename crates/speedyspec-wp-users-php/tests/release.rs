//! The prepared release declares none of what the area declares: `capabilities.php` has none of the twelve ported
//! functions left, both role class files and `class-wp-user.php` declare nothing, and none of the user functions is
//! left in `user.php` or `capabilities.php`. `ms-functions.php` keeps its three user functions, each a one-line body
//! over its native, so they exist only where WordPress loads that file (on multisite). pluggable.php's guarded
//! `get_userdata()`, `get_user_by()`, `cache_users()`, `wp_set_current_user()`, `wp_get_current_user()` and
//! `is_user_logged_in()`, and `wp_insert_user()`, stay WordPress's, as do its guarded keys, nonces and referer checks
//! (`wp_salt()`, `wp_hash()`, `wp_nonce_tick()`, `wp_create_nonce()`, `wp_verify_nonce()`, `check_admin_referer()`,
//! `check_ajax_referer()`), which the area declares first. A copy an earlier preparation stripped with phase
//! 2's list loses the current-user functions too.

use speedyspec_wp_users_php::{
    CAPABILITIES_FILE, MULTISITE_FILE, MULTISITE_FUNCTIONS, PORTED_FUNCTIONS, ROLE_CLASS_FILES,
    ROLE_CLASS_STUB, SESSION_CLASS_FILES, SESSION_CLASS_STUB, USER_CLASS_FILE, USER_CLASS_STUB,
    USER_FUNCTIONS, prepare_release,
};

/// user.php's sign-in, authentication callback and session functions the area declares (WordPress 7.2-RC2).
const AUTH_USER_FUNCTIONS: [&str; 11] = [
    "wp_signon",
    "wp_authenticate_username_password",
    "wp_authenticate_email_password",
    "wp_authenticate_cookie",
    "wp_authenticate_spam_check",
    "wp_validate_logged_in_cookie",
    "wp_get_session_token",
    "wp_get_all_sessions",
    "wp_destroy_current_session",
    "wp_destroy_other_sessions",
    "wp_destroy_all_sessions",
];

/// pluggable.php's sign-in and auth cookie functions, which the area declares and pluggable.php keeps guarded.
const AUTH_PLUGGABLES: [&str; 8] = [
    "wp_authenticate",
    "wp_logout",
    "wp_validate_auth_cookie",
    "wp_generate_auth_cookie",
    "wp_parse_auth_cookie",
    "wp_set_auth_cookie",
    "wp_clear_auth_cookie",
    "auth_redirect",
];

/// user.php's write functions the area declares (WordPress 7.2-RC2).
const WRITE_FUNCTIONS: [&str; 12] = [
    "username_exists",
    "email_exists",
    "validate_username",
    "wp_insert_user",
    "wp_update_user",
    "wp_create_user",
    "_get_additional_user_keys",
    "register_new_user",
    "wp_send_new_user_notifications",
    "send_confirmation_on_profile_email",
    "new_user_email_admin_notice",
    "wp_register_persisted_preferences_meta",
];

/// pluggable.php's keys, nonces and referer checks, which the area declares and pluggable.php keeps guarded
/// (WordPress 7.2-RC2).
const KEYS_FUNCTIONS: [&str; 7] = [
    "check_admin_referer",
    "check_ajax_referer",
    "wp_nonce_tick",
    "wp_verify_nonce",
    "wp_create_nonce",
    "wp_salt",
    "wp_hash",
];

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
    // The writes are the area's: none of the twelve user.php functions is left, and wp-admin/includes/user.php's two
    // are one line over their natives. pluggable.php keeps its guarded wp_set_password(), which the area declares first.
    let user = std::fs::read_to_string(root.join("wp-includes/user.php")).expect("user.php");
    for name in WRITE_FUNCTIONS {
        if user.contains(&format!("\nfunction {name}(")) {
            eprintln!("FAIL: {name}() is still in the prepared user.php");
            failures += 1;
        }
    }
    if !pluggable.contains("if ( ! function_exists( 'wp_set_password' ) ) :") {
        eprintln!("FAIL: the prepared pluggable.php lost its guarded wp_set_password()");
        failures += 1;
    }
    // The keys, nonces and referer checks are the area's (keys.php declares them first): pluggable.php keeps its seven
    // guarded copies, which are then skipped.
    for kept in KEYS_FUNCTIONS {
        if !pluggable.contains(&format!("if ( ! function_exists( '{kept}' ) ) :"))
            || !pluggable.contains(&format!("\tfunction {kept}("))
        {
            eprintln!("FAIL: the prepared pluggable.php lost its guarded {kept}()");
            failures += 1;
        }
    }
    let admin = std::fs::read_to_string(root.join(speedyspec_wp_users_php::ADMIN_USER_FILE))
        .expect("the admin user file");
    for (name, args) in [
        ("get_editable_roles", "()"),
        ("wp_delete_user", "( $id, $reassign )"),
    ] {
        let body = format!("\treturn \\SpeedySpec\\WpUsers\\Native\\{name}{args};\n}}");
        if !admin.contains(&body) {
            eprintln!(
                "FAIL: the prepared admin user.php's {name}() is not one line over its native"
            );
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
    // WP_User_Query's file is a stub, and none of the eleven query and count functions is left in user.php, in this
    // copy or one an earlier preparation stripped of phase 3's list only.
    let query_file = std::fs::read_to_string(root.join(speedyspec_wp_users_php::USER_QUERY_FILE))
        .expect("the class file");
    if query_file != speedyspec_wp_users_php::USER_QUERY_STUB {
        eprintln!("FAIL: class-wp-user-query.php is not the stub");
        failures += 1;
    }
    let query_functions = [
        "get_users",
        "count_users",
        "get_user_count",
        "wp_maybe_update_user_counts",
        "wp_update_user_counts",
        "wp_schedule_update_user_counts",
        "wp_is_large_user_count",
        "wp_get_users_with_no_role",
        "count_user_posts",
        "count_many_users_posts",
    ];
    let user_file = std::fs::read_to_string(root.join("wp-includes/user.php")).expect("user.php");
    for name in query_functions {
        if user_file.contains(&format!("\nfunction {name}(")) {
            eprintln!("FAIL: {name}() is still in the prepared user.php");
            failures += 1;
        }
    }
    // Prepared first, so user.php is the copy's own file and the write below never reaches the release through a link.
    let older = release.with_file_name("wordpress-users-release-test-phase-3");
    let _ = std::fs::remove_dir_all(&older);
    prepare_release(&release, &older).expect("prepares");
    let original = std::fs::read_to_string(release.join("wp-includes/user.php"))
        .expect("the release's user.php");
    let phase3: Vec<&str> = speedyspec_wp_users_php::USER_FUNCTIONS[0]
        .1
        .iter()
        .copied()
        .filter(|n| !query_functions.contains(n))
        .collect();
    let stripped =
        speedyspec_wp_users_php::strip_functions(&original, "user.php", &phase3).expect("strips");
    let target = older.join("wp-includes/user.php");
    assert!(
        !target
            .symlink_metadata()
            .expect("user.php")
            .file_type()
            .is_symlink(),
        "user.php is the copy's own"
    );
    std::fs::write(&target, stripped).expect("writes the older copy");
    let again = prepare_release(&release, &older).expect("prepares the older copy");
    let user_file = std::fs::read_to_string(again.join("wp-includes/user.php")).expect("user.php");
    for name in query_functions {
        if user_file.contains(&format!("\nfunction {name}(")) {
            eprintln!("FAIL: {name}() is left in an older preparation's user.php");
            failures += 1;
        }
    }
    // A copy phase 4's preparation stripped (user.php without phase 4's list only) loses the writes too.
    let older = release.with_file_name("wordpress-users-release-test-phase-4");
    let _ = std::fs::remove_dir_all(&older);
    prepare_release(&release, &older).expect("prepares");
    let phase4: Vec<&str> = speedyspec_wp_users_php::USER_FUNCTIONS[0]
        .1
        .iter()
        .copied()
        .filter(|n| !WRITE_FUNCTIONS.contains(n))
        .collect();
    let stripped =
        speedyspec_wp_users_php::strip_functions(&original, "user.php", &phase4).expect("strips");
    std::fs::write(older.join("wp-includes/user.php"), stripped).expect("writes the older copy");
    let again = prepare_release(&release, &older).expect("prepares the older copy");
    let user_file = std::fs::read_to_string(again.join("wp-includes/user.php")).expect("user.php");
    for name in WRITE_FUNCTIONS {
        if user_file.contains(&format!("\nfunction {name}(")) {
            eprintln!("FAIL: {name}() is left in an older preparation's user.php");
            failures += 1;
        }
    }
    // Phase 7: user.php's sign-in and session functions, the two cookie constant functions and the session token
    // classes are the area's; pluggable.php keeps its guarded sign-in and cookie functions, which the area declares
    // first.
    let mut pinned: Vec<(&str, &str)> = AUTH_USER_FUNCTIONS
        .iter()
        .map(|name| ("wp-includes/user.php", *name))
        .collect();
    pinned.push(("wp-includes/default-constants.php", "wp_cookie_constants"));
    pinned.push((
        "wp-includes/ms-default-constants.php",
        "ms_cookie_constants",
    ));
    for (file, name) in &pinned {
        let listed = USER_FUNCTIONS
            .iter()
            .any(|(f, names)| f == file && names.contains(name));
        let text = std::fs::read_to_string(root.join(file)).expect("a release file");
        if !listed || text.contains(&format!("\nfunction {name}(")) {
            eprintln!("FAIL: {name}() is not stripped from the prepared {file}");
            failures += 1;
        }
    }
    let defaults = std::fs::read_to_string(root.join("wp-includes/default-constants.php"))
        .expect("default-constants.php");
    if !defaults.contains("\nfunction wp_plugin_directory_constants(") {
        eprintln!("FAIL: the prepared default-constants.php lost wp_plugin_directory_constants()");
        failures += 1;
    }
    for file in SESSION_CLASS_FILES {
        let text = std::fs::read_to_string(root.join(file)).expect("a session class file");
        if text != SESSION_CLASS_STUB || text.contains("class WP_") {
            eprintln!("FAIL: {file} is not the stub");
            failures += 1;
        }
    }
    for kept in AUTH_PLUGGABLES {
        if !pluggable.contains(&format!("if ( ! function_exists( '{kept}' ) ) :")) {
            eprintln!("FAIL: pluggable.php lost its guarded {kept}()");
            failures += 1;
        }
    }
    if failures > 0 {
        std::process::exit(1);
    }
    println!("ok: prepared_release_declares_nothing_twice");
}

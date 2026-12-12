//! The prepared release declares none of what the area declares: `functions.php`, `plugin.php` and the admin's
//! `plugin.php` and `file.php` have no ported function left, every other function of theirs stays, all still compile,
//! and preparing after speedyspec-admin-php's strip keeps its work.

use std::path::Path;

use speedyspec_wp_plugins_php::{PORTED_FUNCTIONS, prepare_release};

fn lint(file: &Path) -> bool {
    let php = std::env::var("PHP").unwrap_or_else(|_| "php".into());
    match std::process::Command::new(php).arg("-l").arg(file).output() {
        Ok(out) => out.status.success(),
        // Without a PHP binary the lint is skipped.
        Err(_) => true,
    }
}

fn main() {
    let release =
        speedyspec_compat::wordpress_release(&speedyspec_compat::area_wordpress("plugin-headers"))
            .expect("the pinned release");
    let out = release.with_file_name("wordpress-plugins-release-test");
    std::fs::remove_dir_all(&out).ok();
    speedyspec_admin_php::prepare_release(&release, &out).expect("the admin prepares");
    let root = prepare_release(&release, &out).expect("prepares");
    // Preparing the same copy again (another area's chain) changes nothing.
    prepare_release(&release, &out).expect("prepares again");
    let mut failures = 0;
    for (file, names) in PORTED_FUNCTIONS {
        let text = std::fs::read_to_string(root.join(file)).expect("the prepared file");
        for name in *names {
            if text.contains(&format!("\nfunction {name}(")) {
                eprintln!("FAIL: {name}() is still in the prepared {file}");
                failures += 1;
            }
        }
        if !lint(&root.join(file)) {
            eprintln!("FAIL: the prepared {file} does not compile");
            failures += 1;
        }
    }
    let kept = [
        ("wp-includes/functions.php", "function wp_scheduled_delete("),
        ("wp-includes/functions.php", "function __return_true("),
        ("wp-includes/plugin.php", "function plugin_dir_url("),
        ("wp-includes/plugin.php", "function _wp_call_all_hook("),
        ("wp-includes/plugin.php", "function add_filter("),
        ("wp-admin/includes/plugin.php", "function delete_plugins("),
        (
            "wp-admin/includes/plugin.php",
            "function is_uninstallable_plugin(",
        ),
        ("wp-admin/includes/file.php", "function list_files("),
    ];
    for (file, function) in kept {
        let text = std::fs::read_to_string(root.join(file)).expect("the prepared file");
        if !text.contains(function) {
            eprintln!("FAIL: the prepared {file} lost {function}");
            failures += 1;
        }
    }
    let admin = std::fs::read_to_string(root.join("wp-admin/includes/plugin.php"))
        .expect("admin plugin.php");
    if admin.contains("\nfunction add_menu_page(") {
        eprintln!("FAIL: the admin's strip of wp-admin/includes/plugin.php was lost");
        failures += 1;
    }
    if failures > 0 {
        std::process::exit(1);
    }
    println!("ok: prepared_release_declares_nothing_twice");
}

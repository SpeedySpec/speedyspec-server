//! A WordPress release prepared for the native users area: its `capabilities.php`, `user.php` and `ms-functions.php`
//! without the functions this area declares (which would otherwise be declared twice), `class-wp-roles.php`,
//! `class-wp-role.php` and `class-wp-user.php` replaced by files that declare nothing (the area declares the classes,
//! and wp-settings.php still requires the files), every other file the release's own. pluggable.php keeps
//! `get_userdata()`, `get_user_by()` and `cache_users()`: it declares them only when they aren't declared, and the
//! area declares them first.
//!
//! [`prepare_release`] strips the copy's own text, so it keeps whatever another area already wrote in the same copy,
//! and the areas' preparations chain.

use std::path::{Path, PathBuf};

use speedyspec_compat::ReleaseMirror;

/// The `capabilities.php` functions the native area declares (WordPress 7.2-RC2). `user_can()`,
/// `current_user_can()`, `author_can()` and their site variants stay WordPress's until the users port's later phases.
pub const PORTED_FUNCTIONS: &[&str] = &[
    "map_meta_cap",
    "wp_roles",
    "get_role",
    "add_role",
    "remove_role",
    "get_super_admins",
    "is_super_admin",
    "grant_super_admin",
    "revoke_super_admin",
    "wp_maybe_grant_install_languages_cap",
    "wp_maybe_grant_resume_extensions_caps",
    "wp_maybe_grant_site_health_caps",
];

/// The release file whose functions the area declares.
pub const CAPABILITIES_FILE: &str = "wp-includes/capabilities.php";

/// The release files that declare `WP_Roles` and `WP_Role`.
pub const ROLE_CLASS_FILES: [&str; 2] = [
    "wp-includes/class-wp-roles.php",
    "wp-includes/class-wp-role.php",
];

/// What the prepared release holds at each of [`ROLE_CLASS_FILES`].
pub const ROLE_CLASS_STUB: &str = "<?php\n\
// WP_Roles and WP_Role are declared by SpeedySpec's native users area (speedyspec-wp-users-php's roles.php) at the\n\
// start of every request, so this file declares nothing.\n";

/// The user read functions the area declares, per release file (WordPress 7.2-RC2). Each file is stripped while its
/// first listed function is still in it.
pub const USER_FUNCTIONS: &[(&str, &[&str])] = &[
    (
        "wp-includes/user.php",
        &[
            "get_user_option",
            "update_user_option",
            "delete_user_option",
            "get_user",
            "get_blogs_of_user",
            "is_user_member_of_blog",
            "add_user_meta",
            "delete_user_meta",
            "get_user_meta",
            "update_user_meta",
            "sanitize_user_field",
            "update_user_caches",
            "clean_user_cache",
            "wp_cache_set_users_last_changed",
            "wp_get_user_contact_methods",
            "_wp_get_user_contactmethods",
            "wp_get_password_hint",
        ],
    ),
    (
        CAPABILITIES_FILE,
        &["user_can", "author_can", "user_can_for_site"],
    ),
    (
        "wp-includes/ms-functions.php",
        &[
            "add_user_to_blog",
            "remove_user_from_blog",
            "is_user_spammy",
        ],
    ),
];

/// The release file that declares `WP_User`.
pub const USER_CLASS_FILE: &str = "wp-includes/class-wp-user.php";

/// What the prepared release holds at [`USER_CLASS_FILE`].
pub const USER_CLASS_STUB: &str = "<?php\n\
// WP_User is declared by SpeedySpec's native users area (speedyspec-wp-users-php's user.php) at the start of every\n\
// request, so this file declares nothing.\n";

/// `capabilities.php`'s text without the ported functions, each with its docblock. A function is a line
/// `function <name>(` at the start of a line through the next line that is `}` alone, as WordPress formats them.
pub fn strip_ported(source: &str) -> Result<String, String> {
    strip_functions(source, "capabilities.php", PORTED_FUNCTIONS)
}

/// `source` (the release file `file`) without the functions `names`, each with its docblock, as [`strip_ported`].
pub fn strip_functions(source: &str, file: &str, names: &[&str]) -> Result<String, String> {
    let lines: Vec<&str> = source.split_inclusive('\n').collect();
    let mut keep = vec![true; lines.len()];
    for name in names {
        let start = lines
            .iter()
            .position(|l| l.starts_with(&format!("function {name}(")))
            .ok_or_else(|| format!("{file} has no function {name}()"))?;
        let end = (start..lines.len())
            .find(|&i| lines[i].trim_end() == "}")
            .ok_or_else(|| format!("{file}'s {name}() has no end"))?;
        let mut first = start;
        if first > 0 && lines[first - 1].trim_end() == " */" {
            while first > 0 && !lines[first - 1].starts_with("/**") {
                first -= 1;
            }
            first = first.saturating_sub(1);
        }
        keep[first..=end].iter_mut().for_each(|k| *k = false);
    }
    Ok(lines
        .iter()
        .zip(keep)
        .filter(|(_, k)| *k)
        .map(|(l, _)| *l)
        .collect())
}

/// Prepares `release` (a `wordpress/` root) in `out`: [`CAPABILITIES_FILE`] stripped of [`PORTED_FUNCTIONS`], each
/// file of [`USER_FUNCTIONS`] stripped of its functions, each of [`ROLE_CLASS_FILES`] written as [`ROLE_CLASS_STUB`]
/// and [`USER_CLASS_FILE`] as [`USER_CLASS_STUB`]. Returns `out`.
pub fn prepare_release(release: &Path, out: &Path) -> Result<PathBuf, String> {
    let mirror = ReleaseMirror::new(release, out)?;
    // The copy's own text: what another area (or an earlier call) already wrote there, else the release's.
    let current = |file: &str| {
        let path = out.join(file);
        std::fs::read_to_string(&path).map_err(|e| format!("{}: {e}", path.display()))
    };
    let source = current(CAPABILITIES_FILE)?;
    // A copy already prepared has nothing left to strip.
    if source.contains("\nfunction map_meta_cap(") {
        mirror.write(CAPABILITIES_FILE, &strip_ported(&source)?)?;
    }
    for (file, names) in USER_FUNCTIONS {
        let source = current(file)?;
        if source.contains(&format!("\nfunction {}(", names[0])) {
            mirror.write(file, &strip_functions(&source, file, names)?)?;
        }
    }
    for file in ROLE_CLASS_FILES {
        mirror.write(file, ROLE_CLASS_STUB)?;
    }
    mirror.write(USER_CLASS_FILE, USER_CLASS_STUB)?;
    Ok(out.to_path_buf())
}

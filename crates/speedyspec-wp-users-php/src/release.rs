//! A WordPress release prepared for the native users area: its `capabilities.php` and `user.php` without the functions
//! this area declares (which would otherwise be declared twice), `ms-functions.php` with its user functions' bodies
//! one line over their natives (so they exist only where WordPress loads that file: on multisite), `class-wp-roles.php`,
//! `class-wp-role.php` and `class-wp-user.php` replaced by files that declare nothing (the area declares the classes,
//! and wp-settings.php still requires the files), every other file the release's own. pluggable.php keeps
//! `get_userdata()`, `get_user_by()`, `cache_users()`, `wp_set_current_user()`, `wp_get_current_user()` and
//! `is_user_logged_in()`: it declares them only when they aren't declared, and the area declares them first.
//!
//! [`prepare_release`] strips the copy's own text, so it keeps whatever another area already wrote in the same copy,
//! and the areas' preparations chain.

use std::path::{Path, PathBuf};

use speedyspec_compat::ReleaseMirror;

/// The role, capability mapping and super-admin functions of `capabilities.php` the native area declares (WordPress
/// 7.2-RC2). The user checks are in [`USER_FUNCTIONS`].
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

/// The user functions the area declares, per release file (WordPress 7.2-RC2): the reads, the user checks and the
/// current user. Each listed function still in a file is stripped, whatever an earlier preparation left.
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
            "get_current_user_id",
            "setup_userdata",
            "_wp_get_current_user",
            "count_user_posts",
            "count_many_users_posts",
            "get_users",
            "count_users",
            "get_user_count",
            "wp_maybe_update_user_counts",
            "wp_update_user_counts",
            "wp_schedule_update_user_counts",
            "wp_is_large_user_count",
            "wp_get_users_with_no_role",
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
        ],
    ),
    (
        "wp-includes/default-constants.php",
        &["wp_cookie_constants"],
    ),
    (
        "wp-includes/ms-default-constants.php",
        &["ms_cookie_constants"],
    ),
    (
        CAPABILITIES_FILE,
        &[
            "user_can",
            "author_can",
            "user_can_for_site",
            "current_user_can",
            "current_user_can_for_site",
        ],
    ),
];

/// The release file of the multisite user functions. WordPress loads it only `if ( is_multisite() )`
/// (wp-settings.php L505).
pub const MULTISITE_FILE: &str = "wp-includes/ms-functions.php";

/// [`MULTISITE_FILE`]'s user functions (WordPress 7.2-RC2) and the arguments each passes on. Each keeps its docblock
/// and signature, and its body becomes one line over its native ([`native_bodies`]), so on a single site none of
/// them is declared, as in WordPress.
pub const MULTISITE_FUNCTIONS: &[(&str, &str)] = &[
    ("add_user_to_blog", "$blog_id, $user_id, $role"),
    ("remove_user_from_blog", "$user_id, $blog_id, $reassign"),
    ("is_user_spammy", "$user"),
];

/// The admin file of `wp_delete_user()` and `get_editable_roles()`, which WordPress loads only in the admin.
pub const ADMIN_USER_FILE: &str = "wp-admin/includes/user.php";

/// [`ADMIN_USER_FILE`]'s user write functions (WordPress 7.2-RC2) and the arguments each passes on. Each keeps its
/// docblock and signature, and its body becomes one line over its native ([`native_bodies`]), so they exist only
/// where WordPress loads that file.
pub const ADMIN_USER_FUNCTIONS: &[(&str, &str)] = &[
    ("get_editable_roles", ""),
    ("wp_delete_user", "$id, $reassign"),
];

/// The release file that declares `WP_User`.
pub const USER_CLASS_FILE: &str = "wp-includes/class-wp-user.php";

/// What the prepared release holds at [`USER_CLASS_FILE`].
pub const USER_CLASS_STUB: &str = "<?php\n\
// WP_User is declared by SpeedySpec's native users area (speedyspec-wp-users-php's user.php) at the start of every\n\
// request, so this file declares nothing.\n";

/// `capabilities.php`'s text without the ported functions, each with its docblock. A function is a line
/// `function <name>(` at the start of a line through the next line that is `}` alone, as WordPress formats them.
/// The release files that declare `WP_Session_Tokens` and `WP_User_Meta_Session_Tokens`.
pub const SESSION_CLASS_FILES: [&str; 2] = [
    "wp-includes/class-wp-session-tokens.php",
    "wp-includes/class-wp-user-meta-session-tokens.php",
];

/// What the prepared release holds at each of [`SESSION_CLASS_FILES`].
pub const SESSION_CLASS_STUB: &str = "<?php\n\
// WP_Session_Tokens and WP_User_Meta_Session_Tokens are declared by SpeedySpec's native users area\n\
// (speedyspec-wp-users-php's sessions.php) at the start of every request, so this file declares nothing.\n";

/// The release file that declares `WP_User_Query`.
pub const USER_QUERY_FILE: &str = "wp-includes/class-wp-user-query.php";

/// What the prepared release holds at [`USER_QUERY_FILE`].
pub const USER_QUERY_STUB: &str = "<?php\n\
// WP_User_Query is declared by SpeedySpec's native users area (speedyspec-wp-users-php's user-query.php) at the\n\
// start of every request, so this file declares nothing.\n";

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

/// `source` (the release file `file`) with each of `functions`' bodies replaced by one line that returns its native
/// (`SpeedySpec\WpUsers\Native\<name>( <args> )`); the docblock, the signature and the closing `}` stay. A body
/// already replaced is replaced again with the same line.
pub fn native_bodies(
    source: &str,
    file: &str,
    functions: &[(&str, &str)],
) -> Result<String, String> {
    let mut lines: Vec<String> = source.split_inclusive('\n').map(str::to_owned).collect();
    for (name, args) in functions {
        let start = lines
            .iter()
            .position(|l| l.starts_with(&format!("function {name}(")))
            .ok_or_else(|| format!("{file} has no function {name}()"))?;
        let end = (start..lines.len())
            .find(|&i| lines[i].trim_end() == "}")
            .ok_or_else(|| format!("{file}'s {name}() has no end"))?;
        let call = if args.is_empty() {
            format!("{name}()")
        } else {
            format!("{name}( {args} )")
        };
        lines.splice(
            start + 1..end,
            [format!("\treturn \\SpeedySpec\\WpUsers\\Native\\{call};\n")],
        );
    }
    Ok(lines.concat())
}

/// Prepares `release` (a `wordpress/` root) in `out`: [`CAPABILITIES_FILE`] stripped of [`PORTED_FUNCTIONS`], each
/// file of [`USER_FUNCTIONS`] stripped of its functions, [`MULTISITE_FILE`]'s [`MULTISITE_FUNCTIONS`] given native
/// bodies, [`ADMIN_USER_FILE`]'s [`ADMIN_USER_FUNCTIONS`] too, each of [`ROLE_CLASS_FILES`] written as [`ROLE_CLASS_STUB`]
/// [`USER_CLASS_FILE`] as [`USER_CLASS_STUB`], and each of [`SESSION_CLASS_FILES`] as [`SESSION_CLASS_STUB`]. Returns
/// `out`.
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
        // Each listed function still there: a copy an earlier preparation stripped keeps none of the later ones.
        let present: Vec<&str> = names
            .iter()
            .copied()
            .filter(|name| source.contains(&format!("\nfunction {name}(")))
            .collect();
        if !present.is_empty() {
            mirror.write(file, &strip_functions(&source, file, &present)?)?;
        }
    }
    let mut multisite = current(MULTISITE_FILE)?;
    // A copy an earlier version of this preparation stripped of the functions starts again from the release's text.
    if !multisite.contains(&format!("\nfunction {}(", MULTISITE_FUNCTIONS[0].0)) {
        let path = release.join(MULTISITE_FILE);
        multisite =
            std::fs::read_to_string(&path).map_err(|e| format!("{}: {e}", path.display()))?;
    }
    mirror.write(
        MULTISITE_FILE,
        &native_bodies(&multisite, MULTISITE_FILE, MULTISITE_FUNCTIONS)?,
    )?;
    let admin = current(ADMIN_USER_FILE)?;
    mirror.write(
        ADMIN_USER_FILE,
        &native_bodies(&admin, ADMIN_USER_FILE, ADMIN_USER_FUNCTIONS)?,
    )?;
    for file in ROLE_CLASS_FILES {
        mirror.write(file, ROLE_CLASS_STUB)?;
    }
    mirror.write(USER_CLASS_FILE, USER_CLASS_STUB)?;
    mirror.write(USER_QUERY_FILE, USER_QUERY_STUB)?;
    for file in SESSION_CLASS_FILES {
        mirror.write(file, SESSION_CLASS_STUB)?;
    }
    Ok(out.to_path_buf())
}

//! A WordPress release prepared for the native roles and capability mapping: its `capabilities.php` without the
//! functions this area declares (which would otherwise be declared twice), `class-wp-roles.php` and
//! `class-wp-role.php` replaced by files that declare nothing (the area declares both classes, and wp-settings.php
//! still requires the files), every other file the release's own.
//!
//! [`prepare_release`] keeps whatever another area already wrote in the same copy, so the areas' preparations chain.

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

/// `capabilities.php`'s text without the ported functions, each with its docblock. A function is a line
/// `function <name>(` at the start of a line through the next line that is `}` alone, as WordPress formats them.
pub fn strip_ported(source: &str) -> Result<String, String> {
    let lines: Vec<&str> = source.split_inclusive('\n').collect();
    let mut keep = vec![true; lines.len()];
    for name in PORTED_FUNCTIONS {
        let start = lines
            .iter()
            .position(|l| l.starts_with(&format!("function {name}(")))
            .ok_or_else(|| format!("capabilities.php has no function {name}()"))?;
        let end = (start..lines.len())
            .find(|&i| lines[i].trim_end() == "}")
            .ok_or_else(|| format!("capabilities.php's {name}() has no end"))?;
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

/// Prepares `release` (a `wordpress/` root) in `out`: [`CAPABILITIES_FILE`] stripped of [`PORTED_FUNCTIONS`] and
/// each of [`ROLE_CLASS_FILES`] written as [`ROLE_CLASS_STUB`]. Returns `out`.
pub fn prepare_release(release: &Path, out: &Path) -> Result<PathBuf, String> {
    let mirror = ReleaseMirror::new(release, out)?;
    let source = mirror.read(CAPABILITIES_FILE)?;
    // A copy another call already prepared has nothing left to strip.
    if source.contains("function map_meta_cap(") {
        mirror.write(CAPABILITIES_FILE, &strip_ported(&source)?)?;
    }
    for file in ROLE_CLASS_FILES {
        mirror.write(file, ROLE_CLASS_STUB)?;
    }
    Ok(out.to_path_buf())
}

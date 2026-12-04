//! A WordPress release prepared for the native admin menu and settings functions: `wp-admin/includes/plugin.php`
//! written without the menu functions this area declares, and the admin's `template.php`, `plugin.php` and
//! `options.php` without the settings functions `speedyspec-wp-settings-php` declares, which would otherwise be
//! declared twice (a plugin's `require_once ABSPATH . 'wp-admin/includes/template.php'` a fatal error).

use std::path::{Path, PathBuf};

use speedyspec_compat::ReleaseMirror;

/// The `plugin.php` functions the native area declares.
pub const PORTED_FUNCTIONS: &[&str] = &[
    "add_menu_page",
    "add_submenu_page",
    "add_management_page",
    "add_options_page",
    "add_theme_page",
    "add_plugins_page",
    "add_users_page",
    "add_dashboard_page",
    "add_posts_page",
    "add_media_page",
    "add_links_page",
    "add_pages_page",
    "add_comments_page",
    "remove_menu_page",
    "remove_submenu_page",
    "menu_page_url",
    "get_admin_page_parent",
    "get_plugin_page_hook",
    "get_plugin_page_hookname",
];

/// The class file the area declares natively, as WordPress's `wp-settings.php` requires it.
pub const PAGE_REDIRECT_CLASS_FILE: &str = "wp-includes/admin/class-wp-admin-page-redirect.php";

/// What the prepared release holds in place of that file: `wp-settings.php` still requires it, and declaring
/// `WP_Admin_Page_Redirect` again would be a fatal redeclaration of the native class.
const PAGE_REDIRECT_CLASS_STUB: &str =
    "<?php\n// WP_Admin_Page_Redirect is declared natively by speedyspec-admin-php.\n";

/// The settings API functions `speedyspec-wp-settings-php` declares natively, by the file of WordPress's admin that
/// declares them (`wp-admin/includes/`, or `wp-includes/admin/` where newer WordPress moved them).
pub const SETTINGS_FUNCTIONS: &[(&str, &[&str])] = &[
    (
        "template.php",
        &[
            "add_settings_section",
            "add_settings_field",
            "do_settings_sections",
            "do_settings_fields",
            "add_settings_error",
            "get_settings_errors",
            "settings_errors",
        ],
    ),
    (
        "plugin.php",
        &[
            "option_update_filter",
            "add_allowed_options",
            "settings_fields",
        ],
    ),
    ("options.php", &["wp_get_allowed_options"]),
];

/// The directories a release's admin function files are in: where WordPress keeps them, then where older releases
/// keep them (newer releases leave a file there that only requires the other).
const ADMIN_DIRS: &[&str] = &["wp-includes/admin", "wp-admin/includes"];

/// The lines of function `name` in `lines`, from its docblock through the next line that is `}` alone, as WordPress
/// formats its functions; `None` when the file has no such function (or it never ends).
fn function_lines(lines: &[&str], name: &str) -> Option<(usize, usize)> {
    let start = lines
        .iter()
        .position(|l| l.starts_with(&format!("function {name}(")))?;
    let end = (start..lines.len()).find(|&i| lines[i].trim_end() == "}")?;
    let mut first = start;
    if first > 0 && lines[first - 1].trim_end() == " */" {
        while first > 0 && !lines[first - 1].starts_with("/**") {
            first -= 1;
        }
        first = first.saturating_sub(1);
    }
    Some((first, end))
}

fn kept(lines: &[&str], keep: &[bool]) -> String {
    lines
        .iter()
        .zip(keep)
        .filter(|(_, k)| **k)
        .map(|(l, _)| *l)
        .collect()
}

/// `plugin.php`'s text without the ported functions, each with its docblock. A function is a line
/// `function <name>(` at the start of a line through the next line that is `}` alone, as WordPress formats them.
pub fn strip_ported(source: &str) -> Result<String, String> {
    let lines: Vec<&str> = source.split_inclusive('\n').collect();
    let mut keep = vec![true; lines.len()];
    for name in PORTED_FUNCTIONS {
        if !lines
            .iter()
            .any(|l| l.starts_with(&format!("function {name}(")))
        {
            return Err(format!("plugin.php has no function {name}()"));
        }
        let (first, end) = function_lines(&lines, name)
            .ok_or_else(|| format!("plugin.php's {name}() has no end"))?;
        keep[first..=end].iter_mut().for_each(|k| *k = false);
    }
    Ok(kept(&lines, &keep))
}

/// `source` without those of `names` it declares, each with its docblock: a file may declare some of the settings
/// functions or none (an older release has no `wp_get_allowed_options()`, a newer one's `wp-admin/includes/` files
/// only require `wp-includes/admin/`'s).
pub fn strip_settings(source: &str, names: &[&str]) -> String {
    let lines: Vec<&str> = source.split_inclusive('\n').collect();
    let mut keep = vec![true; lines.len()];
    for name in names {
        if let Some((first, end)) = function_lines(&lines, name) {
            keep[first..=end].iter_mut().for_each(|k| *k = false);
        }
    }
    kept(&lines, &keep)
}

/// Prepares `release` (a `wordpress/` root) in `out`, with `wp-admin/includes/plugin.php` replaced by a copy without
/// the ported functions, the admin's `template.php`, `plugin.php` and `options.php` (in either directory) without the
/// settings functions and, when the release has it, the PHP class file of the natively declared
/// `WP_Admin_Page_Redirect` emptied. Returns `out`.
pub fn prepare_release(release: &Path, out: &Path) -> Result<PathBuf, String> {
    let mirror = ReleaseMirror::new(release, out)?;
    let plugin = "wp-admin/includes/plugin.php";
    let mut written = vec![(plugin.to_owned(), strip_ported(&mirror.read(plugin)?)?)];
    for (file, names) in SETTINGS_FUNCTIONS {
        for dir in ADMIN_DIRS {
            let path = format!("{dir}/{file}");
            if let Some((_, text)) = written.iter_mut().find(|(p, _)| *p == path) {
                *text = strip_settings(text, names);
            } else if release.join(&path).is_file() {
                let text = mirror.read(&path)?;
                let stripped = strip_settings(&text, names);
                if stripped != text {
                    written.push((path, stripped));
                }
            }
        }
    }
    for (path, text) in &written {
        mirror.write(path, text)?;
    }
    if release.join(PAGE_REDIRECT_CLASS_FILE).is_file() {
        mirror.write(PAGE_REDIRECT_CLASS_FILE, PAGE_REDIRECT_CLASS_STUB)?;
    }
    Ok(out.to_path_buf())
}

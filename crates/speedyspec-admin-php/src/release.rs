//! A WordPress release prepared for the native admin menu functions: `wp-admin/includes/plugin.php` written without
//! the functions this area declares, which would otherwise be declared twice.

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

/// `plugin.php`'s text without the ported functions, each with its docblock. A function is a line
/// `function <name>(` at the start of a line through the next line that is `}` alone, as WordPress formats them.
pub fn strip_ported(source: &str) -> Result<String, String> {
    let lines: Vec<&str> = source.split_inclusive('\n').collect();
    let mut keep = vec![true; lines.len()];
    for name in PORTED_FUNCTIONS {
        let start = lines
            .iter()
            .position(|l| l.starts_with(&format!("function {name}(")))
            .ok_or_else(|| format!("plugin.php has no function {name}()"))?;
        let end = (start..lines.len())
            .find(|&i| lines[i].trim_end() == "}")
            .ok_or_else(|| format!("plugin.php's {name}() has no end"))?;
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

/// Prepares `release` (a `wordpress/` root) in `out`, with `wp-admin/includes/plugin.php` replaced by a copy without
/// the ported functions and, when the release has it, the PHP class file of the natively declared
/// `WP_Admin_Page_Redirect` emptied. Returns `out`.
pub fn prepare_release(release: &Path, out: &Path) -> Result<PathBuf, String> {
    let mirror = ReleaseMirror::new(release, out)?;
    let plugin = "wp-admin/includes/plugin.php";
    mirror.write(plugin, &strip_ported(&mirror.read(plugin)?)?)?;
    if release.join(PAGE_REDIRECT_CLASS_FILE).is_file() {
        mirror.write(PAGE_REDIRECT_CLASS_FILE, PAGE_REDIRECT_CLASS_STUB)?;
    }
    Ok(out.to_path_buf())
}

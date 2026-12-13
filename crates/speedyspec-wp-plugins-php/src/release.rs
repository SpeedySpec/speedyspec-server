//! A WordPress release prepared for WordPress's own test suites over the native plugin functions:
//! `wp-includes/functions.php`, `wp-includes/plugin.php`, `wp-admin/includes/plugin.php` and
//! `wp-admin/includes/file.php` without the functions this area declares (which would otherwise be declared twice),
//! every other file the release's own.
//!
//! [`prepare_release`] strips the copy already in the output folder, so whatever another area wrote there stays and
//! the areas' preparations chain (speedyspec-admin-php's strip of the menu and settings functions from
//! `wp-admin/includes/plugin.php` first, then this one). Workers do not use it: they serve the release unmodified and
//! drop natively declared functions as files compile.

use std::path::{Path, PathBuf};

use speedyspec_compat::ReleaseMirror;

/// The release file that declares `get_file_data()` and `_cleanup_header_comment()`.
pub const FUNCTIONS_FILE: &str = "wp-includes/functions.php";

/// The release file that declares the plugin path and hook functions.
pub const PLUGIN_FILE: &str = "wp-includes/plugin.php";

/// The admin file that declares the plugin reads.
pub const ADMIN_PLUGIN_FILE: &str = "wp-admin/includes/plugin.php";

/// The admin file that declares `wp_get_plugin_file_editable_extensions()`.
pub const ADMIN_FILE_FILE: &str = "wp-admin/includes/file.php";

/// The functions the native area declares (WordPress 7.2-RC2), by the file that declares them.
pub const PORTED_FUNCTIONS: &[(&str, &[&str])] = &[
    (
        FUNCTIONS_FILE,
        &["_cleanup_header_comment", "get_file_data"],
    ),
    (
        PLUGIN_FILE,
        &[
            "plugin_basename",
            "wp_register_plugin_realpath",
            "plugin_dir_path",
            "register_activation_hook",
            "register_deactivation_hook",
            "register_uninstall_hook",
        ],
    ),
    (
        ADMIN_PLUGIN_FILE,
        &[
            "get_plugin_data",
            "_get_plugin_data_markup_translate",
            "get_plugin_files",
            "get_plugins",
            "get_mu_plugins",
            "_sort_uname_callback",
            "get_dropins",
            "_get_dropins",
            "is_plugin_active",
            "is_plugin_inactive",
            "is_plugin_active_for_network",
            "is_network_only_plugin",
            "validate_plugin",
            "validate_plugin_requirements",
            "wp_clean_plugins_cache",
            "is_plugin_paused",
            "wp_get_plugin_error",
            "activate_plugin",
            "deactivate_plugins",
            "activate_plugins",
            "validate_active_plugins",
            "plugin_sandbox_scrape",
            "resume_plugin",
        ],
    ),
    (ADMIN_FILE_FILE, &["wp_get_plugin_file_editable_extensions"]),
];

/// The lines of function `name`: from its docblock through the next line that is `}` alone, as WordPress formats
/// its functions.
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

/// `source` without the functions `names`, each with its docblock. Every name must be declared in it.
pub fn strip_ported(file: &str, source: &str, names: &[&str]) -> Result<String, String> {
    let lines: Vec<&str> = source.split_inclusive('\n').collect();
    let mut keep = vec![true; lines.len()];
    for name in names {
        let (first, end) = function_lines(&lines, name)
            .ok_or_else(|| format!("{file} has no function {name}() (or it never ends)"))?;
        keep[first..=end].iter_mut().for_each(|k| *k = false);
    }
    Ok(lines
        .iter()
        .zip(keep)
        .filter(|(_, k)| *k)
        .map(|(l, _)| *l)
        .collect())
}

/// Prepares `release` (a `wordpress/` root) in `out`: each file of [`PORTED_FUNCTIONS`] without its functions,
/// stripped from the copy `out` already holds (another area's preparation, or the release's own text through the
/// mirror's link). A copy already prepared (none of a file's functions left) is kept as it is. Returns `out`.
pub fn prepare_release(release: &Path, out: &Path) -> Result<PathBuf, String> {
    let mirror = ReleaseMirror::new(release, out)?;
    for (file, names) in PORTED_FUNCTIONS {
        let at = mirror.root().join(file);
        let source = std::fs::read_to_string(&at).map_err(|e| format!("{}: {e}", at.display()))?;
        let declared = names.iter().any(|name| {
            source
                .lines()
                .any(|l| l.starts_with(&format!("function {name}(")))
        });
        if declared {
            mirror.write(file, &strip_ported(file, &source, names)?)?;
        }
    }
    Ok(out.to_path_buf())
}

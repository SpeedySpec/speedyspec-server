//! A WordPress release prepared for the native taxonomy registry: its `taxonomy.php` without the functions this
//! area declares (which would otherwise be declared twice), `class-wp-taxonomy.php` replaced by a file that
//! declares nothing (the area declares `WP_Taxonomy`, and wp-settings.php still requires the file), every other
//! file the release's own.
//!
//! [`prepare_release`] keeps whatever another area already wrote in the same copy, so the areas' preparations
//! chain, as posts-php's and query-php's do.

use std::path::{Path, PathBuf};

use speedyspec_compat::ReleaseMirror;

/// The `taxonomy.php` functions the native area declares (WordPress 7.2-RC2): the taxonomy registry.
pub const PORTED_FUNCTIONS: &[&str] = &[
    "create_initial_taxonomies",
    "get_taxonomies",
    "get_object_taxonomies",
    "get_taxonomy",
    "taxonomy_exists",
    "is_taxonomy_hierarchical",
    "register_taxonomy",
    "unregister_taxonomy",
    "get_taxonomy_labels",
    "register_taxonomy_for_object_type",
    "unregister_taxonomy_for_object_type",
    "is_taxonomy_viewable",
];

/// The release file whose registry functions the area declares.
pub const TAXONOMY_FILE: &str = "wp-includes/taxonomy.php";

/// The release file that declares `WP_Taxonomy`.
pub const TAXONOMY_CLASS_FILE: &str = "wp-includes/class-wp-taxonomy.php";

/// What the prepared release holds at [`TAXONOMY_CLASS_FILE`].
pub const TAXONOMY_CLASS_STUB: &str = "<?php\n\
// WP_Taxonomy is declared by SpeedySpec's native taxonomy area (speedyspec-wp-taxonomy-php's taxonomy-registry.php)\n\
// at the start of every request, so this file declares nothing.\n";

/// `taxonomy.php`'s text without the ported functions, each with its docblock. A function is a line
/// `function <name>(` at the start of a line through the next line that is `}` alone, as WordPress formats them.
pub fn strip_ported(source: &str) -> Result<String, String> {
    let lines: Vec<&str> = source.split_inclusive('\n').collect();
    let mut keep = vec![true; lines.len()];
    for name in PORTED_FUNCTIONS {
        let start = lines
            .iter()
            .position(|l| l.starts_with(&format!("function {name}(")))
            .ok_or_else(|| format!("taxonomy.php has no function {name}()"))?;
        let end = (start..lines.len())
            .find(|&i| lines[i].trim_end() == "}")
            .ok_or_else(|| format!("taxonomy.php's {name}() has no end"))?;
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

/// Prepares `release` (a `wordpress/` root) in `out`: [`TAXONOMY_FILE`] stripped of [`PORTED_FUNCTIONS`] and
/// [`TAXONOMY_CLASS_FILE`] written as [`TAXONOMY_CLASS_STUB`]. Returns `out`.
pub fn prepare_release(release: &Path, out: &Path) -> Result<PathBuf, String> {
    let mirror = ReleaseMirror::new(release, out)?;
    let source = mirror.read(TAXONOMY_FILE)?;
    // A copy another call already prepared has nothing left to strip.
    if source.contains("function register_taxonomy(") {
        mirror.write(TAXONOMY_FILE, &strip_ported(&source)?)?;
    }
    mirror.write(TAXONOMY_CLASS_FILE, TAXONOMY_CLASS_STUB)?;
    Ok(out.to_path_buf())
}

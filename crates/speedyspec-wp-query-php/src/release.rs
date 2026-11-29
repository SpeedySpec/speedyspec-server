//! A WordPress release prepared for the native query classes: `class-wp-meta-query.php` and
//! `class-wp-date-query.php` replaced by files that declare nothing (the area declares both classes, and
//! wp-settings.php still requires the files), every other file the release's own.

use std::path::{Path, PathBuf};

use speedyspec_compat::ReleaseMirror;

/// The release file that declares `WP_Meta_Query`.
pub const META_QUERY_FILE: &str = "wp-includes/class-wp-meta-query.php";

/// The release file that declares `WP_Date_Query`.
pub const DATE_QUERY_FILE: &str = "wp-includes/class-wp-date-query.php";

/// What the prepared release holds at [`META_QUERY_FILE`].
pub const META_QUERY_STUB: &str = "<?php\n\
// WP_Meta_Query is declared by SpeedySpec's native query area (speedyspec-wp-query-php's query-classes.php) at the\n\
// start of every request, so this file declares nothing.\n";

/// What the prepared release holds at [`DATE_QUERY_FILE`].
pub const DATE_QUERY_STUB: &str = "<?php\n\
// WP_Date_Query is declared by SpeedySpec's native query area (speedyspec-wp-query-php's query-classes.php) at the\n\
// start of every request, so this file declares nothing.\n";

/// Prepares `release` (a `wordpress/` root) in `out`: links to each of its entries, except the two class files,
/// written as [`META_QUERY_STUB`] and [`DATE_QUERY_STUB`]. Reuses a copy already prepared (another area's
/// preparation of the same copy included), rewriting both files when they differ. Returns `out`.
pub fn prepare_release(release: &Path, out: &Path) -> Result<PathBuf, String> {
    let mirror = ReleaseMirror::new(release, out)?;
    mirror.write(META_QUERY_FILE, META_QUERY_STUB)?;
    mirror.write(DATE_QUERY_FILE, DATE_QUERY_STUB)?;
    Ok(out.to_path_buf())
}

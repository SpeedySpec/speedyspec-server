//! A WordPress release prepared for the native HTML API, for tests: every file linked to the release's, and the files
//! that declare the classes the area declares replaced by files that declare nothing. In production the runtime's
//! strip-on-the-fly drops those declarations instead, and the deploy stays stock.

use std::path::{Path, PathBuf};

use speedyspec_compat::ReleaseMirror;

/// The release files whose classes the area declares.
pub const CLASS_FILES: [&str; 8] = [
    "wp-includes/html-api/class-wp-html-span.php",
    "wp-includes/html-api/class-wp-html-text-replacement.php",
    "wp-includes/html-api/class-wp-html-attribute-token.php",
    "wp-includes/html-api/class-wp-html-token.php",
    "wp-includes/html-api/class-wp-html-stack-event.php",
    "wp-includes/html-api/class-wp-html-unsupported-exception.php",
    "wp-includes/html-api/class-wp-html-decoder.php",
    "wp-includes/html-api/class-wp-html-doctype-info.php",
];

const STUB: &str =
    "<?php\n// Declared natively by speedyspec-wp-html-php, so this file declares nothing.\n";

/// Prepares `release` in `out` for the native HTML API. Returns `out`.
pub fn prepare_release(release: &Path, out: &Path) -> Result<PathBuf, String> {
    let mirror = ReleaseMirror::new(release, out)?;
    for file in CLASS_FILES {
        mirror.write(file, STUB)?;
    }
    Ok(out.to_path_buf())
}

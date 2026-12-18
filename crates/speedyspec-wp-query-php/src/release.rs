//! A WordPress release prepared for the native query area: `class-wp-meta-query.php`, `class-wp-date-query.php`,
//! `class-wp-query.php` and `query.php` replaced by files that declare nothing (the area declares the three classes
//! and query.php's functions, and wp-settings.php still requires the files), `post.php` without the `get_posts()`
//! family (decision 1), every other file the release's own.

use std::path::{Path, PathBuf};

use speedyspec_compat::ReleaseMirror;

/// The release file that declares `WP_Meta_Query`.
pub const META_QUERY_FILE: &str = "wp-includes/class-wp-meta-query.php";

/// The release file that declares `WP_Date_Query`.
pub const DATE_QUERY_FILE: &str = "wp-includes/class-wp-date-query.php";

/// The release file that declares `WP_Query`.
pub const QUERY_CLASS_FILE: &str = "wp-includes/class-wp-query.php";

/// The release file that declares query.php's functions.
pub const QUERY_FUNCTIONS_FILE: &str = "wp-includes/query.php";

/// The release file whose `get_posts()` family the area declares.
pub const POST_FILE: &str = "wp-includes/post.php";

/// What the prepared release holds at [`META_QUERY_FILE`].
pub const META_QUERY_STUB: &str = "<?php\n\
// WP_Meta_Query is declared by SpeedySpec's native query area (speedyspec-wp-query-php's query-classes.php) at the\n\
// start of every request, so this file declares nothing.\n";

/// What the prepared release holds at [`DATE_QUERY_FILE`].
pub const DATE_QUERY_STUB: &str = "<?php\n\
// WP_Date_Query is declared by SpeedySpec's native query area (speedyspec-wp-query-php's query-classes.php) at the\n\
// start of every request, so this file declares nothing.\n";

/// What the prepared release holds at [`QUERY_CLASS_FILE`].
pub const QUERY_CLASS_STUB: &str = "<?php\n\
// WP_Query is declared by SpeedySpec's native query area (speedyspec-wp-query-php's wp-query-class.php) at the\n\
// start of every request, so this file declares nothing.\n";

/// What the prepared release holds at [`QUERY_FUNCTIONS_FILE`].
pub const QUERY_FUNCTIONS_STUB: &str = "<?php\n\
// query.php's functions are declared by SpeedySpec's native query area (speedyspec-wp-query-php's\n\
// query-functions.php) at the start of every request, so this file declares nothing.\n";

/// The `post.php` functions the area declares (post-query-functions.php): the `get_posts()` family in the release's
/// order, then the two MIME type helpers.
pub const POST_QUERY_FUNCTIONS: [&str; 6] = [
    "get_children",
    "get_posts",
    "wp_get_recent_posts",
    "get_pages",
    "wp_match_mime_types",
    "wp_post_mime_type_where",
];

/// How many of [`POST_QUERY_FUNCTIONS`] are the `get_posts()` family, the functions the first release stripped.
const GET_POSTS_FAMILY: usize = 4;

/// `post.php`'s text without [`POST_QUERY_FUNCTIONS`], each with its docblock. A function is a line
/// `function <name>(` at the start of a line through the next line that is `}` alone, as WordPress formats them.
/// A text that declares none of them is answered as it is (a copy prepared before), and one an earlier release
/// prepared (none of the `get_posts()` family, the MIME helpers still declared) loses the helpers; any other that
/// declares some of them only is refused.
pub fn strip_post_query_functions(source: &str) -> Result<String, String> {
    let lines: Vec<&str> = source.split_inclusive('\n').collect();
    let starts: Vec<Option<usize>> = POST_QUERY_FUNCTIONS
        .iter()
        .map(|name| {
            lines
                .iter()
                .position(|l| l.starts_with(&format!("function {name}(")))
        })
        .collect();
    if starts.iter().all(Option::is_none) {
        return Ok(source.to_owned());
    }
    // A copy an earlier release prepared declares none of the get_posts() family: the names it kept go now.
    let earlier = starts[..GET_POSTS_FAMILY].iter().all(Option::is_none);
    let mut keep = vec![true; lines.len()];
    for (i, (name, start)) in POST_QUERY_FUNCTIONS.iter().zip(starts).enumerate() {
        if earlier && i < GET_POSTS_FAMILY {
            continue;
        }
        let start = start.ok_or_else(|| format!("post.php has no function {name}()"))?;
        let end = (start..lines.len())
            .find(|&i| lines[i].trim_end() == "}")
            .ok_or_else(|| format!("post.php's {name}() has no end"))?;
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

/// Prepares `release` (a `wordpress/` root) in `out`: links to each of its entries, except the four files the area
/// declares, written as [`META_QUERY_STUB`], [`DATE_QUERY_STUB`], [`QUERY_CLASS_STUB`] and [`QUERY_FUNCTIONS_STUB`],
/// and [`POST_FILE`], written without [`POST_QUERY_FUNCTIONS`] ([`strip_post_query_functions`]). The `post.php`
/// stripped is the one the copy already holds: posts-php's stripped copy when its `prepare_release` ran first
/// (callers prepare posts first), else the release's own. Reuses a copy already prepared (another area's
/// preparation of the same copy included), rewriting the files when they differ. Returns `out`.
pub fn prepare_release(release: &Path, out: &Path) -> Result<PathBuf, String> {
    let mirror = ReleaseMirror::new(release, out)?;
    stub_meta_and_date(&mirror)?;
    mirror.write(QUERY_CLASS_FILE, QUERY_CLASS_STUB)?;
    mirror.write(QUERY_FUNCTIONS_FILE, QUERY_FUNCTIONS_STUB)?;
    let held = out.join(POST_FILE);
    let post = std::fs::read_to_string(&held).map_err(|e| format!("{}: {e}", held.display()))?;
    mirror.write(POST_FILE, &strip_post_query_functions(&post)?)?;
    Ok(out.to_path_buf())
}

/// Checks a prepared copy (`root`, what [`prepare_release`] answered) after every area's preparation has run: its
/// `post.php` declares none of [`POST_QUERY_FUNCTIONS`]. The preparations share one copy and depend on their order:
/// posts-php's `prepare_release` rewrites `post.php` from the release's own text, so running it after this crate's
/// puts the `get_posts()` family back, and every request then dies redeclaring `get_posts()`. Callers prepare posts
/// first and call this last; a copy prepared in the wrong order is refused here, naming the order.
pub fn check_prepared_release(root: &Path) -> Result<(), String> {
    let held = root.join(POST_FILE);
    let post = std::fs::read_to_string(&held).map_err(|e| format!("{}: {e}", held.display()))?;
    let declared: Vec<&str> = POST_QUERY_FUNCTIONS
        .iter()
        .copied()
        .filter(|name| post.contains(&format!("\nfunction {name}(")))
        .collect();
    if declared.is_empty() {
        return Ok(());
    }
    Err(format!(
        "{} declares {} again: prepare posts-php's release before query-php's, whose preparation must run last",
        held.display(),
        declared.join("(), ") + "()"
    ))
}

/// Prepares `release` in `out` as [`prepare_release`] does for the meta and date query classes only: stock
/// WordPress's `class-wp-query.php`, `query.php` and `post.php` stay, for the differential tests that run stock's
/// `WP_Query` beside the natives. Not for a worker.
#[doc(hidden)]
pub fn prepare_stock_release(release: &Path, out: &Path) -> Result<PathBuf, String> {
    stub_meta_and_date(&ReleaseMirror::new(release, out)?)?;
    Ok(out.to_path_buf())
}

/// [`META_QUERY_STUB`] and [`DATE_QUERY_STUB`] written to the copy: the area declares both classes in every worker.
fn stub_meta_and_date(mirror: &ReleaseMirror) -> Result<(), String> {
    mirror.write(META_QUERY_FILE, META_QUERY_STUB)?;
    mirror.write(DATE_QUERY_FILE, DATE_QUERY_STUB)
}

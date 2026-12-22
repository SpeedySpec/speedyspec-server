//! A WordPress release prepared for the native post functions: its `post.php` without the functions this area
//! declares (which would otherwise be declared twice), every other file the release's own.
//!
//! [`prepare_release`] writes only `post.php` and keeps whatever another area already wrote in the same copy, so the
//! areas' preparations chain: a release that runs beside the native meta functions is prepared by
//! `speedyspec_wp_meta_php::prepare_release` and then by this one, into the same directory (the scenario runner's
//! caller does so). The chain is the caller's, not a dependency of this crate: the meta seam's PHP crate is another
//! seam's implementation.

use std::path::{Path, PathBuf};

use speedyspec_compat::ReleaseMirror;

/// The `post.php` functions the native area declares (WordPress 7.2-RC2): every one but the six the query area
/// declares (`get_posts()`, `get_children()`, `get_pages()`, `wp_get_recent_posts()`, `wp_match_mime_types()` and
/// `wp_post_mime_type_where()`, `speedyspec-wp-query-php`'s `POST_QUERY_FUNCTIONS`). They are the post type and post
/// status registries, post reading and the post caches, the meta wrappers, the attachment functions, the term
/// wrappers, post writing with its default callbacks, and the comment, ping and admin menu functions.
pub const PORTED_FUNCTIONS: &[&str] = &[
    "create_initial_post_types",
    "register_post_status",
    "get_post_status_object",
    "get_post_stati",
    "is_post_type_hierarchical",
    "post_type_exists",
    "get_post_type_object",
    "get_post_types",
    "register_post_type",
    "unregister_post_type",
    "get_post_type_capabilities",
    "get_post_type_labels",
    "_get_custom_object_labels",
    "add_post_type_support",
    "remove_post_type_support",
    "get_all_post_type_supports",
    "post_type_supports",
    "get_post_types_by_support",
    "is_post_type_viewable",
    "is_post_status_viewable",
    "get_post",
    "get_post_ancestors",
    "get_post_field",
    "get_post_mime_type",
    "get_post_status",
    "get_post_type",
    "wp_get_post_parent_id",
    "get_page",
    "get_page_by_path",
    "get_page_children",
    "get_page_hierarchy",
    "_page_traverse_name",
    "get_page_uri",
    "get_all_page_ids",
    "_count_posts_cache_key",
    "wp_count_posts",
    "wp_count_attachments",
    "get_available_post_mime_types",
    "get_lastpostdate",
    "get_lastpostmodified",
    "_get_last_post_time",
    "update_post_cache",
    "clean_post_cache",
    "update_post_caches",
    "update_post_parent_caches",
    "update_postmeta_cache",
    "_prime_post_caches",
    "_prime_post_parent_id_caches",
    "wp_cache_set_posts_last_changed",
    "sanitize_post",
    "sanitize_post_field",
    "get_pung",
    "get_to_ping",
    "get_enclosed",
    "is_sticky",
    "set_post_type",
    "wp_insert_post",
    "wp_update_post",
    "wp_transition_post_status",
    "_transition_post_status",
    "_future_post_hook",
    "_publish_post_hook",
    "wp_check_post_hierarchy_for_loops",
    "stick_post",
    "unstick_post",
    "wp_delete_post",
    "_reset_front_page_settings_for_post",
    "_reset_privacy_policy_page_for_post",
    "wp_trash_post",
    "wp_untrash_post",
    "wp_publish_post",
    "check_and_publish_future_post",
    "add_ping",
    "wp_delete_auto_drafts",
    "wp_get_post_categories",
    "wp_get_post_tags",
    "wp_get_post_terms",
    "wp_add_post_tags",
    "wp_set_post_tags",
    "wp_set_post_terms",
    "wp_set_post_categories",
    "_update_term_count_on_transition_post_status",
    "wp_queue_posts_for_term_meta_lazyload",
    "get_extended",
    "get_post_statuses",
    "get_page_statuses",
    "_wp_privacy_statuses",
    "get_post_mime_types",
    "_post_type_meta_capabilities",
    "add_post_meta",
    "delete_post_meta",
    "get_post_meta",
    "update_post_meta",
    "delete_post_meta_by_key",
    "register_post_meta",
    "unregister_post_meta",
    "get_post_custom",
    "get_post_custom_keys",
    "get_post_custom_values",
    "get_private_posts_cap_sql",
    "get_posts_by_author_sql",
    "update_post_author_caches",
    "is_post_publicly_viewable",
    "is_post_embeddable",
    "use_block_editor_for_post",
    "use_block_editor_for_post_type",
    "wp_check_for_changed_slugs",
    "wp_check_for_changed_dates",
    "wp_create_initial_post_meta",
    "wp_untrash_post_set_previous_status",
    "wp_after_insert_post",
    "wp_resolve_post_date",
    "wp_unique_post_slug",
    "wp_add_trashed_suffix_to_post_name_for_trashed_posts",
    "wp_add_trashed_suffix_to_post_name_for_post",
    "get_attached_file",
    "update_attached_file",
    "_wp_relative_upload_path",
    "wp_get_attachment_metadata",
    "wp_update_attachment_metadata",
    "wp_get_attachment_caption",
    "wp_get_edit_root_attachment_id",
    "_wp_delete_edit_root_attachment_id",
    "wp_get_attachment_url",
    "wp_get_attachment_thumb_url",
    "wp_attachment_is",
    "wp_attachment_is_image",
    "wp_get_original_image_path",
    "wp_get_original_image_url",
    "is_local_attachment",
    "wp_mime_type_icon",
    "wp_insert_attachment",
    "wp_delete_attachment",
    "wp_delete_attachment_files",
    "clean_attachment_cache",
    "set_post_thumbnail",
    "delete_post_thumbnail",
    "wp_trash_post_comments",
    "wp_untrash_post_comments",
    "trackback_url_list",
    "_add_post_type_submenus",
];

/// `post.php`'s text without the ported functions, each with its docblock. A function is a line
/// `function <name>(` at the start of a line through the next line that is `}` alone, as WordPress formats them.
pub fn strip_ported(source: &str) -> Result<String, String> {
    let lines: Vec<&str> = source.split_inclusive('\n').collect();
    let mut keep = vec![true; lines.len()];
    for name in PORTED_FUNCTIONS {
        let start = lines
            .iter()
            .position(|l| l.starts_with(&format!("function {name}(")))
            .ok_or_else(|| format!("post.php has no function {name}()"))?;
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

/// The release file of the post format functions; the area declares all of them (post-formats.php).
pub const FORMATS_FILE: &str = "wp-includes/post-formats.php";

/// The functions of [`FORMATS_FILE`] the area declares (WordPress 7.2-RC2): all of them.
pub const FORMAT_FUNCTIONS: &[&str] = &[
    "get_post_format",
    "has_post_format",
    "set_post_format",
    "get_post_format_strings",
    "get_post_format_slugs",
    "get_post_format_string",
    "get_post_format_link",
    "_post_format_request",
    "_post_format_link",
    "_post_format_get_term",
    "_post_format_get_terms",
    "_post_format_wp_get_object_terms",
];

/// What the prepared release holds at [`FORMATS_FILE`].
pub const FORMATS_STUB: &str = "<?php\n\
// The post format functions are declared by SpeedySpec's native posts area (speedyspec-wp-posts-php's\n\
// post-formats.php) at the start of every request, so this file declares nothing.\n";

/// The release file that declares `WP_Post` in WordPress; the area declares the class instead (post-class.php).
pub const CLASS_FILE: &str = "wp-includes/class-wp-post.php";

/// What the prepared release holds at [`CLASS_FILE`].
pub const CLASS_STUB: &str = "<?php\n\
// WP_Post is declared by SpeedySpec's native posts area (speedyspec-wp-posts-php's post-class.php) at the start of\n\
// every request, so this file declares nothing.\n";

/// The release file that declares `WP_Post_Type` in WordPress; the area declares the class instead
/// (post-type-class.php).
pub const POST_TYPE_CLASS_FILE: &str = "wp-includes/class-wp-post-type.php";

/// What the prepared release holds at [`POST_TYPE_CLASS_FILE`].
pub const POST_TYPE_CLASS_STUB: &str = "<?php\n\
// WP_Post_Type is declared by SpeedySpec's native posts area (speedyspec-wp-posts-php's post-type-class.php) at the\n\
// start of every request, so this file declares nothing.\n";

/// Prepares `release` (a `wordpress/` root) in `out`: links to each of its entries, except `wp-includes/post.php`,
/// written without the ported functions, [`CLASS_FILE`], written as [`CLASS_STUB`], [`POST_TYPE_CLASS_FILE`], written
/// as [`POST_TYPE_CLASS_STUB`], and [`FORMATS_FILE`], written as [`FORMATS_STUB`]. Reuses a copy already prepared, keeping the files another area's preparation wrote there
/// (see the module's docs). Returns `out`.
pub fn prepare_release(release: &Path, out: &Path) -> Result<PathBuf, String> {
    let mirror = ReleaseMirror::new(release, out)?;
    let post = "wp-includes/post.php";
    mirror.write(post, &strip_ported(&mirror.read(post)?)?)?;
    mirror.write(CLASS_FILE, CLASS_STUB)?;
    mirror.write(POST_TYPE_CLASS_FILE, POST_TYPE_CLASS_STUB)?;
    mirror.write(FORMATS_FILE, FORMATS_STUB)?;
    Ok(out.to_path_buf())
}

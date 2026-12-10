//! Where a bulk action of a list starts from: the list's URL as the classic screen builds it from its referer
//! (`_wp_admin_posts_bulk_sendback()`, `_wp_admin_media_bulk_location()`).

use speedyspec_operation_contracts::Value;

use crate::php::{absint, integer_key, rawurlencode};
use crate::{ContentHelpers, ScalarQuery};

/// `_wp_admin_posts_message_args()`.
pub const POSTS_MESSAGE_ARGS: &[&str] = &[
    "locked",
    "skipped",
    "updated",
    "deleted",
    "trashed",
    "untrashed",
    "ids",
];

/// `_wp_admin_posts_transient_args()`: the message arguments, the classic nonces and the REST route.
pub const POSTS_TRANSIENT_ARGS: &[&str] = &[
    "locked",
    "skipped",
    "updated",
    "deleted",
    "trashed",
    "untrashed",
    "ids",
    "_wpnonce",
    "_wp_http_referer",
    "rest_route",
];

/// `_wp_admin_media_message_args()`.
pub const MEDIA_MESSAGE_ARGS: &[&str] = &[
    "posted",
    "attached",
    "detach",
    "deleted",
    "trashed",
    "untrashed",
    "message",
    "ids",
];

/// `_wp_admin_media_transient_args()`: the message arguments, the classic nonces and the REST route.
pub const MEDIA_TRANSIENT_ARGS: &[&str] = &[
    "posted",
    "attached",
    "detach",
    "deleted",
    "trashed",
    "untrashed",
    "message",
    "ids",
    "_wpnonce",
    "_wp_http_referer",
    "rest_route",
];

/// `_wp_admin_posts_bulk_sendback( $post_type, $list )`: the absolute URL of the posts list a bulk action starts
/// from. The list's scalar query without the transient arguments; `post_type` first for any type but `post` (or when
/// the list names one); `trashed`, `untrashed`, `deleted`, `locked` and `ids` removed; `paged` last, at least 1.
pub fn posts_sendback(h: &dyn ContentHelpers, post_type: &str, list: &ScalarQuery) -> String {
    let mut list = list.without(POSTS_TRANSIENT_ARGS);
    if post_type != "post" || list.get("post_type").is_some() {
        // array_merge( array( 'post_type' => $post_type ), $list ): post_type first, integer keys renumbered.
        let mut merged = vec![("post_type".to_owned(), post_type.to_owned())];
        let mut next = 0;
        for (key, value) in list.0 {
            if key == "post_type" {
                continue;
            }
            if integer_key(&key).is_some() {
                merged.push((next.to_string(), value));
                next += 1;
            } else {
                merged.push((key, value));
            }
        }
        list = ScalarQuery(merged);
    }
    let mut sendback = h.admin_url("edit.php");
    if !list.is_empty() {
        sendback = h.add_query_arg(&encoded(&list), &sendback);
    }
    sendback = h.remove_query_arg(
        &["trashed", "untrashed", "deleted", "locked", "ids"],
        &sendback,
    );
    // As WP_List_Table::get_pagenum() before the items are prepared.
    let pagenum = list
        .get("paged")
        .map_or(0, |paged| absint(&Value::from(paged)));
    h.add_query_arg(
        &[("paged".to_owned(), pagenum.max(1).to_string())],
        &sendback,
    )
}

/// `_wp_admin_media_bulk_location( $list )`: the absolute URL of the Media Library a bulk action starts from, its
/// list's scalar query without the media transient arguments.
pub fn media_location(h: &dyn ContentHelpers, list: &ScalarQuery) -> String {
    let list = list.without(MEDIA_TRANSIENT_ARGS);
    let location = h.admin_url("upload.php");
    if list.is_empty() {
        return location;
    }
    h.add_query_arg(&encoded(&list), &location)
}

/// `rawurlencode_deep( $list )`: the values encoded, the keys as they are.
fn encoded(list: &ScalarQuery) -> Vec<(String, String)> {
    list.0
        .iter()
        .map(|(key, value)| (key.clone(), rawurlencode(value)))
        .collect()
}

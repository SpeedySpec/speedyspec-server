//! Where the classic `*comment` GET handlers of `comment.php` redirect: `wp_admin_comment_action_redirect()`.
//!
//! Pattern: Transaction Script (one function, named after the reference's), over `ContentHelpers`.

use speedyspec_admin::text::TextHelpers;
use speedyspec_admin_content::ContentHelpers;

/// The comment a redirect is for: the comment, or the stub of a deleted one (`new WP_Comment( (object) array(
/// 'comment_ID' => $id, 'comment_post_ID' => $post_id ) )`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CommentRef {
    pub id: u64,
    pub post_id: u64,
}

/// The message arguments the handlers replace.
const MESSAGE_ARGS: [&str; 8] = [
    "spammed",
    "unspammed",
    "trashed",
    "untrashed",
    "deleted",
    "ids",
    "approved",
    "unapproved",
];

/// PHP's truth of a string: not `""` and not `"0"`.
fn truthy(text: &str) -> bool {
    !text.is_empty() && text != "0"
}

/// `wp_admin_comment_action_redirect( $comment, $action, $referer, '', $noredir )`: the referer, unless it is
/// `comment.php` or `noredir` is set; else the comments of the post (`approvecomment`, `unapprovecomment`) or the
/// Comments list. The message arguments are replaced by the handler's. Both callers pass no original referer, so its
/// branch is never taken and the parameter is left out.
pub fn action_redirect(
    h: &dyn ContentHelpers,
    c: &CommentRef,
    handler: &str,
    referer: &str,
    noredir: bool,
) -> String {
    let redir = if truthy(referer) && !noredir && !referer.contains("comment.php") {
        referer.to_owned()
    } else if matches!(handler, "approvecomment" | "unapprovecomment") {
        TextHelpers::admin_url(h, &format!("edit-comments.php?p={}", c.post_id))
    } else {
        TextHelpers::admin_url(h, "edit-comments.php")
    };
    let redir = h.remove_query_arg(&MESSAGE_ARGS, &redir);
    let pair = |k: &str, v: String| (k.to_owned(), v);
    let args = match handler {
        "deletecomment" => vec![pair("deleted", "1".to_owned())],
        "trashcomment" => vec![
            pair("trashed", "1".to_owned()),
            pair("ids", c.id.to_string()),
        ],
        "untrashcomment" => vec![pair("untrashed", "1".to_owned())],
        "spamcomment" => vec![
            pair("spammed", "1".to_owned()),
            pair("ids", c.id.to_string()),
        ],
        "unspamcomment" => vec![pair("unspammed", "1".to_owned())],
        "approvecomment" => vec![pair("approved", "1".to_owned())],
        "unapprovecomment" => vec![pair("unapproved", "1".to_owned())],
        _ => return redir,
    };
    h.add_query_arg(&args, &redir)
}

//! The `comment` builder: `_wp_admin_comment_edit_answer()`, where the Edit Comment page goes once the comment is
//! saved or moderated, as the classic handlers redirect.

use speedyspec_admin_content::errors::{failed, require};
use speedyspec_admin_content::{ContentPorts, php_string};
use speedyspec_admin_contracts::AdminError;
use speedyspec_operation_contracts::Value;

use super::{comment, int, redirect_answer, redirect_status};
use crate::answer::AnswerArgs;
use crate::redirect::{CommentRef, action_redirect};

/// The classic handler of a moderation action (`$handlers[ $args['action'] ] ?? ''`).
fn handler(action: &str) -> &'static str {
    match action {
        "approve" => "approvecomment",
        "unapprove" => "unapprovecomment",
        "spam" => "spamcomment",
        "unspam" => "unspamcomment",
        "trash" => "trashcomment",
        "untrash" => "untrashcomment",
        "delete" => "deletecomment",
        _ => "",
    }
}

/// `_wp_admin_comment_edit_answer( $args )`: `id, postId, status, changed, redirect, location`.
///
/// - The save (`edit`), as `comment.php?action=editedcomment`: the page's `referredby`, else the comments of the
///   post, with the comment's anchor, after `comment_edit_redirect`.
/// - A status or the deletion, as the `*comment` handler redirects (`wp_admin_comment_action_redirect()`), with the
///   page's `referredby` as the referer.
pub fn edit_answer(p: &ContentPorts, a: &AnswerArgs) -> Result<Value, AdminError> {
    let comments = require(&p.comments, "comments")?;
    let found = comment(p, comments.as_ref(), a.id)?;
    let location = if a.action == "edit" {
        // PHP's `empty( $referer )`: "" and "0".
        let base = if a.referer.is_empty() || a.referer == "0" {
            format!("edit-comments.php?p={}", a.post_id)
        } else {
            a.referer.clone()
        };
        let location = format!("{base}#comment-{}", a.id);
        let filtered = p
            .hooks
            .apply_filters("comment_edit_redirect", &[Value::from(location), int(a.id)])
            .map_err(|f| failed(p, f))?;
        php_string(&filtered)
    } else {
        let target = CommentRef {
            id: a.id,
            post_id: found.as_ref().map_or(a.post_id, |c| c.post_id),
        };
        action_redirect(
            p.helpers.as_ref(),
            &target,
            handler(&a.action),
            &a.referer,
            false,
        )
    };
    let status = redirect_status(p, comments.as_ref(), found.as_ref())?;
    Ok(redirect_answer(p, a, status, &location))
}

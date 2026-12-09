//! The `comment-moderate` builder: `_wp_admin_comment_moderate_answer()`, where the moderation confirmation page goes
//! once the action is confirmed.

use speedyspec_admin_content::ContentPorts;
use speedyspec_admin_content::errors::require;
use speedyspec_admin_contracts::AdminError;
use speedyspec_operation_contracts::Value;

use super::{comment, redirect_answer, redirect_status};
use crate::answer::AnswerArgs;
use crate::redirect::{CommentRef, action_redirect};

/// `_wp_admin_comment_moderate_answer( $args )`: where the classic `{action}comment` handler redirects the screen's
/// form, which posts `noredir=1` (the comments of the post for Approve and Unapprove, the Comments list otherwise,
/// with the action's message arguments). The keys are `comment`'s: `id, postId, status, changed, redirect, location`.
pub fn moderate_answer(p: &ContentPorts, a: &AnswerArgs) -> Result<Value, AdminError> {
    let comments = require(&p.comments, "comments")?;
    let found = comment(p, comments.as_ref(), a.id)?;
    let target = CommentRef {
        id: a.id,
        post_id: found.as_ref().map_or(a.post_id, |c| c.post_id),
    };
    let location = action_redirect(
        p.helpers.as_ref(),
        &target,
        &format!("{}comment", a.action),
        "",
        true,
    );
    let status = redirect_status(p, comments.as_ref(), found.as_ref())?;
    Ok(redirect_answer(p, a, status, &location))
}

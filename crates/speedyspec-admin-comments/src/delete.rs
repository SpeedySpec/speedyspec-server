//! `DELETE comments/{id}`: the controller's `delete_item()`, over `wp_admin_delete_comment()` (`wp_delete_comment()`,
//! never forced: with `EMPTY_TRASH_DAYS` on, a comment not yet in the Trash or spam moves to the Trash) and, on the
//! moderation confirmation page (`comment-moderate`), `wp_admin_run_comment_handler( $comment, 'deletecomment' )`,
//! whose result is dropped.
//!
//! The write is not wrapped in `WriteScope` (Ruling C3).
//!
//! Patterns: Transaction Script ([`delete_comment`], over `CommentWrites`); Strategy (the answer through the screen's
//! builder, [`crate::answer::answer`]).

use speedyspec_admin_content::ContentPorts;
use speedyspec_admin_content::errors::{port_failed, require};
use speedyspec_admin_contracts::{AdminCall, AdminError, AdminReply};
use speedyspec_admin_shell::errors::error;
use speedyspec_wp_comments_contracts::CommentWrites;

use crate::answer::{AnswerArgs, answer, answer_args};
use crate::args::{CommentRoute, parse, request_screen};
use crate::permissions::{check_moderation, check_screen_post, get_comment};
use crate::status::run_comment_handler;

/// `wp_admin_delete_comment( $comment )`: `wp_delete_comment( $comment )`, never forced. A falsy result answers 500
/// `rest_cannot_delete` "The comment cannot be deleted."; `wp_delete_comment()` returns a boolean only, so a write that
/// reports an error is a port's failure.
pub fn delete_comment(
    p: &ContentPorts,
    w: &dyn CommentWrites,
    id: u64,
) -> Result<bool, AdminError> {
    // Any `Err`, `Refused` included, is a port's failure: unlike `wp_set_comment_status()`, which
    // `run_comment_handler()` lets refuse, `wp_delete_comment()` has no `WP_Error` to give.
    let deleted = w.delete(id, false).or_else(|_| port_failed(p))?;
    if !deleted {
        return Err(error(
            "rest_cannot_delete",
            p.helpers.translate("The comment cannot be deleted."),
            500,
        ));
    }
    Ok(true)
}

/// `comments/{id}` DELETE: the arguments (400: `screen` one of the builders'), `delete_item_permissions_check()`
/// (`check_moderation( $request, 'delete' )`: 401, 404, 403 `rest_cannot_edit`; with `comments` unbound 401, 403, then
/// 501), the comment ports (501 area `comments`), the comment read again and `check_screen_post()` (400
/// `rest_comment_post_trashed` on the `comment` and `comment-moderate` screens), then the delete and the screen's
/// answer for the post read before it, `changed` `true`, action `delete`, 200.
pub(crate) fn delete_item(p: &ContentPorts, call: &AdminCall) -> Result<AdminReply, AdminError> {
    if let Err(reply) = parse(p, call, CommentRoute::Delete) {
        return Ok(reply);
    }
    check_moderation(p, call, "delete")?;

    // Every port the delete calls, before anything changes (`check_moderation()` needed `Comments` already).
    let writes = require(&p.comment_writes, "comments")?;

    // `delete_item()` reads the comment again, as the permission callback did.
    let comment = get_comment(p, call)?;
    let screen = request_screen(call);
    check_screen_post(p, screen, &comment)?;

    let post_id = comment.post_id;
    if screen == "comment-moderate" {
        // As the confirmation's form, comment.php's `deletecomment` handler; what it returns is dropped.
        run_comment_handler(p, writes.as_ref(), comment.id, "deletecomment")?;
    } else {
        delete_comment(p, writes.as_ref(), comment.id)?;
    }

    let (_, list, referer) = answer_args(call);
    let body = answer(
        p,
        call,
        AnswerArgs {
            id: comment.id,
            post_id,
            changed: true,
            action: "delete".to_owned(),
            list,
            parent_id: 0,
            referer,
        },
    )?;
    Ok(AdminReply::ok(body))
}

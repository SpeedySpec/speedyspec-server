//! `POST comments/{id}/status`: the controller's `update_status()`, over `wp_admin_moderate_comment()` (the Ajax
//! handlers' moderation, with their "nothing to do" checks) and, on the moderation confirmation page
//! (`comment-moderate`), `wp_admin_run_comment_handler()` (`comment.php`'s `{status}comment` handler, run
//! unconditionally).
//!
//! The writes are not wrapped in `WriteScope` (Ruling C3): the reference's comments controller neither empties
//! `$_POST` nor captures `wp_die`. Their `WP_Error` is answered as the controller returns it, with no text pass.
//!
//! Patterns: Transaction Script ([`moderate_comment`], [`run_comment_handler`], over `Comments` and
//! `CommentWrites`); Strategy (the answer through the screen's builder, [`crate::answer::answer`]).

use speedyspec_admin_content::errors::{port_failed, require};
use speedyspec_admin_content::{ContentPorts, ContentPortsFactory};
use speedyspec_admin_contracts::{AdminCall, AdminError, AdminReply, PlainRouteHandler};
use speedyspec_admin_shell::errors::error;
use speedyspec_wp_comments_contracts::{
    CommentStatus, CommentWriteError, CommentWrites, Comments, SetStatus,
};

use crate::answer::{AnswerArgs, answer, answer_args};
use crate::args::{CommentRoute, parse, request_screen};
use crate::permissions::{check_moderation, check_screen_post, get_comment};
use crate::refused::{Refusal, add_status};

pub use crate::args::MODERATION_STATUSES as STATUSES;

/// `wp_get_comment_status( $comment )`; a failed read answers as a port's failure.
fn current_status(
    p: &ContentPorts,
    c: &dyn Comments,
    id: u64,
) -> Result<Option<CommentStatus>, AdminError> {
    c.status(id).or_else(|_| port_failed(p))
}

/// What a write that returns a boolean gives back: its answer, or a port's failure. Such a write
/// (`wp_trash_comment()`, `wp_spam_comment()`, ...) never returns a `WP_Error`, so a refusal cannot come from it; an
/// adapter that reports one is a port's failure too.
fn boolean(p: &ContentPorts, result: Result<bool, CommentWriteError>) -> Result<bool, AdminError> {
    result.or_else(|_| port_failed(p))
}

/// `wp_admin_moderate_comment( $comment, $status )`: the status change of the classic Ajax handlers.
///
/// - `approve`, `unapprove` (`wp_ajax_dim_comment()`): `false` when the comment already is `approved` (for
///   `approve`) or `unapproved` (for `unapprove`); else `wp_set_comment_status( .., 'approve', true )` for a pending
///   or spam comment and `'hold'` for any other. Its `WP_Error` answers 500 with its code and message.
/// - `trash`, `untrash`, `spam`, `unspam` (`wp_ajax_delete_comment()`): `false` when the comment already is (or, to
///   restore it, is not) in the Trash or spam; else the matching write.
/// - Any other status: 400 `rest_invalid_param` "Invalid comment status.".
///
/// A falsy write answers 500 `rest_comment_failed_edit` "Updating comment status failed."; `Ok(true)` is a change.
pub fn moderate_comment(
    p: &ContentPorts,
    w: &dyn CommentWrites,
    c: &dyn Comments,
    id: u64,
    status: &str,
) -> Result<bool, Refusal> {
    let current = current_status(p, c, id)?;
    let result = match status {
        "approve" | "unapprove" => {
            let target = if status == "approve" {
                CommentStatus::Approved
            } else {
                CommentStatus::Unapproved
            };
            if current == Some(target) {
                return Ok(false);
            }
            let set = if matches!(
                current,
                Some(CommentStatus::Unapproved | CommentStatus::Spam)
            ) {
                SetStatus::Approve
            } else {
                SetStatus::Hold
            };
            match w.set_status(id, set, true) {
                Ok(result) => result,
                // `$result->add_data( array( 'status' => 500 ) )`: the error's own data becomes `additional_data`.
                Err(CommentWriteError::Refused {
                    code,
                    message,
                    data,
                    ..
                }) => {
                    return Err(add_status(&code, message, &data, 500));
                }
                Err(_) => return Ok(port_failed(p)?),
            }
        }
        "trash" => {
            if current == Some(CommentStatus::Trash) {
                return Ok(false);
            }
            boolean(p, w.trash(id))?
        }
        "untrash" => {
            if current != Some(CommentStatus::Trash) {
                return Ok(false);
            }
            boolean(p, w.untrash(id))?
        }
        "spam" => {
            if current == Some(CommentStatus::Spam) {
                return Ok(false);
            }
            boolean(p, w.spam(id))?
        }
        "unspam" => {
            if current != Some(CommentStatus::Spam) {
                return Ok(false);
            }
            boolean(p, w.unspam(id))?
        }
        _ => {
            return Err(error(
                "rest_invalid_param",
                p.helpers.translate("Invalid comment status."),
                400,
            )
            .into());
        }
    };
    if !result {
        return Err(error(
            "rest_comment_failed_edit",
            p.helpers.translate("Updating comment status failed."),
            500,
        )
        .into());
    }
    Ok(true)
}

/// `wp_admin_run_comment_handler( $comment, $action )`: the core function of `comment.php`'s handler `handler`
/// (`deletecomment`, `trashcomment`, `untrashcomment`, `spamcomment`, `unspamcomment`, `approvecomment`,
/// `unapprovecomment`), without the Ajax handlers' "nothing to do" checks. What the function returns is dropped, as
/// the reference drops it; `Ok(false)` for any other `handler`. A write that cannot run is a port's failure.
pub fn run_comment_handler(
    p: &ContentPorts,
    w: &dyn CommentWrites,
    id: u64,
    handler: &str,
) -> Result<bool, AdminError> {
    let result = match handler {
        "deletecomment" => w.delete(id, false),
        "trashcomment" => w.trash(id),
        "untrashcomment" => w.untrash(id),
        "spamcomment" => w.spam(id),
        "unspamcomment" => w.unspam(id),
        "approvecomment" => w.set_status(id, SetStatus::Approve, false),
        "unapprovecomment" => w.set_status(id, SetStatus::Hold, false),
        _ => return Ok(false),
    };
    match result {
        // Without `$wp_error`, `wp_set_comment_status()` gives no `WP_Error`; whatever comes back is dropped.
        Ok(_) | Err(CommentWriteError::Refused { .. }) => Ok(true),
        Err(_) => port_failed(p),
    }
}

/// `comments/{id}/status` POST: the arguments (400: `status` required, one of [`STATUSES`]; `screen` one of the
/// builders'), `update_status_permissions_check()` (401, 404, 403 `rest_cannot_edit`; with `comments` unbound 401,
/// 403, then 501), the comment ports (501 area `comments`), the comment read again and `check_screen_post()` (400
/// `rest_comment_post_trashed` on the `comment` and `comment-moderate` screens), then the change and the screen's
/// answer, 200.
pub(crate) struct UpdateStatus {
    pub(crate) ports: ContentPortsFactory,
}

impl PlainRouteHandler for UpdateStatus {
    fn handle(&self, call: &AdminCall) -> Result<AdminReply, AdminError> {
        let p = (self.ports)();
        let args = match parse(&p, call, CommentRoute::Status) {
            Ok(args) => args,
            Err(reply) => return Ok(reply),
        };
        // `(string) $request['status']`: the argument is a required string of the enum by now.
        let status = args.str("status").unwrap_or_default().to_owned();
        check_moderation(&p, call, &status)?;

        // Every port the change calls, before anything changes.
        let comments = require(&p.comments, "comments")?;
        let writes = require(&p.comment_writes, "comments")?;

        // `update_status()` reads the comment again, as the permission callback did.
        let comment = get_comment(&p, call)?;
        let screen = request_screen(call);
        check_screen_post(&p, screen, &comment)?;

        let changed = if screen == "comment-moderate" {
            let before = current_status(&p, comments.as_ref(), comment.id)?;
            run_comment_handler(&p, writes.as_ref(), comment.id, &format!("{status}comment"))?;
            current_status(&p, comments.as_ref(), comment.id)? != before
        } else {
            match moderate_comment(&p, writes.as_ref(), comments.as_ref(), comment.id, &status) {
                Ok(changed) => changed,
                Err(refusal) => return refusal.answer(),
            }
        };

        let (_, list, referer) = answer_args(call);
        let body = answer(
            &p,
            call,
            AnswerArgs {
                id: comment.id,
                post_id: comment.post_id,
                changed,
                action: status,
                list,
                parent_id: 0,
                referer,
            },
        )?;
        Ok(AdminReply::ok(body))
    }
}

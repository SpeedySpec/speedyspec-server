//! The four core builders of `wp_admin_comment_answer_builders()`:
//! - `dashboard`: [`moderation_answer`] (`wp_admin_comment_moderation_answer()`), with [`listed_row`];
//! - `edit-comments`: [`list_answer`] (`wp_admin_comments_list_answer()`);
//! - `comment`: [`edit_answer`] (`_wp_admin_comment_edit_answer()`);
//! - `comment-moderate`: [`moderate_answer`] (`_wp_admin_comment_moderate_answer()`).
//!
//! Patterns: Strategy (one builder per screen, chosen by [`crate::answer::answer`]); Transaction Script (each
//! builder, over the `comments` area's ports and `ListTables`).

pub mod dashboard;
pub mod edit;
pub mod list;
pub mod moderate;

pub use dashboard::{listed_row, moderation_answer};
pub use edit::edit_answer;
pub use list::{list_answer, list_path, list_title};
pub use moderate::moderate_answer;

use speedyspec_admin::redirect_target;
use speedyspec_admin::text::TextHelpers;
use speedyspec_admin_content::comments::comment_request;
use speedyspec_admin_content::errors::port_failed;
use speedyspec_admin_content::{ContentPorts, TextRedirects};
use speedyspec_admin_contracts::AdminError;
use speedyspec_operation_contracts::Value;
use speedyspec_wp_comments_contracts::{Comment, Comments};

use crate::answer::AnswerArgs;

/// An id as a JSON integer.
pub(crate) fn int(id: u64) -> Value {
    Value::Int(i64::try_from(id).unwrap_or(i64::MAX))
}

/// `get_comment( $id )`: the comment, or none. A failed read answers as a port's failure.
pub(crate) fn comment(
    p: &ContentPorts,
    comments: &dyn Comments,
    id: u64,
) -> Result<Option<Comment>, AdminError> {
    comments.get(id).or_else(|_| port_failed(p))
}

/// `(string) wp_get_comment_status( $comment )`: `""` for its `false`.
pub(crate) fn status_text(
    p: &ContentPorts,
    comments: &dyn Comments,
    id: u64,
) -> Result<String, AdminError> {
    match comments.status(id) {
        Ok(status) => Ok(status.map(|s| s.as_str().to_owned()).unwrap_or_default()),
        Err(_) => port_failed(p),
    }
}

/// The undo notice of the `dashboard` and `edit-comments` answers: `null`, or after a Trash or Spam that changed the
/// comment to that status `{kind, message, author, request}`, whose request restores it (`untrash`, `unspam`). An
/// action equal to `status` means the comment exists (a missing comment's status is `deleted`).
pub fn undo(p: &ContentPorts, a: &AnswerArgs, status: &str, author: &str) -> Value {
    if !a.changed || !matches!(a.action.as_str(), "trash" | "spam") || a.action != status {
        return Value::Null;
    }
    let message = if a.action == "trash" {
        "Comment by %s moved to the Trash."
    } else {
        "Comment by %s marked as spam."
    };
    Value::map([
        ("kind", Value::from(a.action.as_str())),
        ("message", Value::from(p.helpers.translate(message))),
        ("author", Value::from(author)),
        ("request", comment_request(a.id, &format!("un{}", a.action))),
    ])
}

/// `array_merge( array( id, postId, status, changed ), wp_admin_redirect_target( $location, admin_url(
/// 'edit-comments.php' ) ) )`: the answer of the `comment` and `comment-moderate` builders.
pub(crate) fn redirect_answer(
    p: &ContentPorts,
    a: &AnswerArgs,
    status: String,
    location: &str,
) -> Value {
    let h = p.helpers.as_ref();
    let fallback = TextHelpers::admin_url(h, "edit-comments.php");
    let target = redirect_target(location, &fallback, &TextRedirects(h)).to_value();
    let mut answer = Value::map([
        ("id", int(a.id)),
        ("postId", int(a.post_id)),
        ("status", Value::from(status)),
        ("changed", Value::Bool(a.changed)),
    ]);
    if let (Value::Map(answer), Value::Map(target)) = (&mut answer, target) {
        answer.extend(target);
    }
    answer
}

/// The `status` of the `comment` and `comment-moderate` answers: `(string) wp_get_comment_status( $comment )`, or
/// `deleted` when there is no comment.
pub(crate) fn redirect_status(
    p: &ContentPorts,
    comments: &dyn Comments,
    comment: Option<&Comment>,
) -> Result<String, AdminError> {
    match comment {
        Some(c) => status_text(p, comments, c.id),
        None => Ok("deleted".to_owned()),
    }
}

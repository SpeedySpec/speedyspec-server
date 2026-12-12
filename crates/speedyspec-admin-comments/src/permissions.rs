//! The comment routes' permission checks, step for step as `WP_REST_Admin_Comments_Controller` makes them: signed
//! in (401), the comment (404 `rest_comment_invalid_id`), then the capability (403 `rest_cannot_edit`). Capabilities,
//! the meta capability `edit_comment` included, go through `Identity::can`, which maps an unknown comment to
//! `do_not_allow`. With the `comments` area unbound the 404 cannot be told: 401, then the capability's 403, then 501
//! area `comments` (Ruling C2).

use speedyspec_admin_content::ContentPorts;
use speedyspec_admin_content::errors::{not_logged_in, port_failed, require, unavailable};
use speedyspec_admin_contracts::{AdminCall, AdminError};
use speedyspec_admin_shell::errors::error;
use speedyspec_operation_contracts::Value;
use speedyspec_wp_comments_contracts::Comment;
use speedyspec_wp_posts_contracts::{PostId, PostRef};

use crate::args::{request_id, request_screen};

/// `$comment->comment_ID` as the capability's argument.
fn id_arg(id: u64) -> Value {
    Value::Int(i64::try_from(id).unwrap_or(i64::MAX))
}

/// `rest_authorization_required_code()`: 403 signed in, 401 signed out.
fn authorization_code(user: Option<u64>) -> u16 {
    if user.is_some() { 403 } else { 401 }
}

/// A refusal `code` with `message` (translated), at `rest_authorization_required_code()`.
pub(crate) fn cannot(p: &ContentPorts, user: Option<u64>, code: &str, message: &str) -> AdminError {
    error(code, p.helpers.translate(message), authorization_code(user))
}

/// The controller's `get_comment()`: 401 signed out; then the comment of `(int) $request['id']` (none looked up for
/// an id that is not positive), 404 `rest_comment_invalid_id` "Invalid comment ID." when there is none. With
/// `comments` unbound, 501 after the 401.
pub fn get_comment(p: &ContentPorts, call: &AdminCall) -> Result<Comment, AdminError> {
    if call.user.is_none() {
        return Err(not_logged_in(p));
    }
    let comments = require(&p.comments, "comments")?;
    let id = request_id(call);
    let found = if id > 0 {
        match comments.get(id) {
            Ok(found) => found,
            Err(_) => return port_failed(p),
        }
    } else {
        None
    };
    found.ok_or_else(|| {
        error(
            "rest_comment_invalid_id",
            p.helpers.translate("Invalid comment ID."),
            404,
        )
    })
}

/// `wp_admin_can_moderate_comment( $comment, $action )`: `edit_comment`, or `moderate_comments` for `approve` and
/// `unapprove`.
pub fn can_moderate(p: &ContentPorts, user: Option<u64>, id: u64, action: &str) -> bool {
    if p.identity.can(user, "edit_comment", &[id_arg(id)]) {
        return true;
    }
    matches!(action, "approve" | "unapprove") && p.identity.can(user, "moderate_comments", &[])
}

/// The capability check of `check_moderation()`: on the moderation confirmation page (`screen`
/// `comment-moderate`) `edit_comment` for every action, else [`can_moderate`].
fn may_moderate(p: &ContentPorts, call: &AdminCall, id: u64, action: &str) -> bool {
    if request_screen(call) == "comment-moderate" {
        p.identity.can(call.user, "edit_comment", &[id_arg(id)])
    } else {
        can_moderate(p, call.user, id, action)
    }
}

/// The controller's `check_moderation( $request, $action )` (`/status`, `DELETE`): [`get_comment`], then
/// [`may_moderate`], refused with `rest_cannot_edit` "Sorry, you are not allowed to moderate or edit this comment.".
/// With `comments` unbound, the capability is checked on the id and 501 follows it (`Ok(None)` never: the 501 is
/// the answer).
pub fn check_moderation(
    p: &ContentPorts,
    call: &AdminCall,
    action: &str,
) -> Result<Option<Comment>, AdminError> {
    check(
        p,
        call,
        &|id| may_moderate(p, call, id, action),
        "Sorry, you are not allowed to moderate or edit this comment.",
    )
}

/// The controller's `update_item_permissions_check()`: [`get_comment`], then `edit_comment`, refused with
/// `rest_cannot_edit` "Sorry, you are not allowed to edit this comment.".
pub fn check_edit(p: &ContentPorts, call: &AdminCall) -> Result<Option<Comment>, AdminError> {
    check(
        p,
        call,
        &|id| p.identity.can(call.user, "edit_comment", &[id_arg(id)]),
        "Sorry, you are not allowed to edit this comment.",
    )
}

/// A check of the comment's capability: signed in, the comment (404), `allowed` (403); with `comments` unbound,
/// signed in, `allowed` on the request's id (403), then 501 (C2).
fn check(
    p: &ContentPorts,
    call: &AdminCall,
    allowed: &dyn Fn(u64) -> bool,
    message: &str,
) -> Result<Option<Comment>, AdminError> {
    if call.user.is_none() {
        return Err(not_logged_in(p));
    }
    if p.comments.is_none() {
        if !allowed(request_id(call)) {
            return Err(cannot(p, call.user, "rest_cannot_edit", message));
        }
        return Err(unavailable("comments"));
    }
    let comment = get_comment(p, call)?;
    if !allowed(comment.id) {
        return Err(cannot(p, call.user, "rest_cannot_edit", message));
    }
    Ok(Some(comment))
}

/// The controller's `get_items_permissions_check()` (the list and the bulk actions): 401 signed out, then
/// `edit_posts`, refused with `rest_forbidden` "Sorry, you are not allowed to edit comments.".
pub fn check_list(p: &ContentPorts, call: &AdminCall) -> Result<(), AdminError> {
    if call.user.is_none() {
        return Err(not_logged_in(p));
    }
    if !p.identity.can(call.user, "edit_posts", &[]) {
        return Err(cannot(
            p,
            call.user,
            "rest_forbidden",
            "Sorry, you are not allowed to edit comments.",
        ));
    }
    Ok(())
}

/// The controller's `check_screen_post()`: for the Edit Comment page (`comment`) and the moderation confirmation page
/// (`comment-moderate`) only, `_wp_admin_comment_edit_check_post()`: a comment whose post is in the Trash is refused,
/// 400 `rest_comment_post_trashed`. The post's status needs `posts` (501 unbound); other screens read nothing.
pub fn check_screen_post(
    p: &ContentPorts,
    screen: &str,
    comment: &Comment,
) -> Result<(), AdminError> {
    if !matches!(screen, "comment" | "comment-moderate") {
        return Ok(());
    }
    let posts = require(&p.posts, "posts")?;
    let status = match posts.status(PostRef::Id(PostId(comment.post_id))) {
        Ok(status) => status,
        Err(_) => return port_failed(p),
    };
    if status.is_some_and(|s| s.as_str() == "trash") {
        return Err(error(
            "rest_comment_post_trashed",
            p.helpers.translate(
                "You cannot edit this comment because the associated post is in the Trash. Please restore the \
                 post first, then try again.",
            ),
            400,
        ));
    }
    Ok(())
}

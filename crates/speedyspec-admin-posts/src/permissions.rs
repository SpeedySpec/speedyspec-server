//! The permission checks of the posts routes, in the order the reference makes them: 401 for a signed-out caller, then
//! the route's own refusals. An area that is not bound answers 501 after the checks that need only the identity.

use speedyspec_admin_content::errors::{checked, forbidden, internal, not_logged_in, unavailable};
use speedyspec_admin_content::{ContentPorts, PostTypeInfo};
use speedyspec_admin_contracts::AdminError;
use speedyspec_admin_shell::errors::error;
use speedyspec_operation_contracts::Value;
use speedyspec_wp_posts_contracts::{Filter, Post, PostId, PostRef};

use crate::post_types::cap;

pub use speedyspec_admin_content::check_upload_files;

/// A row action of the Posts list.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PostAction {
    Trash,
    Untrash,
    Delete,
}

impl PostAction {
    /// The route's `action` (anything else is not routed).
    pub fn parse(action: &str) -> Option<Self> {
        match action {
            "trash" => Some(Self::Trash),
            "untrash" => Some(Self::Untrash),
            "delete" => Some(Self::Delete),
            _ => None,
        }
    }

    /// The action as the route spells it.
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Trash => "trash",
            Self::Untrash => "untrash",
            Self::Delete => "delete",
        }
    }

    /// 410 `rest_post_invalid_id`: the post is gone.
    fn gone(&self) -> &'static str {
        match self {
            Self::Trash => "The item you are trying to move to the Trash no longer exists.",
            Self::Untrash => "The item you are trying to restore from the Trash no longer exists.",
            Self::Delete => "This item has already been deleted.",
        }
    }

    /// 403 `admin_post_handler_forbidden`: the caller may not.
    pub(crate) fn refused(&self) -> &'static str {
        match self {
            Self::Trash => "Sorry, you are not allowed to move this item to the Trash.",
            Self::Untrash => "Sorry, you are not allowed to restore this item from the Trash.",
            Self::Delete => "Sorry, you are not allowed to delete this item.",
        }
    }
}

/// The posts list routes' permission callback (`WP_REST_Admin_Posts_Controller::check_list()`): signed in, a
/// registered post type that is not `attachment`, shown in the admin and editable by the caller.
pub fn check_list(
    p: &ContentPorts,
    user: Option<u64>,
    post_type: &Value,
) -> Result<PostTypeInfo, AdminError> {
    if user.is_none() {
        return Err(not_logged_in(p));
    }
    let invalid = || {
        error(
            "rest_invalid_post_type",
            p.helpers.translate("Invalid post type."),
            400,
        )
    };
    let Value::String(name) = post_type else {
        return Err(invalid());
    };
    if name.is_empty() || name == "attachment" {
        return Err(invalid());
    }
    let info = checked(p, Ok(p.helpers.post_type(name)))?.ok_or_else(invalid)?;
    if !info.show_ui || !p.identity.can(user, &cap(&info, "edit_posts"), &[]) {
        return Err(forbidden(
            p,
            "Sorry, you are not allowed to edit posts in this post type.",
        ));
    }
    Ok(info)
}

/// The inline save's permission callback: signed in, the post exists, the caller may edit it. With `posts` unbound the
/// capability is checked first, then 501.
pub fn check_inline(p: &ContentPorts, user: Option<u64>, id: i64) -> Result<Post, AdminError> {
    if user.is_none() {
        return Err(not_logged_in(p));
    }
    let refuse = |message: &str| {
        error(
            "admin_inline_save_forbidden",
            p.helpers.translate(message),
            403,
        )
    };
    let arg = [Value::Int(id)];
    let Some(posts) = &p.posts else {
        if !p.identity.can(user, "edit_post", &arg) {
            return Err(refuse("Sorry, you are not allowed to edit this post."));
        }
        return Err(unavailable("posts"));
    };
    let post = find(p, posts.as_ref(), id)?.ok_or_else(|| {
        error(
            "rest_post_invalid_id",
            p.helpers.translate("Invalid post ID."),
            404,
        )
    })?;
    let (capability, message) = if post.post_type.as_str() == "page" {
        ("edit_page", "Sorry, you are not allowed to edit this page.")
    } else {
        ("edit_post", "Sorry, you are not allowed to edit this post.")
    };
    if !p.identity.can(user, capability, &arg) {
        return Err(refuse(message));
    }
    Ok(post)
}

/// A row action's permission callback: signed in, the post exists (410 when it is gone), the caller may delete it.
/// With `posts` unbound the capability is checked first, then 501.
pub fn check_action(
    p: &ContentPorts,
    user: Option<u64>,
    id: i64,
    action: PostAction,
) -> Result<Post, AdminError> {
    if user.is_none() {
        return Err(not_logged_in(p));
    }
    let refuse = || {
        error(
            "admin_post_handler_forbidden",
            p.helpers.translate(action.refused()),
            403,
        )
    };
    let arg = [Value::Int(id)];
    let Some(posts) = &p.posts else {
        if !p.identity.can(user, "delete_post", &arg) {
            return Err(refuse());
        }
        return Err(unavailable("posts"));
    };
    let post = find(p, posts.as_ref(), id)?.ok_or_else(|| {
        error(
            "rest_post_invalid_id",
            p.helpers.translate(action.gone()),
            410,
        )
    })?;
    if !p.identity.can(user, "delete_post", &arg) {
        return Err(refuse());
    }
    Ok(post)
}

/// `get_post( $id )`: `None` for a missing post and for an id that cannot name one.
fn find(
    p: &ContentPorts,
    posts: &dyn speedyspec_wp_posts_contracts::Posts,
    id: i64,
) -> Result<Option<Post>, AdminError> {
    let Ok(id) = u64::try_from(id) else {
        return Ok(None);
    };
    if id == 0 {
        return Ok(None);
    }
    match posts.get(PostRef::Id(PostId(id)), Filter::Raw) {
        Ok(post) => Ok(post),
        Err(_) => checked(p, Err(internal(p))),
    }
}

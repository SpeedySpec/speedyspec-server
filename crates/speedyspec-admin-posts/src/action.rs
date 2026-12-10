//! `POST posts/{id}/(trash|untrash|delete)`: the Posts list's row actions, as
//! `WP_REST_Admin_Posts_Controller::action_item()` runs them: the redirect computed first from the referer
//! (`referer()`, `wp_admin_post_handler_redirect()`), then `wp_admin_run_post_handler()` inside
//! `_wp_admin_without_posted_body()`, answering where to go (`wp_admin_redirect_target()`).
//!
//! The order is the reference's: the arguments (the REST server's validation), the permission check (401, 410, 403),
//! every area the action calls (501, before anything is read for it or changed), the post read again (410), the
//! redirect, then the action. Each refusal `wp_admin_run_post_handler()` returns is made text once
//! (`_wp_admin_rest_text_error()`) where it is met; a port's failure answers as the Global Constraints say.
//!
//! Patterns: Transaction Script (`run_post_handler`, `post_handler_redirect`, after the reference functions); Template
//! Method (the write bracket, `WriteScope::without_posted_body`); Strategy (the delete path per post type: an
//! attachment through `AttachmentWrites`, anything else through `PostWrites`).

use speedyspec_admin::redirect_target;
use speedyspec_admin_content::errors::{
    checked, port_failed, require, run_without_posted_body, text_error,
};
use speedyspec_admin_content::{
    ArgSpec, ArgType, ContentHelpers, ContentPorts, ContentPortsFactory, TextRedirects, parse_args,
    returned,
};
use speedyspec_admin_contracts::{AdminCall, AdminError, AdminReply, PlainRouteHandler};
use speedyspec_admin_shell::errors::error;
use speedyspec_operation_contracts::Value;
use speedyspec_wp_posts_contracts::{Filter, Post, PostArg, PostRef};
use speedyspec_wp_users_contracts::UserField;

use crate::permissions::{PostAction, check_action};

/// The route's handler.
pub(crate) struct Action {
    pub(crate) ports: ContentPortsFactory,
}

impl Action {
    fn specs() -> Vec<ArgSpec> {
        vec![
            ArgSpec::new("id", ArgType::Integer),
            ArgSpec::new("action", ArgType::String).one_of(&["trash", "untrash", "delete"]),
            ArgSpec::new("referer", ArgType::String).default(Value::from("")),
        ]
    }
}

impl PlainRouteHandler for Action {
    fn handle(&self, call: &AdminCall) -> Result<AdminReply, AdminError> {
        let p = (self.ports)();
        let args = match parse_args(&p, call, &Self::specs()) {
            Ok(args) => args,
            Err(reply) => return Ok(reply),
        };
        let user = call.user;
        let id = args.int("id").unwrap_or(0);
        // The route's pattern and the argument's enum admit nothing else.
        let action = PostAction::parse(args.str("action").unwrap_or_default())
            .ok_or_else(|| unrouted(&p))?;
        let checked = check_action(&p, user, id, action)?;

        // Every area the action calls, before anything is read for it or changed.
        let posts = require(&p.posts, "posts")?;
        require(&p.post_writes, "posts")?;
        match action {
            PostAction::Trash => {
                require(&p.post_locks, "post-editing")?;
                // The lock's holder is named from the users.
                require(&p.users, "users")?;
            }
            PostAction::Delete if checked.post_type.as_str() == "attachment" => {
                require(&p.attachments, "media")?;
            }
            _ => {}
        }

        // As action_item(): the post read again.
        let post = posts
            .get(PostRef::Id(checked.id), Filter::Raw)
            .or_else(|_| port_failed(&p))?
            .ok_or_else(|| {
                error(
                    "rest_post_invalid_id",
                    p.helpers.translate("Invalid post ID."),
                    410,
                )
            })?;

        let h = p.helpers.as_ref();
        let given = referer(h, args.str("referer").unwrap_or_default());
        let redirect = post_handler_redirect(h, &post, action, &given);

        run_without_posted_body(&p, &mut || {
            run_post_handler(&p, user, &post, action).map(|()| Value::Null)
        })?;

        Ok(AdminReply::ok(
            redirect_target(&redirect, &h.admin_url("edit.php"), &TextRedirects(h)).to_value(),
        ))
    }
}

/// The controller's `referer( $referer )`: none stays none; a path relative to the admin (neither `scheme://…`, `//…`
/// nor `/…`) is made a URL of it; then `wp_validate_redirect( $referer, '' )`, so a URL it refuses is no referer.
pub(crate) fn referer(h: &dyn ContentHelpers, referer: &str) -> String {
    if referer.is_empty() {
        return String::new();
    }
    let referer = if !network_path(referer) && !referer.starts_with('/') {
        h.admin_url(referer)
    } else {
        referer.to_owned()
    };
    h.validate_redirect(&referer, "")
}

/// Whether `url` matches `#^([a-z][a-z0-9+.-]*:)?//#i`.
fn network_path(url: &str) -> bool {
    let rest = match url.split_once(':') {
        Some((scheme, rest))
            if scheme.starts_with(|c: char| c.is_ascii_alphabetic())
                && scheme
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '.' | '-')) =>
        {
            rest
        }
        _ => url,
    };
    rest.starts_with("//") || url.starts_with("//")
}

/// `wp_admin_post_handler_redirect( $post, $action, $referer )`: where the row action goes. No referer, or one in the
/// post editor (`post.php`, `post-new.php`), goes to the list (`upload.php` for an attachment, else `edit.php` with
/// the post type); any other keeps the referer, its message arguments removed. Then the action's message arguments.
pub(crate) fn post_handler_redirect(
    h: &dyn ContentHelpers,
    post: &Post,
    action: PostAction,
    referer: &str,
) -> String {
    // PHP's falsy strings.
    let falsy = |s: &str| s.is_empty() || s == "0";
    let post_type = post.post_type.as_str();
    let sendback =
        if falsy(referer) || referer.contains("post.php") || referer.contains("post-new.php") {
            if post_type == "attachment" {
                h.admin_url("upload.php")
            } else {
                let list = h.admin_url("edit.php");
                if falsy(post_type) {
                    list
                } else {
                    h.add_query_arg(&[("post_type".to_owned(), post_type.to_owned())], &list)
                }
            }
        } else {
            h.remove_query_arg(&["trashed", "untrashed", "deleted", "ids"], referer)
        };

    let id = post.id.0.to_string();
    let message: Vec<(String, String)> = match action {
        PostAction::Trash => vec![
            ("trashed".to_owned(), "1".to_owned()),
            ("ids".to_owned(), id),
        ],
        PostAction::Untrash => vec![
            ("untrashed".to_owned(), "1".to_owned()),
            ("ids".to_owned(), id),
        ],
        PostAction::Delete => vec![("deleted".to_owned(), "1".to_owned())],
    };
    h.add_query_arg(&message, &sendback)
}

/// `wp_admin_run_post_handler( $post, $action )`: the `post.php` handler. The post type must be registered (400) and
/// the caller may delete the post (403, checked again); then Trash (409 while another user edits it), Restore (without
/// the Undo callback) or Delete (an attachment through `wp_delete_attachment()`, forced unless `MEDIA_TRASH`; anything
/// else through `wp_delete_post()`, forced). A falsy answer is the failure (500). Each refusal is made text once here.
pub(crate) fn run_post_handler(
    p: &ContentPorts,
    user: Option<u64>,
    post: &Post,
    action: PostAction,
) -> Result<(), AdminError> {
    let h = p.helpers.as_ref();
    let refused =
        |code: &str, message: String, status: u16| text_error(p, error(code, message, status));
    let failed = |message: &str| refused("admin_post_handler_failed", h.translate(message), 500);
    let id = i64::try_from(post.id.0).unwrap_or(i64::MAX);

    if h.post_type(post.post_type.as_str()).is_none() {
        return Err(refused(
            "admin_post_handler_invalid_type",
            h.translate("Invalid post type."),
            400,
        ));
    }

    if !p.identity.can(user, "delete_post", &[Value::Int(id)]) {
        return Err(refused(
            "admin_post_handler_forbidden",
            h.translate(action.refused()),
            403,
        ));
    }

    let writes = require(&p.post_writes, "posts")?;
    let reference = || PostArg::Ref(PostRef::Id(post.id));
    match action {
        PostAction::Trash => {
            let locks = require(&p.post_locks, "post-editing")?;
            let users = require(&p.users, "users")?;
            // `if ( $user_id )`: user 0 holds no lock.
            if let Some(holder) = locks
                .check(id)
                .or_else(|_| port_failed(p))?
                .filter(|holder| *holder != 0)
            {
                // A user who is gone is `false`, whose property PHP reads as null: printed empty (R-7A7).
                let name = users
                    .user_by(UserField::Id, holder.to_string().as_bytes())
                    .or_else(|_| port_failed(p))?
                    .map(|user| String::from_utf8_lossy(&user.display_name).into_owned())
                    .unwrap_or_default();
                let template =
                    h.translate("You cannot move this item to the Trash. %s is currently editing.");
                // A translation is a format a `gettext` filter may supply: PHP's `sprintf()`, whose throw leaves
                // the handler as a fatal.
                let message = p.helpers.sprintf(&template, &[Value::from(name.as_str())]);
                checked(p, Ok(()))?;
                return Err(refused("admin_post_handler_locked", message, 409));
            }
            if !returned(&writes.trash(reference()).or_else(|_| port_failed(p))?) {
                return Err(failed("Error in moving the item to Trash."));
            }
        }
        PostAction::Untrash => {
            if !returned(&writes.untrash(reference()).or_else(|_| port_failed(p))?) {
                return Err(failed("Error in restoring the item from Trash."));
            }
        }
        PostAction::Delete => {
            if post.post_type.as_str() == "attachment" {
                let attachments = require(&p.attachments, "media")?;
                let force = !attachments.media_trash();
                if !attachments
                    .delete(post.id.0, force)
                    .or_else(|_| port_failed(p))?
                {
                    return Err(failed("Error in deleting the attachment."));
                }
            } else if !returned(&writes.delete(id, true).or_else(|_| port_failed(p))?) {
                return Err(failed("Error in deleting the item."));
            }
        }
    }
    Ok(())
}

/// An action the route's pattern would not have routed.
fn unrouted(p: &ContentPorts) -> AdminError {
    error(
        "admin_post_handler_invalid",
        p.helpers.translate("The post action is not valid."),
        400,
    )
}

//! `POST comments/{id}/reply`: the controller's `create_reply_permissions_check()` (`wp_admin_can_reply_to_comment()`)
//! and `create_reply()`, over `wp_admin_reply_to_comment()`: the classic reply form's "Reply" (and, for a comment
//! awaiting moderation, "Approve and Reply"), as `wp_ajax_replyto_comment()`.
//!
//! The write is not wrapped in `WriteScope` (Ruling C3); its `WP_Error` is answered as the controller returns it, with
//! no text pass. With `comments` unbound the route answers 401, then 501: its 403 needs the comment's post (C2).
//!
//! Patterns: Transaction Script ([`reply_to_comment`], over `Posts`, `Users`, `Comments` and `CommentWrites`);
//! Strategy (the answer through the screen's builder, [`crate::answer::answer`]).

use speedyspec_admin_content::errors::{internal, port_failed, require};
use speedyspec_admin_content::{ContentPorts, ContentPortsFactory, php_string};
use speedyspec_admin_contracts::{AdminCall, AdminError, AdminReply, PlainRouteHandler};
use speedyspec_admin_shell::errors::error;
use speedyspec_operation_contracts::Value;
use speedyspec_php_serialize::{PhpKey, PhpValue};
use speedyspec_wp_comments_contracts::{Comment, CommentWriteError, SetStatus};
use speedyspec_wp_posts_contracts::{Filter, Post, PostId, PostRef, Posts};
use speedyspec_wp_users_contracts::UserField;

use crate::answer::{AnswerArgs, answer, answer_args};
use crate::args::{CommentRoute, parse};
use crate::permissions::{cannot, get_comment};
use crate::refused::{Refusal, add_status};

/// What `wp_admin_reply_to_comment()` answers: the reply, its post (the parent's) and whether the parent was approved
/// now (`parentApproved`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Replied {
    pub id: u64,
    pub post_id: u64,
    pub parent_approved: bool,
}

fn int(id: u64) -> Value {
    Value::Int(i64::try_from(id).unwrap_or(i64::MAX))
}

fn php_int(id: u64) -> PhpValue {
    PhpValue::Int(i64::try_from(id).unwrap_or(i64::MAX))
}

/// `wp_slash()` of one string field (`addslashes()` on its bytes: a backslash before `'`, `"` and `\`, NUL as `\0`).
fn slashed(bytes: &[u8]) -> PhpValue {
    let mut out = Vec::with_capacity(bytes.len());
    for &b in bytes {
        match b {
            b'\'' | b'"' | b'\\' => out.extend_from_slice(&[b'\\', b]),
            0 => out.extend_from_slice(b"\\0"),
            _ => out.push(b),
        }
    }
    PhpValue::Str(out)
}

/// PHP's `trim( $s )`: the default characters, `" \t\n\r\0\x0B"`, from both ends.
fn php_trim(s: &str) -> &str {
    s.trim_matches([' ', '\t', '\n', '\r', '\0', '\x0B'])
}

/// `get_post( $post_id )` of the parent's post, kept only when the user may `edit_post` it, as both
/// `wp_admin_can_reply_to_comment()` and `wp_admin_reply_to_comment()` ask: no capability is asked of a post that does
/// not exist.
fn post_to_reply(
    p: &ContentPorts,
    posts: &dyn Posts,
    user: Option<u64>,
    parent: &Comment,
) -> Result<Option<Post>, AdminError> {
    let post_id = parent.post_id;
    let post = posts
        .get(PostRef::Id(PostId(post_id)), Filter::Raw)
        .or_else(|_| port_failed(p))?;
    Ok(post.filter(|_| p.identity.can(user, "edit_post", &[int(post_id)])))
}

/// `wp_admin_can_reply_to_comment( $comment )`: the comment's post exists and the user may `edit_post` it. The post
/// needs `posts` (501 unbound).
pub fn can_reply(
    p: &ContentPorts,
    user: Option<u64>,
    parent: &Comment,
) -> Result<bool, AdminError> {
    let posts = require(&p.posts, "posts")?;
    Ok(post_to_reply(p, posts.as_ref(), user, parent)?.is_some())
}

/// The refusal of a reply the user may not make: `rest_cannot_reply` "Sorry, you are not allowed to edit this post.",
/// 403 signed in (401 signed out).
fn cannot_reply(p: &ContentPorts, user: Option<u64>) -> AdminError {
    cannot(
        p,
        user,
        "rest_cannot_reply",
        "Sorry, you are not allowed to edit this post.",
    )
}

/// `wp_admin_reply_to_comment( $comment, $content )`, step for step:
///
/// 1. the post and `edit_post` again (`rest_cannot_reply`);
/// 2. a post status that is empty, `draft`, `pending` or `trash`: 400 `rest_comment_draft_post`;
/// 3. `wp_get_current_user()` (the caller, looked up in `Users`) that does not exist: 401
///    `rest_comment_login_required`;
/// 4. `trim( $content )` empty: 400 `rest_comment_content_invalid`;
/// 5. a parent awaiting moderation (`comment_approved` `'0'`) needs `edit_comment` on it (`rest_cannot_edit`), and is
///    approved (`wp_set_comment_status( $comment, 'approve' )`; `parent_approved` is what it answers);
/// 6. `wp_new_comment( wp_slash( $commentdata ), true )`: its `WP_Error` answers its code and message with status 400;
///    0, or an id `get_comment()` cannot find, 500 `rest_comment_failed_create`.
///
/// Every port it calls is resolved first (501 `posts`, `users`, `comments`), so nothing is written for an unbound one.
pub fn reply_to_comment(
    p: &ContentPorts,
    user: Option<u64>,
    parent: &Comment,
    content: &str,
) -> Result<Replied, Refusal> {
    let posts = require(&p.posts, "posts")?;
    let users = require(&p.users, "users")?;
    let comments = require(&p.comments, "comments")?;
    let writes = require(&p.comment_writes, "comments")?;

    let post_id = parent.post_id;
    let Some(post) = post_to_reply(p, posts.as_ref(), user, parent)? else {
        return Err(cannot_reply(p, user).into());
    };

    // `empty( $post->post_status )`: `''` and `'0'` are empty.
    if matches!(
        post.status.as_str(),
        "" | "0" | "draft" | "pending" | "trash"
    ) {
        return Err(error(
            "rest_comment_draft_post",
            p.helpers
                .translate("You cannot reply to a comment on a draft post."),
            400,
        )
        .into());
    }

    let current = match user {
        Some(id) if id > 0 => users
            .user_by(UserField::Id, id.to_string().as_bytes())
            .or_else(|_| port_failed(p))?,
        _ => None,
    };
    let Some(current) = current else {
        return Err(error(
            "rest_comment_login_required",
            p.helpers
                .translate("Sorry, you must be logged in to reply to a comment."),
            401,
        )
        .into());
    };

    let content = php_trim(content);
    if content.is_empty() {
        return Err(error(
            "rest_comment_content_invalid",
            p.helpers.translate("Please type your comment text."),
            400,
        )
        .into());
    }

    let mut parent_approved = false;
    // Automatically approve the parent comment, as "Approve and Reply".
    if parent.approved == "0" {
        if !p.identity.can(user, "edit_comment", &[int(parent.id)]) {
            return Err(cannot(
                p,
                user,
                "rest_cannot_edit",
                "Sorry, you are not allowed to edit this comment.",
            )
            .into());
        }
        parent_approved = match writes.set_status(parent.id, SetStatus::Approve, false) {
            Ok(approved) => approved,
            // Without `$wp_error`, `wp_set_comment_status()` gives `false`, never a `WP_Error`.
            Err(CommentWriteError::Refused { .. }) => false,
            Err(_) => return Ok(port_failed(p)?),
        };
    }

    let key = |name: &str| PhpKey::Str(name.as_bytes().to_vec());
    let user_id = u64::try_from(current.id.0).unwrap_or(0);
    let data = PhpValue::Array(vec![
        (key("comment_post_ID"), php_int(post_id)),
        (key("comment_author"), slashed(&current.display_name)),
        (key("comment_author_email"), slashed(&current.email)),
        (key("comment_author_url"), slashed(&current.url)),
        (key("comment_content"), slashed(content.as_bytes())),
        (key("comment_type"), slashed(b"comment")),
        (key("comment_parent"), php_int(parent.id)),
        (key("user_id"), php_int(user_id)),
    ]);

    let reply_id = match writes.insert_new(data) {
        Ok(id) => id,
        // `$comment_id->add_data( array( 'status' => 400 ) )`: the error's own data becomes `additional_data`.
        Err(CommentWriteError::Refused {
            code,
            message,
            data,
            ..
        }) => {
            return Err(add_status(&code, message, &data, 400));
        }
        Err(_) => return Ok(port_failed(p)?),
    };
    let found = if reply_id > 0 {
        comments.get(reply_id).or_else(|_| port_failed(p))?
    } else {
        None
    };
    if found.is_none() {
        return Err(error(
            "rest_comment_failed_create",
            p.helpers.translate("Creating comment failed."),
            500,
        )
        .into());
    }

    Ok(Replied {
        id: reply_id,
        post_id,
        parent_approved,
    })
}

/// `$answer['parent'] = array( 'id' => .., 'approved' => .., 'row' => $answer['parentRow'] ?? null )`, then
/// `unset( $answer['parentRow'] )`, on whatever the screen's builder answered. `None` where PHP throws: the builder
/// answered a scalar that cannot take an offset (a plugin's only; the core builders answer arrays).
fn with_parent(answer: Value, parent: &Comment, approved: bool) -> Option<Value> {
    let mut map = match answer {
        Value::Map(map) => map,
        // `null` and `false` become an array; a list keeps its integer keys.
        Value::Null | Value::Bool(false) => Default::default(),
        Value::List(items) => items
            .into_iter()
            .enumerate()
            .map(|(i, item)| (i.to_string(), item))
            .collect(),
        _ => return None,
    };
    let row = map
        .get("parentRow")
        .filter(|row| !matches!(row, Value::Null))
        .cloned()
        .unwrap_or(Value::Null);
    map.insert(
        "parent".to_owned(),
        Value::map([
            ("id", int(parent.id)),
            ("approved", Value::Bool(approved)),
            ("row", row),
        ]),
    );
    map.shift_remove("parentRow");
    Some(Value::Map(map))
}

/// `comments/{id}/reply` POST: the arguments (400: `content` required; `screen` one of the builders'),
/// `create_reply_permissions_check()` (401, then the comment: 501 `comments` unbound, 404; then 501 `posts` unbound and
/// `wp_admin_can_reply_to_comment()`, 403 `rest_cannot_reply`), the write's ports (501 `comments`, `users`), the
/// comment read again, [`reply_to_comment`], then the screen's answer for the reply, with `parent` in place of
/// `parentRow`, 201.
pub(crate) struct CreateReply {
    pub(crate) ports: ContentPortsFactory,
}

impl PlainRouteHandler for CreateReply {
    fn handle(&self, call: &AdminCall) -> Result<AdminReply, AdminError> {
        create_reply(&(self.ports)(), call)
    }
}

/// The handler of [`CreateReply`].
pub fn create_reply(p: &ContentPorts, call: &AdminCall) -> Result<AdminReply, AdminError> {
    let args = match parse(p, call, CommentRoute::Reply) {
        Ok(args) => args,
        Err(reply) => return Ok(reply),
    };
    // `(string) $request['content']`: a required string by now.
    let content = args.get("content").map(php_string).unwrap_or_default();

    // `create_reply_permissions_check()`.
    let comment = get_comment(p, call)?;
    if !can_reply(p, call.user, &comment)? {
        return Err(cannot_reply(p, call.user));
    }

    // Every port the reply calls, before anything changes.
    require(&p.comment_writes, "comments")?;
    require(&p.users, "users")?;

    // `create_reply()` reads the comment again, as the permission callback did.
    let parent = get_comment(p, call)?;
    let replied = match reply_to_comment(p, call.user, &parent, &content) {
        Ok(replied) => replied,
        Err(refusal) => return refusal.answer(),
    };

    let (_, list, referer) = answer_args(call);
    let built = answer(
        p,
        call,
        AnswerArgs {
            id: replied.id,
            post_id: parent.post_id,
            changed: true,
            action: "reply".to_owned(),
            list,
            parent_id: parent.id,
            referer,
        },
    )?;
    // A plugin's builder that answered a scalar: PHP's `Error` on the offset write, which the REST server answers 500.
    let body = with_parent(built, &parent, replied.parent_approved).ok_or_else(|| internal(p))?;
    Ok(AdminReply {
        status: 201,
        body,
        headers: Vec::new(),
    })
}

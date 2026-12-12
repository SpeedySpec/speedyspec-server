//! The Quick Draft: `wp_admin_save_dashboard_quick_draft()` ([`save_dashboard_quick_draft`]), the shared save
//! `wp_admin_save_quick_draft()` ([`save_quick_draft`]) and its `_wp_admin_prepare_quick_draft()`
//! ([`prepare_quick_draft`]), the next auto-draft `_wp_admin_dashboard_quick_draft_post()` ([`quick_draft_post`]) and
//! the drafts list `wp_admin_get_dashboard_drafts()` ([`dashboard_drafts`]).
//!
//! The post is saved with `edit_post()` (the `PostEditing` facade, whose own hooks fire inside), given the fields
//! slashed as `$_POST` is; the reference wraps the save in no write bracket (`$_POST` is left alone). No screen is
//! entered and no admin hook fires: the only hook the route fires itself is `dashboard_recent_drafts_query_args`.
//!
//! Pattern: Transaction Script (one function per reference function); Value Object ([`QuickDraftFields`]).

use speedyspec_admin::text::sprintf;
use speedyspec_admin_content::errors::{checked, failed, port_failed, require};
use speedyspec_admin_content::{ContentHelpers, ContentPorts, php_int, php_value, wp_slash};
use speedyspec_admin_contracts::AdminError;
use speedyspec_admin_shell::errors::error;
use speedyspec_operation_contracts::Value;
use speedyspec_php_serialize::{PhpKey, PhpValue};
use speedyspec_wp_posts_contracts::{EditRefused, Filter, Post, PostId, PostRef};

use crate::text::{dashboard_path, dashboard_text};

/// The user option the Quick Draft's auto-draft is kept in.
pub const LAST_POST_OPTION: &str = "dashboard_quick_press_last_post_id";

/// The error code of an empty Quick Draft, which the route answers as a notice.
const EMPTY: &str = "quick_draft_empty";

/// What `_wp_admin_prepare_quick_draft()` gives: its `WP_Error` for an empty title and content, or the fields set
/// over the saved data (`content` only when the content is wrapped in a Paragraph block).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum QuickDraftFields {
    Empty,
    Fields {
        comment_status: String,
        ping_status: String,
        content: Option<String>,
    },
}

/// PHP's `trim()`: spaces, tabs, line ends, NUL and vertical tabs off both ends.
fn php_trim(text: &str) -> &str {
    text.trim_matches([' ', '\t', '\n', '\r', '\0', '\x0b'])
}

/// PHP's `empty()` of a string: `''` or `'0'`.
fn empty(text: &str) -> bool {
    text.is_empty() || text == "0"
}

/// `_wp_admin_prepare_quick_draft( $post, $title, $content )`: the type's default comment and ping statuses (their
/// filter fires first, whatever follows); [`QuickDraftFields::Empty`] when the trimmed title and content are both
/// empty to PHP (`''` or `'0'`); otherwise the trimmed content wrapped in a Paragraph block, its line ends `<br />`,
/// when the block editor is used for the type, the content is not empty and has no Paragraph block yet.
pub fn prepare_quick_draft(
    h: &dyn ContentHelpers,
    post_type: &str,
    title: &str,
    content: &str,
) -> QuickDraftFields {
    let comment_status = h.default_comment_status(post_type, "comment");
    let ping_status = h.default_comment_status(post_type, "pingback");

    let title = php_trim(title);
    let content = php_trim(content);
    if empty(title) && empty(content) {
        return QuickDraftFields::Empty;
    }

    let content = (h.use_block_editor_for_post_type(post_type)
        && !empty(content)
        && !content.contains("<!-- wp:paragraph -->"))
    .then(|| {
        format!(
            "<!-- wp:paragraph -->{}<!-- /wp:paragraph -->",
            // `str_replace( array( "\r\n", "\r", "\n" ), '<br />', ... )`: each pair first, then the lone ends.
            content
                .replace("\r\n", "<br />")
                .replace(['\r', '\n'], "<br />")
        )
    });
    QuickDraftFields::Fields {
        comment_status,
        ping_status,
        content,
    }
}

/// `wp_admin_save_quick_draft( $post->ID, $title, $content )`: the user may edit the post (403
/// `quick_draft_cannot_edit`), the fields are prepared ([`prepare_quick_draft`]), and the post is saved with
/// `edit_post()` given `post_ID`, `post_type`, `post_title`, `content` (both untrimmed), then the prepared fields,
/// slashed. A die in the save answers `wp_die` with its message and status; a `WP_Error` its own code (500 without a
/// status). `post` is the one the route read: the reference reads it again, from the cache.
pub fn save_quick_draft(
    p: &ContentPorts,
    user: u64,
    post: &Post,
    title: &str,
    content: &str,
) -> Result<QuickDraftFields, AdminError> {
    let editing = require(&p.post_editing, "post-editing")?;
    let id = i64::try_from(post.id.0).unwrap_or(i64::MAX);
    let post_type = post.post_type.as_str();

    if !p.identity.can(Some(user), "edit_post", &[Value::Int(id)]) {
        let message = if post_type == "page" {
            "Sorry, you are not allowed to edit this page."
        } else {
            "Sorry, you are not allowed to edit this post."
        };
        // `rest_authorization_required_code()`: the user is signed in.
        return Err(error(
            "quick_draft_cannot_edit",
            p.helpers.translate(message),
            403,
        ));
    }

    let fields = prepare_quick_draft(p.helpers.as_ref(), post_type, title, content);
    // A `get_default_comment_status` or `use_block_editor_for_post_type` filter that died or threw ends the
    // request here, before the save, as it would in PHP.
    checked(p, Ok(()))?;
    let QuickDraftFields::Fields {
        comment_status,
        ping_status,
        content: wrapped,
    } = &fields
    else {
        return Ok(fields);
    };

    // `wp_slash( array_merge( array( post_ID, post_type, post_title, content ), $fields ) )`: `content` keeps its
    // place when the wrapped content replaces it; the id stays an integer.
    let key = |k: &str| PhpKey::Str(k.as_bytes().to_vec());
    let slashed = |v: &str| PhpValue::Str(wp_slash(v).into_bytes());
    let data = PhpValue::Array(vec![
        (key("post_ID"), PhpValue::Int(id)),
        (key("post_type"), slashed(post_type)),
        (key("post_title"), slashed(title)),
        (
            key("content"),
            slashed(wrapped.as_deref().unwrap_or(content)),
        ),
        (key("comment_status"), slashed(comment_status)),
        (key("ping_status"), slashed(ping_status)),
    ]);
    match editing.edit_post(data) {
        Ok(_) => Ok(fields),
        Err(EditRefused::Died { message, status }) => Err(error("wp_die", message, status)),
        Err(EditRefused::Error {
            code,
            message,
            status,
        }) => Err(error(&code, message, status.unwrap_or(500))),
    }
}

/// `wp_admin_save_dashboard_quick_draft( $title, $content, $post_id )`: the auto-draft (`post_id`, else the user
/// option's) must be the user's own `post` auto-draft (400 `rest_quick_draft_invalid_post`); it is saved
/// ([`save_quick_draft`]); an empty title and content is an error notice, not an error. The answer: `notice`,
/// `drafts` ([`dashboard_drafts`]) and the next auto-draft's `postId` ([`quick_draft_post`]).
pub fn save_dashboard_quick_draft(
    p: &ContentPorts,
    user: u64,
    title: &str,
    content: &str,
    post_id: i64,
) -> Result<Value, AdminError> {
    let posts = require(&p.posts, "posts")?;

    let post_id = if post_id == 0 {
        php_int(&p.helpers.get_user_option(LAST_POST_OPTION))
    } else {
        post_id
    };
    // A `get_user_option` filter that died or threw.
    checked(p, Ok(()))?;
    let post = match u64::try_from(post_id).ok().filter(|id| *id > 0) {
        Some(id) => posts
            .get(PostRef::Id(PostId(id)), Filter::Raw)
            .or_else(|_| port_failed(p))?,
        None => None,
    };
    let Some(post) = post.filter(|post| {
        post.status.as_str() == "auto-draft"
            && post.post_type.as_str() == "post"
            && post.author == user
    }) else {
        return Err(error(
            "rest_quick_draft_invalid_post",
            p.helpers
                .translate("Unable to submit this form, please refresh and try again."),
            400,
        ));
    };

    let notice = match save_quick_draft(p, user, &post, title, content) {
        Ok(QuickDraftFields::Fields { .. }) => notice(
            "success",
            p.helpers.translate("Draft created successfully."),
        ),
        Ok(QuickDraftFields::Empty) => notice(
            "error",
            p.helpers
                .translate("Cannot create a draft post with empty title and content."),
        ),
        // `'quick_draft_empty' !== $saved->get_error_code()`: whatever gives that code is a notice.
        Err(AdminError::Handler { code, message, .. }) if code == EMPTY => notice("error", message),
        Err(refused) => return Err(refused),
    };

    let drafts = dashboard_drafts(p, user)?;
    let next = quick_draft_post(p, user)?;
    Ok(Value::map([
        ("notice", notice),
        ("drafts", drafts),
        ("postId", Value::Int(next)),
    ]))
}

fn notice(kind: &str, message: String) -> Value {
    Value::map([
        ("type", Value::from(kind)),
        ("message", Value::from(message)),
    ])
}

/// `_wp_admin_dashboard_quick_draft_post()`: the user's last auto-draft (the user option) while it is one; otherwise
/// a new one (`get_default_post_to_edit( 'post', true )`), kept in the option, except, when there was none, for a
/// user who does not belong to the site (a super admin). `$GLOBALS['post_ID']` is set to it.
pub fn quick_draft_post(p: &ContentPorts, user: u64) -> Result<i64, AdminError> {
    let posts = require(&p.posts, "posts")?;
    let editing = require(&p.post_editing, "post-editing")?;
    let id_of = |post: &Post| i64::try_from(post.id.0).unwrap_or(i64::MAX);
    let create = || {
        editing
            .default_post_to_edit("post", true)
            .map(|object| id_of(&object.post))
            .or_else(|_| port_failed(p))
    };

    let last = php_int(&p.helpers.get_user_option(LAST_POST_OPTION));
    checked(p, Ok(()))?;
    let id = if last != 0 {
        let post = match u64::try_from(last) {
            Ok(id) => posts
                .get(PostRef::Id(PostId(id)), Filter::Raw)
                .or_else(|_| port_failed(p))?,
            // `get_post()` of a negative id is `null`.
            Err(_) => None,
        };
        match post.filter(|post| post.status.as_str() == "auto-draft") {
            Some(post) => id_of(&post),
            None => {
                let id = create()?;
                p.helpers
                    .update_user_option(user, LAST_POST_OPTION, &Value::Int(id));
                id
            }
        }
    } else {
        let id = create()?;
        // Don't create an option if this is a super admin who does not belong to this site.
        if p.helpers.is_member_of_current_blog(user) {
            p.helpers
                .update_user_option(user, LAST_POST_OPTION, &Value::Int(id));
        }
        id
    };
    p.helpers.set_post_id_global(id);
    checked(p, Ok(id))
}

/// A post's `ID`, as a query returned it: an integer, or a numeric string as a plugin may leave it; 0 without one.
pub(crate) fn row_id(post: &PhpValue) -> i64 {
    match property(post, "ID") {
        Some(PhpValue::Int(id)) => *id,
        Some(PhpValue::Str(id)) => php_int(&Value::from(String::from_utf8_lossy(id).as_ref())),
        _ => 0,
    }
}

/// A property of a post `get_posts()` returned (a `WP_Post`, or an array as a plugin may leave it).
fn property<'a>(post: &'a PhpValue, name: &str) -> Option<&'a PhpValue> {
    let props = match post {
        PhpValue::Object { properties, .. } => properties,
        PhpValue::Array(items) => items,
        _ => return None,
    };
    speedyspec_php_serialize::semantics::get(props, name)
}

/// `wp_admin_get_dashboard_drafts()`: the user's drafts (`dashboard_recent_drafts_query_args` over the reference's
/// query, then `get_posts()`), the first three as `{id, title, url, ariaLabel, date, isoDate, excerpt}`, and
/// `viewAll` (`edit.php?post_status=draft`) when there are more than three, else `null`.
pub fn dashboard_drafts(p: &ContentPorts, user: u64) -> Result<Value, AdminError> {
    let query = require(&p.post_query, "posts")?;
    let h = p.helpers.as_ref();

    let args = Value::map([
        ("post_type", Value::from("post")),
        ("post_status", Value::from("draft")),
        (
            "author",
            Value::Int(i64::try_from(user).unwrap_or(i64::MAX)),
        ),
        ("posts_per_page", Value::Int(4)),
        ("orderby", Value::from("modified")),
        ("order", Value::from("DESC")),
    ]);
    let args = p
        .hooks
        .apply_filters("dashboard_recent_drafts_query_args", &[args])
        .map_err(|failure| failed(p, failure))?;
    let drafts = query
        .get_posts(php_value(&args))
        .or_else(|_| port_failed(p))?;
    checked(p, Ok(()))?;
    let drafts = match drafts {
        PhpValue::Array(items) => items.into_iter().map(|(_, post)| post).collect(),
        _ => Vec::new(),
    };

    let draft_length = php_int(&Value::from(h.translate_with_context("10", "draft_length")));
    let mut items = Vec::with_capacity(3);
    for draft in drafts.iter().take(3) {
        let id = row_id(draft);
        let content = match property(draft, "post_content") {
            Some(PhpValue::Str(text)) => String::from_utf8_lossy(text).into_owned(),
            _ => String::new(),
        };
        // `_draft_or_post_title()` and the template tags read the post by its id.
        let post_id = u64::try_from(id).unwrap_or(0);
        let title = h.draft_or_post_title(post_id);
        let link = h.edit_post_link(post_id, "display").unwrap_or_default();
        items.push(Value::map([
            ("id", Value::Int(id)),
            ("title", Value::from(dashboard_text(h, &title))),
            (
                "url",
                Value::from(dashboard_path(h, p.multisite, &dashboard_text(h, &link))),
            ),
            (
                "ariaLabel",
                Value::from(dashboard_text(
                    h,
                    &sprintf(&h.translate("Edit &#8220;%s&#8221;"), &[&title]),
                )),
            ),
            (
                "date",
                Value::from(h.post_time(post_id, &h.translate("F j, Y"))),
            ),
            ("isoDate", Value::from(h.post_time(post_id, "c"))),
            (
                "excerpt",
                Value::from(dashboard_text(h, &h.trim_words(&content, draft_length))),
            ),
        ]));
    }
    let view_all = if drafts.len() > 3 {
        Value::from("edit.php?post_status=draft")
    } else {
        Value::Null
    };
    checked(
        p,
        Ok(Value::map([
            ("items", Value::List(items)),
            ("viewAll", view_all),
        ])),
    )
}

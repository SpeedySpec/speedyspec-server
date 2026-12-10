//! `GET comments`: the controller's `get_items()` over `wp_admin_get_comments_list()`, the Comments list as the
//! classic `edit-comments.php` shows it, and the list-page pieces the `edit-comments` answer builder shares with it:
//! the transient arguments (`_wp_admin_comments_transient_args()`), the list's path (`_wp_admin_comments_list_path()`)
//! and its title (`_wp_admin_comments_list_title()`).
//!
//! The order is the reference's: the arguments (the REST server's validation), the permission (`check_list`), the list
//! mode stored (`_wp_admin_comments_store_list_mode()`, index R7), then one `ListTables` build in the `edit-comments`
//! screen and the parts Rust builds around it.
//!
//! The table builds, inside its screen, what the reference's table callback builds there, asked in its order: the
//! rows (`items`), the views, the extra rows, the title, the pagination, the menu counts, the columns and caption,
//! the view and mode the prepared table set (`commentStatus`, `mode`), the messages, the heading, the classes, the
//! bulk actions, the filters, the search box, the reply form, the hotkeys and the screen options. Rust builds the
//! query and the no-items text, and, as the fallback when the table is unbound or did not answer one, the title, the
//! menu counts, the messages, the heading, the reply form and the hotkeys.
//!
//! With `list-tables` unbound the route answers the frame (the table's twelve parts `null`) with `"unavailable":
//! ["list-tables"]` (Ruling C7); `comments`, `users` and (for the heading's post) `posts` join it when unbound.
//!
//! Patterns: Transaction Script (each function after its reference function); Facade (`ListTables`, the classic
//! `WP_Comments_List_Table` behind one call); Value Object (`ScalarQuery`).

use speedyspec_admin::text::{list_table_text, sprintf, urlencode};
use speedyspec_admin_content::comments::dashboard_path;
use speedyspec_admin_content::errors::{checked, internal, port_failed};
use speedyspec_admin_content::{
    ContentPorts, ContentPortsFactory, ScalarQuery, integer_key, php_int, php_string,
};
use speedyspec_admin_contracts::{
    AdminCall, AdminError, AdminReply, PlainRouteHandler, with_unavailable,
};
use speedyspec_admin_shell::errors::error;
use speedyspec_operation_contracts::Value;
use speedyspec_wp_list_tables_contracts::{ListPart, ListRequest, ListTable};
use speedyspec_wp_posts_contracts::{PostId, PostRef};
use speedyspec_wp_users_contracts::{UserId, UserProfiles};

use crate::args::{CommentRoute, parse};
use crate::builders::int;
use crate::permissions::check_list;

/// `_wp_admin_comments_transient_args()`: the message arguments of the last action
/// (`_wp_admin_comments_message_args()`), the classic nonces and the hotkeys flags.
pub const TRANSIENT_ARGS: &[&str] = &[
    "trashed",
    "untrashed",
    "deleted",
    "spammed",
    "unspammed",
    "approved",
    "unapproved",
    "ids",
    "error",
    "same",
    "_wpnonce",
    "_wp_http_referer",
    "hotkeys_highlight_first",
    "hotkeys_highlight_last",
];

/// The views `WP_Comments_List_Table::prepare_items()` accepts; any other is `all`.
const VIEWS: [&str; 6] = ["all", "mine", "moderated", "approved", "spam", "trash"];

/// The reply form's Quicktags buttons, as `wp_comment_reply()` starts its editor.
const REPLY_BUTTONS: &str = "strong,em,link,block,del,ins,img,ul,ol,li,code,close";

/// `_wp_admin_comments_list_path( $query )`: `edit-comments.php`, with the query (`build_query( urlencode_deep() )`:
/// the values encoded, the keys as they are) when there is one.
pub fn list_path(query: &ScalarQuery) -> String {
    if query.is_empty() {
        return "edit-comments.php".to_owned();
    }
    let pairs: Vec<String> = query
        .0
        .iter()
        .map(|(key, value)| format!("{key}={}", urlencode(value)))
        .collect();
    format!("edit-comments.php?{}", pairs.join("&"))
}

/// `_wp_admin_comments_list_title( $post_id )`: "Comments (N)" or "Comments", and with a post "Comments (N) on
/// “X”" or "Comments on “X”", made text (`_wp_admin_list_table_text()`). `None` when the `comments` area is unbound.
pub fn list_title(p: &ContentPorts, post_id: u64) -> Result<Option<String>, AdminError> {
    let Some(comments) = &p.comments else {
        return Ok(None);
    };
    let h = p.helpers.as_ref();
    let title = if post_id > 0 {
        let counts = comments.counts(Some(post_id)).or_else(|_| port_failed(p))?;
        let post_title = h.html_excerpt(&h.draft_or_post_title(post_id), 50, "&hellip;");
        if counts.moderated > 0 {
            sprintf(
                &h.translate("Comments (%1$s) on &#8220;%2$s&#8221;"),
                &[&h.number_format_i18n(counts.moderated), &post_title],
            )
        } else {
            sprintf(&h.translate("Comments on &#8220;%s&#8221;"), &[&post_title])
        }
    } else {
        let counts = comments.counts(None).or_else(|_| port_failed(p))?;
        if counts.moderated > 0 {
            sprintf(
                &h.translate("Comments (%s)"),
                &[&h.number_format_i18n(counts.moderated)],
            )
        } else {
            h.translate("Comments")
        }
    };
    Ok(Some(list_table_text(h, &title)))
}

/// `get_items()`'s query: the request's query parameters with string keys (PHP stores a decimal key as an integer),
/// without the REST API's own (`rest_route` and those starting `_`), then `_wp_admin_comments_scalar_query()`: the
/// scalar values as strings (`true` as `"1"`, `false` as `""`), arrays and `null` left out.
pub fn list_query(call: &AdminCall) -> ScalarQuery {
    let kept = call
        .query
        .iter()
        .filter(|(name, _)| {
            integer_key(name).is_none() && name.as_str() != "rest_route" && !name.starts_with('_')
        })
        .map(|(name, value)| (name.as_str(), value.clone()));
    ScalarQuery::from_list(&Value::map(kept))
}

/// `(int) $query[ $key ]`, 0 without it.
fn int_arg(q: &ScalarQuery, key: &str) -> i64 {
    q.get(key).map_or(0, |v| php_int(&Value::from(v)))
}

/// `user` as the users contracts name it.
fn user_id(user: u64) -> UserId {
    UserId(i64::try_from(user).unwrap_or(i64::MAX))
}

/// The query's `mode` as `WP_Comments_List_Table::prepare_items()` reads it: `None` when PHP finds it empty (absent,
/// `""` or `"0"`), else `excerpt` or `list`.
fn query_mode(q: &ScalarQuery) -> Option<&'static str> {
    match q.get("mode") {
        None | Some("" | "0") => None,
        Some("excerpt") => Some("excerpt"),
        Some(_) => Some("list"),
    }
}

/// `get_user_setting( 'posts_list_mode', 'list' )` for `user`.
fn user_mode(
    p: &ContentPorts,
    profiles: &dyn UserProfiles,
    user: u64,
) -> Result<String, AdminError> {
    let stored = profiles
        .user_setting(user_id(user), "posts_list_mode")
        .or_else(|_| port_failed(p))?;
    Ok(stored.unwrap_or_else(|| "list".to_owned()))
}

/// `_wp_admin_comments_store_list_mode( $query )`: a `mode` that differs from the user's `posts_list_mode` setting
/// (default `list`) is stored (`wp_admin_set_list_mode()`). `false`, with nothing read or stored, when the `users`
/// area is unbound; `true` otherwise.
pub fn store_list_mode(p: &ContentPorts, user: u64, q: &ScalarQuery) -> Result<bool, AdminError> {
    let Some(profiles) = &p.profiles else {
        return Ok(false);
    };
    let Some(mode) = query_mode(q) else {
        return Ok(true);
    };
    if user_mode(p, profiles.as_ref(), user)? != mode {
        // wp_admin_set_list_mode(): `mode` is `list` or `excerpt` here.
        profiles
            .set_user_setting(user_id(user), "posts_list_mode", Some(mode))
            .or_else(|_| port_failed(p))?;
    }
    Ok(true)
}

/// The list mode the prepared table sets (`global $mode`), when the table did not answer it: the query's, else the
/// user's (`list` with `users` unbound).
fn fallback_mode(p: &ContentPorts, user: u64, q: &ScalarQuery) -> Result<String, AdminError> {
    if let Some(mode) = query_mode(q) {
        return Ok(mode.to_owned());
    }
    match &p.profiles {
        Some(profiles) => user_mode(p, profiles.as_ref(), user),
        None => Ok("list".to_owned()),
    }
}

/// The view the prepared table sets (`global $comment_status`), when the table did not answer it.
fn fallback_status(q: &ScalarQuery) -> String {
    match q.get("comment_status") {
        Some(status) if VIEWS.contains(&status) => status.to_owned(),
        _ => "all".to_owned(),
    }
}

/// One message: its markup and its undo request.
fn message(markup: String, undo: Value) -> Value {
    Value::map([("markup", Value::from(markup)), ("undo", undo)])
}

/// The count messages, in the reference's order: the query argument, `_n()`'s two forms, the undo's bulk action.
const COUNT_MESSAGES: [(&str, &str, &str, Option<&str>); 6] = [
    (
        "approved",
        "%s comment approved.",
        "%s comments approved.",
        None,
    ),
    (
        "spammed",
        "%s comment marked as spam.",
        "%s comments marked as spam.",
        Some("unspam"),
    ),
    (
        "unspammed",
        "%s comment restored from the spam.",
        "%s comments restored from the spam.",
        None,
    ),
    (
        "trashed",
        "%s comment moved to the Trash.",
        "%s comments moved to the Trash.",
        Some("untrash"),
    ),
    (
        "untrashed",
        "%s comment restored from the Trash.",
        "%s comments restored from the Trash.",
        None,
    ),
    (
        "deleted",
        "%s comment permanently deleted.",
        "%s comments permanently deleted.",
        None,
    ),
];

/// `wp_admin_comments_list_messages( $query )`: `{messages, error}`. The counts of `approved`, `spammed`,
/// `unspammed`, `trashed`, `untrashed` and `deleted`, in that order (`unapproved` shows nothing), Spam and Trash with
/// the bulk route's undo of the query's `ids` (Ruling C1: `ss-admin-api/v1/comments/bulk`); then `same`'s "already"
/// message, which needs the comment (left out with `comments` unbound); `error=1|2`'s error, text, or `null`.
pub fn list_messages(p: &ContentPorts, q: &ScalarQuery) -> Result<Value, AdminError> {
    let h = p.helpers.as_ref();
    let error = match q.get("error").map(|_| int_arg(q, "error")) {
        Some(1) => Value::from(h.translate("Invalid comment ID.")),
        Some(2) => {
            Value::from(h.translate("Sorry, you are not allowed to edit comments on this post."))
        }
        _ => Value::Null,
    };
    let ids: Vec<Value> = q
        .get("ids")
        .unwrap_or("")
        .split(',')
        .map(|id| php_int(&Value::from(id)).unsigned_abs())
        .filter(|id| *id != 0)
        .map(int)
        .collect();
    let undo = |action: &str| {
        Value::map([
            ("method", Value::from("POST")),
            ("route", Value::from("ss-admin-api/v1/comments/bulk")),
            (
                "body",
                Value::map([
                    ("action", Value::from(action)),
                    ("ids", Value::List(ids.clone())),
                ]),
            ),
        ])
    };

    let mut messages = Vec::new();
    for (key, single, plural, undo_action) in COUNT_MESSAGES {
        let n = int_arg(q, key);
        if n <= 0 {
            continue;
        }
        let markup = sprintf(
            &h.translate_plural(single, plural, n.unsigned_abs()),
            &[&n.to_string()],
        );
        messages.push(message(markup, undo_action.map_or(Value::Null, undo)));
    }

    let same = int_arg(q, "same");
    if same > 0
        && let Some(comments) = &p.comments
    {
        let found = comments
            .get(same.unsigned_abs())
            .or_else(|_| port_failed(p))?;
        if let Some(found) = found {
            let link = |path: &str, label: &str| {
                sprintf(
                    " <a href=\"%1$s\">%2$s</a>",
                    &[&h.esc_url(&h.admin_url(path)), &h.translate(label)],
                )
            };
            let edit = format!("comment.php?action=editcomment&c={same}");
            let markup = match found.approved.as_str() {
                "1" => Some(
                    h.translate("This comment is already approved.") + &link(&edit, "Edit comment"),
                ),
                "trash" => Some(
                    h.translate("This comment is already in the Trash.")
                        + &link("edit-comments.php?comment_status=trash", "View Trash"),
                ),
                "spam" => Some(
                    h.translate("This comment is already marked as spam.")
                        + &link(&edit, "Edit comment"),
                ),
                _ => None,
            };
            if let Some(markup) = markup {
                messages.push(message(markup, Value::Null));
            }
        }
    }

    Ok(Value::map([
        ("messages", Value::List(messages)),
        ("error", error),
    ]))
}

/// `_wp_admin_comments_list_url( $url, $admin )`: the URL as the classic list prints it in an `href` (`esc_url()`),
/// its character references decoded, as a path relative to `wp-admin/` for an admin URL; `null` where `esc_url()`
/// refuses it.
fn list_url(p: &ContentPorts, url: &str, admin: bool) -> Value {
    let h = p.helpers.as_ref();
    let escaped = h.esc_url(url);
    if escaped.is_empty() {
        return Value::Null;
    }
    let escaped = list_table_text(h, &escaped);
    Value::from(if admin {
        dashboard_path(p, &escaped)
    } else {
        escaped
    })
}

/// `_wp_admin_comments_list_heading_post( $post_id )`: `null` without a post, else `{id, title, editUrl, viewUrl,
/// viewLabel}`, the last two `null` without a registered post type. The post's type needs `posts`; unbound, the post
/// has no type here.
pub fn heading_post(p: &ContentPorts, post_id: u64) -> Result<Value, AdminError> {
    if post_id == 0 {
        return Ok(Value::Null);
    }
    let h = p.helpers.as_ref();
    let type_name = match &p.posts {
        Some(posts) => posts
            .post_type(PostRef::Id(PostId(post_id)))
            .or_else(|_| port_failed(p))?,
        None => None,
    };
    // get_post_type_object( (string) get_post_type( $post_id ) ).
    let type_object = h.post_type(type_name.as_ref().map_or("", |name| name.as_str()));
    let edit_url = h
        .edit_post_link(post_id, "raw")
        .map_or(Value::Null, |url| list_url(p, &url, true));
    let title = list_table_text(
        h,
        &h.html_excerpt(&h.draft_or_post_title(post_id), 50, "&hellip;"),
    );
    let (view_url, view_label) = match &type_object {
        Some(object) => (
            list_url(p, &h.permalink(post_id), false),
            Value::from(list_table_text(h, &object.view_item)),
        ),
        None => (Value::Null, Value::Null),
    };
    Ok(Value::map([
        ("id", int(post_id)),
        ("title", Value::from(title)),
        ("editUrl", edit_url),
        ("viewUrl", view_url),
        ("viewLabel", view_label),
    ]))
}

/// The reply form, as `wp_comment_reply()` starts its editor: `{quicktags, unfilteredHtml}`.
fn reply_form(p: &ContentPorts, user: u64) -> Value {
    Value::map([
        (
            "quicktags",
            p.helpers.quicktags_settings("replycontent", REPLY_BUTTONS),
        ),
        (
            "unfilteredHtml",
            Value::Bool(p.identity.can(Some(user), "unfiltered_html", &[])),
        ),
    ])
}

/// The hotkeys, as `enqueue_comment_hotkeys_js()` and the `adminCommentsSettings` of `admin-comments` read them:
/// `{enabled, highlightFirst, highlightLast}`.
fn hotkeys(p: &ContentPorts, q: &ScalarQuery) -> Value {
    Value::map([
        (
            "enabled",
            Value::Bool(p.helpers.user_option("comment_shortcuts").as_deref() == Some("true")),
        ),
        (
            "highlightFirst",
            Value::Bool(q.get("hotkeys_highlight_first").is_some()),
        ),
        (
            "highlightLast",
            Value::Bool(q.get("hotkeys_highlight_last").is_some()),
        ),
    ])
}

/// The parts `wp_admin_get_comments_list()`'s table callback builds, in its order: the rows, then
/// `_wp_admin_comments_list_parts()` (views, extra rows, title, pagination, menu counts), the columns and caption, the
/// view and mode globals, the messages, then the answer's array (the heading, the classes, the bulk actions, the
/// filters, the search box, the reply form, the hotkeys and the screen options). Every part is built in the entered
/// `edit-comments` screen, as the reference builds it.
///
/// A part that needs a Rust area is asked only with it bound, as the answer answers it unbound: the title, the menu
/// counts and the messages need `comments`; the heading needs `posts` (its post's type).
fn table_parts(path: String, comments_bound: bool, posts_bound: bool) -> Vec<ListPart> {
    let extra = |name: &str| ListPart::Extra(name.to_owned());
    let mut parts = vec![ListPart::Items, ListPart::Views, extra("extra")];
    if comments_bound {
        parts.push(extra("title"));
    }
    parts.push(ListPart::Pagination { path });
    if comments_bound {
        parts.push(extra("menuCounts"));
    }
    parts.push(ListPart::Columns);
    for name in ["caption", "commentStatus", "mode"] {
        parts.push(extra(name));
    }
    if comments_bound {
        parts.push(extra("messages"));
    }
    if posts_bound {
        parts.push(extra("heading"));
    }
    for name in [
        "classes",
        "bulkActions",
        "filters",
        "search",
        "replyForm",
        "hotkeys",
        "screenOptions",
    ] {
        parts.push(extra(name));
    }
    parts
}

/// `wp_admin_get_comments_list( $query )`: the Comments list for `user` and the list's scalar query `q`, the keys in
/// the reference's order (`query, title, heading, messages, error, columns, caption, classes, views, viewsHtml,
/// bulkActions, filters, search, pagination, items, extra, noItems, replyForm, hotkeys, screenOptions, menuCounts`),
/// with `unavailable` for each unbound area it needed. A table that cannot be prepared answers 500
/// `admin_list_table_failed`, after the mode is stored, as the reference.
pub fn comments_list(p: &ContentPorts, user: u64, q: ScalarQuery) -> Result<Value, AdminError> {
    let h = p.helpers.as_ref();
    let users_bound = store_list_mode(p, user, &q)?;

    // As edit-comments.php sets it: the list's post (`global $post_id`).
    let post_id = int_arg(&q, "p").unsigned_abs();

    let built = match &p.list_tables {
        Some(tables) => {
            let request = ListRequest {
                table: ListTable::Comments,
                screen_id: "edit-comments".to_owned(),
                query: q.0.clone(),
                parts: table_parts(list_path(&q), p.comments.is_some(), p.posts.is_some()),
            };
            match tables.build(&request) {
                Ok(built) => Some(built.0),
                // wp_admin_with_list_table()'s error, which the controller returns as it is.
                Err(_) => {
                    let message = sprintf(
                        &h.translate("The %s list could not be prepared."),
                        &["WP_Comments_List_Table"],
                    );
                    return Err(error("admin_list_table_failed", message, 500));
                }
            }
        }
        None => None,
    };
    let part = |key: &str| built.as_ref().and_then(|b| b.get(key)).cloned();
    let table_part = |key: &str| part(key).unwrap_or(Value::Null);

    // Each part the table built in the screen wins; Rust builds the rest, the same way, after the table (or without
    // one): _wp_admin_comments_list_parts()'s title, then its menu counts.
    let title = match part("title") {
        Some(title) => Value::from(php_string(&title)),
        None => list_title(p, post_id)?.map_or(Value::Null, Value::from),
    };
    let menu_counts = match (part("menuCounts"), &p.comments) {
        (Some(counts), _) => counts,
        (None, Some(comments)) => {
            let moderated = comments.counts(None).or_else(|_| port_failed(p))?.moderated;
            Value::map([("edit-comments.php", int(moderated))])
        }
        (None, None) => Value::Null,
    };

    // The list's query: the arguments given, without the transient ones, with the view and mode the table uses.
    let comment_status = match part("commentStatus") {
        Some(status) => php_string(&status),
        None => fallback_status(&q),
    };
    let mode = match part("mode") {
        Some(mode) => php_string(&mode),
        None => fallback_mode(p, user, &q)?,
    };
    let mut list = Value::map(
        q.without(TRANSIENT_ARGS)
            .0
            .into_iter()
            .map(|(key, value)| (key, Value::from(value))),
    );
    if let Value::Map(map) = &mut list {
        map.insert(
            "comment_status".to_owned(),
            Value::from(comment_status.as_str()),
        );
        map.insert("mode".to_owned(), Value::from(mode));
    }

    let no_items = h.translate(match comment_status.as_str() {
        "moderated" => "No comments awaiting moderation.",
        "trash" => "No comments found in Trash.",
        _ => "No comments found.",
    });

    let messages = match part("messages") {
        Some(messages) => messages,
        None => list_messages(p, &q)?,
    };
    let heading = match part("heading") {
        Some(heading) => heading,
        None => Value::map([
            ("post", heading_post(p, post_id)?),
            (
                "search",
                q.get("s")
                    .filter(|s| !s.is_empty())
                    .map_or(Value::Null, Value::from),
            ),
        ]),
    };
    let reply_form = match part("replyForm") {
        Some(form) => form,
        None => reply_form(p, user),
    };
    let hotkeys = match part("hotkeys") {
        Some(hotkeys) => hotkeys,
        None => hotkeys(p, &q),
    };

    let answer = Value::map([
        ("query", list),
        ("title", title),
        ("heading", heading),
        (
            "messages",
            messages.get("messages").cloned().unwrap_or(Value::Null),
        ),
        (
            "error",
            messages.get("error").cloned().unwrap_or(Value::Null),
        ),
        ("columns", table_part("columns")),
        ("caption", table_part("caption")),
        ("classes", table_part("classes")),
        ("views", table_part("views")),
        ("viewsHtml", table_part("viewsHtml")),
        ("bulkActions", table_part("bulkActions")),
        ("filters", table_part("filters")),
        ("search", table_part("search")),
        ("pagination", table_part("pagination")),
        ("items", table_part("items")),
        ("extra", table_part("extra")),
        ("noItems", Value::from(no_items)),
        ("replyForm", reply_form),
        ("hotkeys", hotkeys),
        ("screenOptions", table_part("screenOptions")),
        ("menuCounts", menu_counts),
    ]);

    let mut unavailable = Vec::new();
    if p.list_tables.is_none() {
        unavailable.push("list-tables");
    }
    if p.comments.is_none() {
        unavailable.push("comments");
    }
    if !users_bound {
        unavailable.push("users");
    }
    if post_id > 0 && p.posts.is_none() {
        unavailable.push("posts");
    }
    let answer = if unavailable.is_empty() {
        answer
    } else {
        with_unavailable(answer, &unavailable)
    };
    checked(p, Ok(answer))
}

/// `GET comments`: the controller's `get_items()`.
pub(crate) struct ListComments {
    pub(crate) ports: ContentPortsFactory,
}

impl PlainRouteHandler for ListComments {
    fn handle(&self, call: &AdminCall) -> Result<AdminReply, AdminError> {
        let p = (self.ports)();
        if let Err(reply) = parse(&p, call, CommentRoute::List) {
            return Ok(reply);
        }
        check_list(&p, call)?;
        // check_list() answered 401 for a request that is not signed in.
        let Some(user) = call.user else {
            return Err(internal(&p));
        };
        Ok(AdminReply::ok(comments_list(&p, user, list_query(call))?))
    }
}

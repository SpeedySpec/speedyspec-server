//! The `edit-comments` builder: `wp_admin_comments_list_answer()`, with the pieces of the Comments list it shares
//! with `GET comments`: the transient arguments (`_wp_admin_comments_transient_args()`), the list's path
//! (`_wp_admin_comments_list_path()`) and its title (`_wp_admin_comments_list_title()`).
//!
//! The `ListPart::Extra` names the list answer asks the `edit-comments` table for, beside 7C's documented `caption`,
//! `classes`, `bulkActions`, `filters`, `search`, `screenOptions`, `extra`, `bubble`, `commentStatus` and `mode`:
//! - `title`: `_wp_admin_comments_list_title( $post_id )` for the prepared table's `global $post_id`, a string;
//! - `author`: `_wp_admin_list_table_text( wp_strip_all_tags( get_comment_author_link( $comment ) ) )` for the
//!   answer's comment, a string.
//!
//! Both are built inside the entered screen, as the reference's table callback builds them, so
//! `get_comment_author_link`, `comment_author_link_rel`, `the_title` and `wp_count_comments` fire there.

use speedyspec_admin::text::{list_table_text, sprintf, urlencode};
use speedyspec_admin_content::errors::{checked, port_failed, require};
use speedyspec_admin_content::{ContentPorts, ScalarQuery, absint_ids, php_string};
use speedyspec_admin_contracts::{AdminError, with_unavailable};
use speedyspec_operation_contracts::Value;
use speedyspec_wp_comments_contracts::Comment;
use speedyspec_wp_list_tables_contracts::{ListPart, ListRequest, ListTable};

use super::{comment, int, status_text, undo};
use crate::answer::AnswerArgs;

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

/// The comment's author as the list's undo notice names it: `_wp_admin_list_table_text( wp_strip_all_tags(
/// get_comment_author_link( $comment ) ) )`, or `""` without a comment.
fn author(p: &ContentPorts, c: Option<&Comment>) -> Result<String, AdminError> {
    let Some(c) = c else {
        return Ok(String::new());
    };
    let templates = require(&p.comment_templates, "comments")?;
    let link = templates.author_link(c.id).or_else(|_| port_failed(p))?;
    Ok(list_table_text(
        p.helpers.as_ref(),
        &p.helpers.strip_all_tags(&link),
    ))
}

/// `wp_admin_comments_list_answer( $args )`: the comment as the Comments list shows it now, and what the classic list
/// updates after its Ajax answer.
///
/// - Without `edit_posts` it answers only `id, postId, status, changed, undo`.
/// - Otherwise one `ListTables` build in the `edit-comments` screen gives the parts: `rows` (the comment, and for a
///   reply the parent, each absent when the list's query no longer lists it), `views`, `pagination`, `extra`,
///   `title` (`_wp_admin_comments_list_title()`) and `author` (`_wp_admin_list_table_text( wp_strip_all_tags(
///   get_comment_author_link() ) )`, asked only for a comment that exists), both built in the screen as the
///   reference's table callback builds them, `bubble` (with a post), and for a reply `row`, the reply's row whatever
///   the view (`replyRow`). The menu counts are Rust's.
/// - With `list-tables` unbound it answers the base answer with `title` and `undo`, and `"unavailable":
///   ["list-tables"]` (Ruling C4). A table that fails answers the base answer, as the reference.
pub fn list_answer(
    p: &ContentPorts,
    user: Option<u64>,
    a: &AnswerArgs,
) -> Result<Value, AdminError> {
    let comments = require(&p.comments, "comments")?;
    let found = comment(p, comments.as_ref(), a.id)?;
    let status = match &found {
        Some(c) => status_text(p, comments.as_ref(), c.id)?,
        None => String::new(),
    };
    let status = if status.is_empty() {
        "deleted".to_owned()
    } else {
        status
    };
    let post_id = found.as_ref().map_or(a.post_id, |c| c.post_id);
    let parent = if a.parent_id > 0 {
        comment(p, comments.as_ref(), a.parent_id)?
    } else {
        None
    };
    let list = ScalarQuery::from_list(&a.list).without(TRANSIENT_ARGS);
    let moderated = comments.counts(None).or_else(|_| port_failed(p))?.moderated;

    let mut answer = Value::map([
        ("id", int(a.id)),
        ("postId", int(post_id)),
        ("status", Value::from(status.as_str())),
        ("changed", Value::Bool(a.changed)),
        ("row", Value::Null),
        ("undo", Value::Null),
        ("views", Value::List(Vec::new())),
        ("viewsHtml", Value::Null),
        ("pagination", Value::Null),
        ("bubble", Value::Null),
        ("title", Value::from("")),
        (
            "menuCounts",
            Value::map([("edit-comments.php", int(moderated))]),
        ),
        ("extra", Value::List(Vec::new())),
    ]);
    let set = |answer: &mut Value, key: &str, value: Value| {
        if let Value::Map(map) = answer {
            map.insert(key.to_owned(), value);
        }
    };

    // As edit-comments.php and the list's Ajax (ajax_user_can()): the list is for users who may edit posts.
    if !p.identity.can(user, "edit_posts", &[]) {
        let undo = undo(p, a, &status, &author(p, found.as_ref())?);
        set(&mut answer, "undo", undo);
        if let Value::Map(map) = &mut answer {
            map.retain(|key, _| {
                matches!(
                    key.as_str(),
                    "id" | "postId" | "status" | "changed" | "undo"
                )
            });
        }
        return checked(p, Ok(answer));
    }

    // The title's post is the list's `p`, as the prepared table reads it (`global $post_id`).
    let list_post = list
        .get("p")
        .and_then(|id| absint_ids(&Value::from(id)).first().copied())
        .unwrap_or(0);

    let Some(tables) = &p.list_tables else {
        let undo = undo(p, a, &status, &author(p, found.as_ref())?);
        set(&mut answer, "undo", undo);
        let title = list_title(p, list_post)?.unwrap_or_default();
        set(&mut answer, "title", Value::from(title));
        return checked(p, Ok(with_unavailable(answer, &["list-tables"])));
    };

    let reply = a.action == "reply";
    let mut ids = Vec::new();
    if let Some(c) = &found {
        ids.push(c.id);
    }
    if reply && let Some(parent) = &parent {
        ids.push(parent.id);
    }
    let mut parts = Vec::new();
    if !ids.is_empty() {
        parts.push(ListPart::Rows { ids });
    }
    parts.push(ListPart::Views);
    parts.push(ListPart::Pagination {
        path: list_path(&list),
    });
    parts.push(ListPart::Extra("extra".to_owned()));
    // Built in the screen, as the reference's table callback builds them: the title after the extra rows
    // (`_wp_admin_comments_list_parts()`), then the author.
    parts.push(ListPart::Extra("title".to_owned()));
    if found.is_some() {
        parts.push(ListPart::Extra("author".to_owned()));
    }
    if post_id > 0 {
        // The table answers no bubble when the post is gone (`get_post( $post_id )`).
        parts.push(ListPart::Extra("bubble".to_owned()));
    }
    if reply && let Some(c) = &found {
        // The reply's row whatever the view: the classic list inserts it after the comment replied to.
        parts.push(ListPart::Row {
            id: c.id,
            level: None,
        });
    }

    let built = match tables.build(&ListRequest {
        table: ListTable::Comments,
        screen_id: "edit-comments".to_owned(),
        query: list.0.clone(),
        parts,
    }) {
        Ok(built) => built.0,
        // `is_wp_error( $built )`: the base answer.
        Err(_) => return checked(p, Ok(answer)),
    };

    // A part the table did not build is the reference's default: no author (`''`), no title (the base `''`).
    let author = match built.get("author") {
        Some(author) if found.is_some() => php_string(author),
        _ => String::new(),
    };
    let undo = undo(p, a, &status, &author);
    set(&mut answer, "undo", undo);
    let rows = built.get("rows");
    let row_of = |id: u64| {
        rows.and_then(|rows| rows.get(&id.to_string()))
            .cloned()
            .unwrap_or(Value::Null)
    };
    if let Some(c) = &found {
        set(&mut answer, "row", row_of(c.id));
    }
    for key in ["views", "viewsHtml", "pagination", "bubble"] {
        if let Some(value) = built.get(key) {
            set(&mut answer, key, value.clone());
        }
    }
    if let Some(title) = built.get("title") {
        set(&mut answer, "title", Value::from(php_string(title)));
    }
    if let Some(extra) = built.get("extra") {
        set(&mut answer, "extra", extra.clone());
    }
    if reply {
        let parent_row = parent.as_ref().map_or(Value::Null, |c| row_of(c.id));
        set(&mut answer, "parentRow", parent_row);
        let reply_row = match &found {
            Some(_) => built.get("row").cloned().unwrap_or(Value::Null),
            None => Value::Null,
        };
        set(&mut answer, "replyRow", reply_row);
    }
    checked(p, Ok(answer))
}

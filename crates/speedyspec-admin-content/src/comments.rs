//! The comment pieces the Dashboard and the comment routes share (Ruling C9): a moderation route's request
//! (`_wp_admin_comment_request()`), whether the Recent Comments widget shows a comment
//! (`_wp_admin_dashboard_user_sees_comment()`), its row (`wp_admin_dashboard_comment_row()`), the comment views below
//! it (`_wp_admin_dashboard_comment_list_views()`) and At a Glance's comment counts
//! (`_wp_admin_dashboard_glance_comments()`). 7C's `dashboard` answer and 7D's widgets build them from here, so
//! neither area crate depends on the other.
//!
//! Every comment read goes through the `comments` area's ports ([`ContentPorts::comments`],
//! [`ContentPorts::comment_templates`]); the WordPress helpers they still need (titles, permalinks, nonces, the
//! hooked checks) through [`ContentHelpers`](crate::ContentHelpers).
//!
//! Patterns: Transaction Script (one function per reference function, named after it); Value Object (the row, as
//! the reference's array).

use std::cell::Cell;

use speedyspec_admin::text::sprintf;
use speedyspec_admin_contracts::AdminError;
use speedyspec_operation_contracts::Value;
use speedyspec_wp_comments_contracts::{Comment, CommentError, CommentTemplates, Comments};
use speedyspec_wp_hooks_contracts::HookValue;
use speedyspec_wp_list_tables_contracts::{ListPart, ListRequest, ListTable};
use speedyspec_wp_users_contracts::{Nonces, UserField};

use crate::ContentPorts;
use crate::errors::{checked, failed, internal, port_failed, require};
use crate::php::php_string;
use crate::ports::HookArg;

/// The namespace the request routes in answers name (Ruling C1, index R4).
const NAMESPACE: &str = "ss-admin-api/v1";

/// An id as a JSON integer (ids beyond `PHP_INT_MAX` do not exist).
fn int(id: u64) -> Value {
    Value::Int(i64::try_from(id).unwrap_or(i64::MAX))
}

/// `_wp_admin_comment_request( $comment_id, $action )`: the moderation route a row action or an undo notice calls,
/// `{method, route, body}`. `delete` is `DELETE comments/{id}`, `reply` is `POST comments/{id}/reply` (the form adds
/// `content`), any status `POST comments/{id}/status` with `{status}`. The route names `ss-admin-api/v1` (C1).
pub fn comment_request(comment_id: u64, action: &str) -> Value {
    let route = format!("{NAMESPACE}/comments/{comment_id}");
    let (method, route, body) = match action {
        "delete" => ("DELETE", route, Value::List(Vec::new())),
        "reply" => ("POST", format!("{route}/reply"), Value::List(Vec::new())),
        status => (
            "POST",
            format!("{route}/status"),
            Value::map([("status", Value::from(status))]),
        ),
    };
    Value::map([
        ("method", Value::from(method)),
        ("route", Value::from(route)),
        ("body", body),
    ])
}

/// `_wp_admin_dashboard_user_sees_comment( $comment )`: the user may edit the comment's post, or read it when it
/// needs no password.
pub fn user_sees_comment(ports: &ContentPorts, user: Option<u64>, comment: &Comment) -> bool {
    let post = [int(comment.post_id)];
    ports.identity.can(user, "edit_post", &post)
        || (!ports.helpers.post_password_required(comment.post_id)
            && ports.identity.can(user, "read_post", &post))
}

/// A comment read that failed: a die or throw a helper recorded, else 500.
fn read_failed<T>(ports: &ContentPorts, _: CommentError) -> Result<T, AdminError> {
    port_failed(ports)
}

/// `(string) wp_get_comment_status( $comment )`: `""` for its `false`.
fn status_text(
    ports: &ContentPorts,
    comments: &dyn Comments,
    id: u64,
) -> Result<String, AdminError> {
    match comments.status(id) {
        Ok(status) => Ok(status.map(|s| s.as_str().to_owned()).unwrap_or_default()),
        Err(e) => read_failed(ports, e),
    }
}

/// PHP's `ucwords()`: each word's first byte upper-cased, words split on PHP's default delimiters.
fn ucwords(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut start = true;
    for c in text.chars() {
        if start {
            out.push(c.to_ascii_uppercase());
        } else {
            out.push(c);
        }
        start = matches!(c, ' ' | '\t' | '\r' | '\n' | '\u{0c}' | '\u{0b}');
    }
    out
}

/// `implode( ' ', (array) $rel )`.
fn implode_rel(rel: &Value) -> String {
    match rel {
        Value::Null => String::new(),
        Value::List(items) => items.iter().map(php_string).collect::<Vec<_>>().join(" "),
        Value::Map(items) => items.values().map(php_string).collect::<Vec<_>>().join(" "),
        other => php_string(other),
    }
}

/// The email `get_avatar_url( $comment )` resolves the avatar from (`get_avatar_data()`): the comment's user's when
/// it has one and the user exists, else the comment's own; `None` when the comment's type has no avatar
/// (`get_avatar_comment_types`, default `comment`).
fn avatar_email(ports: &ContentPorts, comment: &Comment) -> Result<Option<String>, AdminError> {
    let types = ports
        .helpers
        .apply_filters_with(
            "get_avatar_comment_types",
            &[HookArg::Value(Value::List(vec![Value::from("comment")]))],
        )
        .map_err(|f| failed(ports, f))?;
    let comment_type = if comment.comment_type.is_empty() {
        "comment"
    } else {
        comment.comment_type.as_str()
    };
    let allowed = match &types {
        Value::List(items) => items.iter().any(|t| php_string(t) == comment_type),
        Value::Map(items) => items.values().any(|t| php_string(t) == comment_type),
        _ => false,
    };
    if !allowed {
        return Ok(None);
    }
    if comment.user_id > 0
        && let Some(users) = &ports.users
        && let Ok(Some(user)) = users.user_by(UserField::Id, comment.user_id.to_string().as_bytes())
    {
        return Ok(Some(String::from_utf8_lossy(&user.email).into_owned()));
    }
    Ok(Some(comment.author_email.clone()))
}

/// `wp_admin_dashboard_comment_row( $comment )`: a row of the Recent Comments widget, key for key as the reference
/// builds it: `id, postId, status, classes, type, typeLabel, post, author {name, url, rel, html}, avatar, avatarHtml,
/// excerpt, actions, actionsHtml`.
///
/// `avatar` is `null` when avatars are on but the `avatars` area is unbound; [`row_avatars_unavailable`] tells the
/// caller to name it in `unavailable`. `actions` and `actionsHtml` are `null` when the user may edit the comment but
/// the `nonces` area is unbound; [`dashboard_comment_row_areas`] names it.
pub fn dashboard_comment_row(
    ports: &ContentPorts,
    user: Option<u64>,
    comment: &Comment,
) -> Result<Value, AdminError> {
    dashboard_comment_row_areas(ports, user, comment).map(|(row, _)| row)
}

/// [`dashboard_comment_row`], and the areas the row was built without: `nonces` when the user may edit the comment
/// but nothing is bound for nonces, so its `actions` and `actionsHtml` (whose links carry `wp_create_nonce()`'s
/// nonces) are `null`.
pub fn dashboard_comment_row_areas(
    ports: &ContentPorts,
    user: Option<u64>,
    comment: &Comment,
) -> Result<(Value, Vec<&'static str>), AdminError> {
    require(&ports.comments, "comments")?;
    require(&ports.comment_templates, "comments")?;
    let nonces_missing = Cell::new(false);
    // The reference makes the row's comment `$GLOBALS['comment']` first and puts the previous one back last, so every
    // filter the row fires sees it, and nothing the row ran (`_wp_dashboard_recent_comments_row()` sets it) leaks.
    let row = ports.helpers.with_global_comment(comment.id, &mut || {
        comment_row(ports, user, comment, &nonces_missing)
    })?;
    let areas = if nonces_missing.get() {
        vec!["nonces"]
    } else {
        Vec::new()
    };
    Ok((row, areas))
}

/// [`dashboard_comment_row`]'s body, run with the row's comment as `$GLOBALS['comment']`; `nonces_missing` is set
/// when the actions were left `null` because the `nonces` area is unbound.
fn comment_row(
    ports: &ContentPorts,
    user: Option<u64>,
    comment: &Comment,
    nonces_missing: &Cell<bool>,
) -> Result<Value, AdminError> {
    let comments = require(&ports.comments, "comments")?;
    let templates = require(&ports.comment_templates, "comments")?;
    let h = ports.helpers.as_ref();
    let id = comment.id;
    let template = |r: Result<String, CommentError>| -> Result<String, AdminError> {
        r.or_else(|e| read_failed(ports, e))
    };

    let post = if comment.post_id > 0 {
        Value::map([
            (
                "title",
                Value::from(h.entity_decode(&h.draft_or_post_title(comment.post_id))),
            ),
            ("url", Value::from(h.permalink(comment.post_id))),
        ])
    } else {
        Value::Null
    };

    let mut actions = Value::Null;
    let mut actions_html = Value::Null;
    if ports.identity.can(user, "edit_comment", &[int(id)]) {
        // Unbound area = call nothing: without nonces neither the action links nor the classic row's HTML (whose
        // links carry `wp_create_nonce()`'s nonces) can be made.
        match &ports.nonces {
            Some(nonces) => {
                actions =
                    dashboard_comment_actions(ports, nonces.as_ref(), templates.as_ref(), comment)?;
                if h.hook_has_other_callbacks("comment_row_actions") {
                    actions_html =
                        Value::from(h.dashboard_comment_actions_html(id).unwrap_or_default());
                }
            }
            None => nonces_missing.set(true),
        }
    }

    let comment_type = if comment.comment_type.is_empty() {
        "comment".to_owned()
    } else {
        comment.comment_type.clone()
    };
    let type_label = match comment_type.as_str() {
        "comment" => Value::Null,
        "pingback" => Value::from(h.translate("Pingback")),
        "trackback" => Value::from(h.translate("Trackback")),
        other => Value::from(ucwords(other)),
    };

    let author_url = template(templates.author_url(id))?;
    let rel: Vec<Value> = if h.is_internal_link(&author_url) {
        vec![Value::from("ugc")]
    } else {
        ["external", "nofollow", "ugc"]
            .into_iter()
            .map(Value::from)
            .collect()
    };
    let rel = h
        .apply_filters_with(
            "comment_author_link_rel",
            &[HookArg::Value(Value::List(rel)), HookArg::Comment(id)],
        )
        .map_err(|f| failed(ports, f))?;

    let mut avatar = Value::Null;
    let mut avatar_html = Value::Null;
    if show_avatars(ports)?
        && let Some(avatars) = &ports.avatars
    {
        let email = avatar_email(ports, comment)?;
        let url = email
            .as_deref()
            .map(|email| avatars.avatar_url(email, 50, "mystery", false))
            .unwrap_or_default();
        if !url.is_empty() {
            avatar = Value::from(url);
        }
        if h.hook_has_other_callbacks("get_avatar") {
            avatar_html = Value::from(
                email
                    .as_deref()
                    .map(|email| avatars.avatar_html(email, 50, "mystery", false))
                    .unwrap_or_default(),
            );
        }
    }

    let status = status_text(ports, comments.as_ref(), id)?;
    let classes = templates
        .classes(&["comment-item".to_owned(), status.clone()], id)
        .or_else(|e| read_failed(ports, e))?;
    let author_name = h.entity_decode(&template(templates.author(id))?);
    let author_html = if h.hook_has_other_callbacks("get_comment_author_link") {
        Value::from(template(templates.author_link(id))?)
    } else {
        Value::Null
    };
    let excerpt = template(templates.excerpt(id))?;
    let excerpt = h
        .apply_filters_with(
            "comment_excerpt",
            &[
                HookArg::Value(Value::from(excerpt)),
                HookArg::Value(int(id)),
            ],
        )
        .map_err(|f| failed(ports, f))?;

    let row = Value::map([
        ("id", int(id)),
        ("postId", int(comment.post_id)),
        ("status", Value::from(status)),
        (
            "classes",
            Value::List(classes.into_iter().map(Value::from).collect()),
        ),
        ("type", Value::from(comment_type)),
        ("typeLabel", type_label),
        ("post", post),
        (
            "author",
            Value::map([
                ("name", Value::from(author_name)),
                (
                    "url",
                    if author_url.is_empty() || author_url == "http://" {
                        Value::Null
                    } else {
                        Value::from(author_url)
                    },
                ),
                ("rel", Value::from(implode_rel(&rel))),
                ("html", author_html),
            ]),
        ),
        ("avatar", avatar),
        ("avatarHtml", avatar_html),
        (
            "excerpt",
            Value::from(h.entity_decode(&php_string(&excerpt))),
        ),
        ("actions", actions),
        ("actionsHtml", actions_html),
    ]);
    checked(ports, Ok(row))
}

/// Whether a row built now leaves `avatar` `null` only because the `avatars` area is unbound: avatars are on
/// (`show_avatars`) and nothing is bound for them. The caller then names `avatars` in `unavailable`.
pub fn row_avatars_unavailable(ports: &ContentPorts) -> Result<bool, AdminError> {
    if ports.avatars.is_some() {
        return Ok(false);
    }
    show_avatars(ports)
}

/// `get_option( 'show_avatars' )`, as PHP reads its truth.
fn show_avatars(ports: &ContentPorts) -> Result<bool, AdminError> {
    let value = ports
        .options
        .get_option("show_avatars", None)
        .or_else(|_| checked(ports, Err(internal(ports))))?;
    Ok(match &*value.read() {
        HookValue::Null => false,
        HookValue::Bool(b) => *b,
        HookValue::Int(i) => *i != 0,
        HookValue::Float(f) => *f != 0.0,
        HookValue::Str(s) => !s.is_empty() && s != "0",
        HookValue::Bytes(b) => !b.is_empty() && b.as_slice() != b"0",
        HookValue::Array(items) => !items.is_empty(),
        _ => true,
    })
}

/// `_wp_admin_dashboard_comment_actions( $comment )`: Approve, Unapprove, Reply, Edit, Spam, Trash (or Delete
/// Permanently with the trash off) and View, each `{action, url, hidden, request, removes, [approveParent],
/// separator}`.
fn dashboard_comment_actions(
    ports: &ContentPorts,
    nonces: &dyn Nonces,
    templates: &dyn CommentTemplates,
    comment: &Comment,
) -> Result<Value, AdminError> {
    let h = ports.helpers.as_ref();
    let id = comment.id;
    let approve_nonce = format!(
        "_wpnonce={}",
        nonces.create(&format!("approve-comment_{id}"))
    );
    let del_nonce = format!(
        "_wpnonce={}",
        nonces.create(&format!("delete-comment_{id}"))
    );
    let action_url = |handler: &str, nonce: &str| {
        format!(
            "comment.php?action={handler}&p={}&c={id}&{nonce}",
            comment.post_id
        )
    };
    let (last, last_handler) = if h.empty_trash_days() > 0 {
        ("trash", "trashcomment")
    } else {
        ("delete", "deletecomment")
    };
    let view = templates.link(id).or_else(|e| read_failed(ports, e))?;
    let entries: [(&str, Value); 7] = [
        (
            "approve",
            Value::from(action_url("approvecomment", &approve_nonce)),
        ),
        (
            "unapprove",
            Value::from(action_url("unapprovecomment", &approve_nonce)),
        ),
        ("reply", Value::Null),
        (
            "edit",
            Value::from(format!("comment.php?action=editcomment&c={id}")),
        ),
        ("spam", Value::from(action_url("spamcomment", &del_nonce))),
        (last, Value::from(action_url(last_handler, &del_nonce))),
        ("view", Value::from(view)),
    ];
    let actions = entries
        .into_iter()
        .enumerate()
        .map(|(index, (action, url))| {
            let mut entry = vec![
                ("action", Value::from(action)),
                ("url", url),
                (
                    "hidden",
                    Value::Bool(action == "view" && comment.approved != "1"),
                ),
                (
                    "request",
                    if matches!(action, "edit" | "view") {
                        Value::Null
                    } else {
                        comment_request(id, action)
                    },
                ),
                (
                    "removes",
                    Value::Bool(matches!(action, "spam" | "trash" | "delete")),
                ),
            ];
            if action == "reply" {
                entry.push(("approveParent", Value::Bool(comment.approved == "0")));
            }
            entry.push((
                "separator",
                Value::Bool(
                    !(index == 0 || (index == 1 && matches!(action, "approve" | "unapprove"))),
                ),
            ));
            Value::map(entry)
        })
        .collect();
    Ok(Value::List(actions))
}

/// `_wp_admin_dashboard_comment_list_views()`: `{views, viewsHtml}`. `viewsHtml` is the views as
/// `comment_status_links` and `views_dashboard` leave them, built by the Comments list table in the `dashboard`
/// screen, only when either is hooked; `null` otherwise, and `null` when the `list-tables` area is unbound
/// ([`views_html_unavailable`] tells the caller).
pub fn dashboard_comment_list_views(
    ports: &ContentPorts,
    user: Option<u64>,
) -> Result<Value, AdminError> {
    let views = dashboard_comment_views(ports, user)?;
    let mut views_html = Value::Null;
    if views_html_wanted(ports, &views)
        && let Some(tables) = &ports.list_tables
    {
        let built = tables.build(&ListRequest {
            table: ListTable::Comments,
            screen_id: "dashboard".to_owned(),
            query: Vec::new(),
            parts: vec![ListPart::Views],
        });
        // A table that fails leaves the views unfiltered: `viewsHtml` stays null.
        if let Ok(parts) = built
            && let Some(html) = parts.0.get("viewsHtml")
        {
            views_html = html.clone();
        }
    }
    checked(
        ports,
        Ok(Value::map([("views", views), ("viewsHtml", views_html)])),
    )
}

/// Whether the reference would build `viewsHtml`: there are views and `comment_status_links` or `views_dashboard`
/// is hooked.
fn views_html_wanted(ports: &ContentPorts, views: &Value) -> bool {
    !matches!(views, Value::List(v) if v.is_empty())
        && (ports
            .helpers
            .hook_has_other_callbacks("comment_status_links")
            || ports.helpers.hook_has_other_callbacks("views_dashboard"))
}

/// Whether [`dashboard_comment_list_views`] left `viewsHtml` `null` only because the `list-tables` area is unbound.
pub fn views_html_unavailable(ports: &ContentPorts) -> bool {
    ports.list_tables.is_none()
        && (ports
            .helpers
            .hook_has_other_callbacks("comment_status_links")
            || ports.helpers.hook_has_other_callbacks("views_dashboard"))
}

/// `_wp_admin_dashboard_path( $url )` for the URLs built here, all under `admin_url()`: the path relative to
/// `wp-admin/`, else the URL. (The network and user admin bases a multisite checks first never prefix a URL built
/// from `admin_url( 'edit-comments.php' )`.)
pub fn dashboard_path(ports: &ContentPorts, url: &str) -> String {
    let base = ports.helpers.admin_url("");
    url.strip_prefix(base.as_str()).unwrap_or(url).to_owned()
}

/// `_wp_admin_dashboard_comment_views()`: all, mine, moderated, approved, spam and trash (no trash with the trash
/// off), each `{key, label, format, countText, countClass, count, url, current}`.
fn dashboard_comment_views(ports: &ContentPorts, _user: Option<u64>) -> Result<Value, AdminError> {
    let comments = require(&ports.comments, "comments")?;
    let h = ports.helpers.as_ref();
    let counts = comments.counts(None).or_else(|e| read_failed(ports, e))?;
    let mut statuses: Vec<(&str, &str)> = vec![
        ("all", "All <span class=\"count\">(%s)</span>"),
        ("mine", "Mine <span class=\"count\">(%s)</span>"),
        ("moderated", "Pending <span class=\"count\">(%s)</span>"),
        ("approved", "Approved <span class=\"count\">(%s)</span>"),
        ("spam", "Spam <span class=\"count\">(%s)</span>"),
        ("trash", "Trash <span class=\"count\">(%s)</span>"),
    ];
    if h.empty_trash_days() == 0 {
        statuses.retain(|(status, _)| *status != "trash");
    }
    let mut link = h.admin_url("edit-comments.php");
    let mut views = Vec::with_capacity(statuses.len());
    for (status, label) in statuses {
        let count = match status {
            "mine" => {
                let current = h.current_user_id();
                let query = speedyspec_php_serialize::PhpValue::Array(
                    [
                        ("post_id", speedyspec_php_serialize::PhpValue::Int(0)),
                        (
                            "user_id",
                            speedyspec_php_serialize::PhpValue::Int(
                                i64::try_from(current).unwrap_or(i64::MAX),
                            ),
                        ),
                        ("count", speedyspec_php_serialize::PhpValue::Bool(true)),
                        (
                            "orderby",
                            speedyspec_php_serialize::PhpValue::Str(b"none".to_vec()),
                        ),
                    ]
                    .into_iter()
                    .map(|(k, v)| {
                        (
                            speedyspec_php_serialize::PhpKey::Str(k.as_bytes().to_vec()),
                            v,
                        )
                    })
                    .collect(),
                );
                let mine = comments.count(query).or_else(|e| read_failed(ports, e))?;
                link = h.add_query_arg(&[("user_id".to_owned(), current.to_string())], &link);
                mine
            }
            _ => {
                link = h.remove_query_arg(&["user_id"], &link);
                match status {
                    "all" => counts.all,
                    "moderated" => counts.moderated,
                    "approved" => counts.approved,
                    "spam" => counts.spam,
                    _ => counts.trash,
                }
            }
        };
        link = h.add_query_arg(&[("comment_status".to_owned(), status.to_owned())], &link);
        let format = h.translate_plural_with_context(label, label, count, "comments");
        let count_text = h.number_format_i18n(count);
        let class = if status == "moderated" {
            "pending"
        } else {
            status
        };
        views.push(Value::map([
            ("key", Value::from(status)),
            (
                "label",
                Value::from(h.entity_decode(&h.strip_all_tags(&sprintf(&format, &[&count_text])))),
            ),
            ("format", Value::from(format)),
            ("countText", Value::from(count_text)),
            ("countClass", Value::from(format!("{class}-count"))),
            ("count", int(count)),
            ("url", Value::from(dashboard_path(ports, &link))),
            ("current", Value::Bool(false)),
        ]));
    }
    Ok(Value::List(views))
}

/// `_wp_admin_dashboard_glance_comments()`: `null` when there is no approved and no moderated comment; else
/// `{approved: {text, url}, moderated: {text, url, hidden}}`. The reference checks no capability here (At a Glance
/// is everyone's), so `user` does not change the answer.
pub fn glance_comments(ports: &ContentPorts, _user: Option<u64>) -> Result<Value, AdminError> {
    let comments = require(&ports.comments, "comments")?;
    let h = ports.helpers.as_ref();
    let counts = comments.counts(None).or_else(|e| read_failed(ports, e))?;
    if counts.approved == 0 && counts.moderated == 0 {
        return Ok(Value::Null);
    }
    let approved = h.translate_plural("%s Comment", "%s Comments", counts.approved);
    let approved = sprintf(&approved, &[&h.number_format_i18n(counts.approved)]);
    let moderated = h.translate_plural(
        "%s Comment in moderation",
        "%s Comments in moderation",
        counts.moderated,
    );
    let moderated = sprintf(&moderated, &[&h.number_format_i18n(counts.moderated)]);
    checked(
        ports,
        Ok(Value::map([
            (
                "approved",
                Value::map([
                    ("text", Value::from(approved)),
                    ("url", Value::from("edit-comments.php")),
                ]),
            ),
            (
                "moderated",
                Value::map([
                    ("text", Value::from(moderated)),
                    (
                        "url",
                        Value::from("edit-comments.php?comment_status=moderated"),
                    ),
                    ("hidden", Value::Bool(counts.moderated == 0)),
                ]),
            ),
        ])),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ucwords_as_php() {
        assert_eq!(ucwords("my_type"), "My_type");
        assert_eq!(ucwords("two words\tthree"), "Two Words\tThree");
    }

    #[test]
    fn rel_implodes_as_php_casts() {
        assert_eq!(implode_rel(&Value::Null), "");
        assert_eq!(implode_rel(&Value::from("nofollow")), "nofollow");
        assert_eq!(
            implode_rel(&Value::List(vec![Value::from("a"), Value::from("b")])),
            "a b"
        );
    }
}

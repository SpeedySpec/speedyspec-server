//! The `dashboard` builder: `wp_admin_comment_moderation_answer()` (by way of `_wp_admin_dashboard_comment_answer()`)
//! and `_wp_admin_comment_listed_row()`. The row, views and glance are the Dashboard's own, shared with 7D's widgets
//! (`speedyspec_admin_content::comments`, Ruling C9).

use speedyspec_admin_content::ContentPorts;
use speedyspec_admin_content::comments::{
    dashboard_comment_list_views, dashboard_comment_row_areas, glance_comments,
    row_avatars_unavailable, user_sees_comment, views_html_unavailable,
};
use speedyspec_admin_content::errors::{checked, port_failed, require};
use speedyspec_admin_contracts::{AdminError, with_unavailable};
use speedyspec_operation_contracts::Value;
use speedyspec_wp_comments_contracts::{Comment, CommentStatus};

use super::{comment, int, status_text, undo};
use crate::answer::AnswerArgs;

/// `_wp_admin_comment_listed_row( $comment )`: the comment's Dashboard row when the Recent Comments widget lists it
/// (approved, or pending for a user who may edit posts, on a post the user may see), else `None`. The areas the row
/// was built without are dropped: [`listed_row_areas`] answers them.
pub fn listed_row(
    p: &ContentPorts,
    user: Option<u64>,
    c: &Comment,
) -> Result<Option<Value>, AdminError> {
    Ok(listed_row_areas(p, user, c)?.map(|(row, _)| row))
}

/// [`listed_row`], with the areas the row was built without (`nonces`, see `dashboard_comment_row_areas`).
pub fn listed_row_areas(
    p: &ContentPorts,
    user: Option<u64>,
    c: &Comment,
) -> Result<Option<(Value, Vec<&'static str>)>, AdminError> {
    let comments = require(&p.comments, "comments")?;
    let status = comments.status(c.id).or_else(|_| port_failed(p))?;
    let listed = match status {
        Some(CommentStatus::Approved) => true,
        Some(CommentStatus::Unapproved) => p.identity.can(user, "edit_posts", &[]),
        _ => false,
    };
    if !listed || !user_sees_comment(p, user, c) {
        return Ok(None);
    }
    dashboard_comment_row_areas(p, user, c).map(Some)
}

/// `wp_admin_comment_moderation_answer( $id, $changed, $action, $parent_id )`: `id, postId, status, changed, row,
/// undo, views, viewsHtml, glance, pending, menuCounts`, plus `parentRow` with a parent. The rows, the author and the
/// views are built inside the `dashboard` screen, as the Dashboard's data builds them (`current_screen` fires once).
///
/// `unavailable` names `nonces` when a row's actions could not be built for want of nonces, `avatars` when a row was
/// built while avatars are on and nothing is bound for them, and `list-tables` when the views' hooked HTML could not
/// be built.
pub fn moderation_answer(
    p: &ContentPorts,
    user: Option<u64>,
    a: &AnswerArgs,
) -> Result<Value, AdminError> {
    let comments = require(&p.comments, "comments")?;
    let templates = require(&p.comment_templates, "comments")?;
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
    let parent = if a.parent_id > 0 {
        comment(p, comments.as_ref(), a.parent_id)?
    } else {
        None
    };

    let mut row = Value::Null;
    let mut parent_row = Value::Null;
    let mut row_areas: Vec<&'static str> = Vec::new();
    let mut author = String::new();
    let mut lists = None;
    let mut can_edit_posts = false;
    p.helpers.enter_screen("dashboard", &mut || {
        let mut listed = |c: &Option<Comment>| -> Result<Value, AdminError> {
            let Some(c) = c else {
                return Ok(Value::Null);
            };
            Ok(match listed_row_areas(p, user, c)? {
                Some((row, areas)) => {
                    for area in areas {
                        if !row_areas.contains(&area) {
                            row_areas.push(area);
                        }
                    }
                    row
                }
                None => Value::Null,
            })
        };
        row = listed(&found)?;
        parent_row = listed(&parent)?;
        author = match &found {
            Some(c) => {
                let link = templates.author_link(c.id).or_else(|_| port_failed(p))?;
                p.helpers.entity_decode(&p.helpers.strip_all_tags(&link))
            }
            None => String::new(),
        };
        can_edit_posts = p.identity.can(user, "edit_posts", &[]);
        lists = Some(if can_edit_posts {
            dashboard_comment_list_views(p, user)?
        } else {
            Value::map([
                ("views", Value::List(Vec::new())),
                ("viewsHtml", Value::Null),
            ])
        });
        Ok(Value::Null)
    })?;
    let lists = lists.unwrap_or(Value::Null);

    let undo = undo(p, a, &status, &author);
    let counts = comments.counts(None).or_else(|_| port_failed(p))?;
    let glance = glance_comments(p, user)?;
    let moderated = int(counts.moderated);
    let mut answer = Value::map([
        ("id", int(a.id)),
        (
            "postId",
            found.as_ref().map_or(Value::Int(0), |c| int(c.post_id)),
        ),
        ("status", Value::from(status)),
        ("changed", Value::Bool(a.changed)),
        ("row", row.clone()),
        ("undo", undo),
        ("views", lists.get("views").cloned().unwrap_or(Value::Null)),
        (
            "viewsHtml",
            lists.get("viewsHtml").cloned().unwrap_or(Value::Null),
        ),
        ("glance", glance),
        ("pending", moderated.clone()),
        ("menuCounts", Value::map([("edit-comments.php", moderated)])),
    ]);
    if a.parent_id > 0
        && let Value::Map(map) = &mut answer
    {
        map.insert("parentRow".to_owned(), parent_row.clone());
    }

    // The rows' own areas (`nonces`), then the avatars and the views', in the order each is first needed.
    let mut unavailable = row_areas;
    if (!matches!(row, Value::Null) || !matches!(parent_row, Value::Null))
        && row_avatars_unavailable(p)?
    {
        unavailable.push("avatars");
    }
    if can_edit_posts && views_html_unavailable(p) {
        unavailable.push("list-tables");
    }
    if !unavailable.is_empty() {
        answer = with_unavailable(answer, &unavailable);
    }
    checked(p, Ok(answer))
}

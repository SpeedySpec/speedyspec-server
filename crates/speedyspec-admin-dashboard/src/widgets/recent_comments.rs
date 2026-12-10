//! The Recent Comments widget's data: `_wp_admin_dashboard_recent_comments()` ([`recent_comments`]). The comments
//! are found as `wp_dashboard_recent_comments()` finds them (pages of 25, then 50, until five the user may see); each
//! row, the views below them and whether the user sees a comment are the Dashboard's shared pieces
//! (`speedyspec_admin_content::comments`, 7C's Ruling C9), which [`comment_row`] also answers for one comment.
//!
//! Pattern: Transaction Script.

use speedyspec_admin_content::ContentPorts;
use speedyspec_admin_content::comments::{
    dashboard_comment_list_views, dashboard_comment_row_areas, row_avatars_unavailable,
    user_sees_comment, views_html_unavailable,
};
use speedyspec_admin_content::errors::{checked, internal, port_failed, require};
use speedyspec_admin_contracts::AdminError;
use speedyspec_operation_contracts::Value;
use speedyspec_php_serialize::{PhpKey, PhpValue};
use speedyspec_wp_comments_contracts::Comment;

use super::{WidgetOutcome, outcome_of};

/// How many comments the widget lists.
const TOTAL_ITEMS: usize = 5;

/// The buttons of the reply form's editor, as `wp_comment_reply()` starts it.
const REPLY_BUTTONS: &str = "strong,em,link,block,del,ins,img,ul,ol,li,code,close";

/// `_wp_admin_dashboard_recent_comments()` for the signed-in `user`: `{comments, views, viewsHtml, replyForm}`.
///
/// `comments` unbound makes the widget unavailable. The rest answers its part as `null` and names its area (R5):
/// `nonces` (a row's `actions`), `avatars` (a row's `avatar`, when avatars are on) and `list-tables` (`viewsHtml`,
/// when `comment_status_links` or `views_dashboard` is hooked).
pub fn recent_comments(p: &ContentPorts, user: u64) -> WidgetOutcome {
    match build(p, user) {
        Ok((data, areas)) if areas.is_empty() => WidgetOutcome::Data(data),
        Ok((data, areas)) => WidgetOutcome::Partial(data, areas),
        Err(error) => outcome_of(error),
    }
}

/// `$comments_query`: `number`, `offset`, then `status` `approve` for a user who may not edit posts.
fn comments_query(number: i64, offset: i64, approved_only: bool) -> PhpValue {
    let key = |k: &str| PhpKey::Str(k.as_bytes().to_vec());
    let mut query = vec![
        (key("number"), PhpValue::Int(number)),
        (key("offset"), PhpValue::Int(offset)),
    ];
    if approved_only {
        query.push((key("status"), PhpValue::Str(b"approve".to_vec())));
    }
    PhpValue::Array(query)
}

fn build(p: &ContentPorts, user: u64) -> Result<(Value, Vec<&'static str>), AdminError> {
    let comments = require(&p.comments, "comments")?;
    require(&p.comment_templates, "comments")?;
    let me = Some(user);

    let total = i64::try_from(TOTAL_ITEMS).unwrap_or(5);
    let (mut number, mut offset) = (total * 5, 0);
    let approved_only = !p.identity.can(me, "edit_posts", &[]);
    let mut found: Vec<Comment> = Vec::with_capacity(TOTAL_ITEMS);
    'pages: loop {
        let possible = comments
            .ids(comments_query(number, offset, approved_only))
            .or_else(|_| port_failed(p))?;
        if possible.is_empty() {
            break;
        }
        for id in possible {
            // `get_comments()` gave the comment itself; one gone since is not listed.
            let Some(comment) = comments.get(id).or_else(|_| port_failed(p))? else {
                continue;
            };
            if !user_sees_comment(p, me, &comment) {
                continue;
            }
            found.push(comment);
            if found.len() == TOTAL_ITEMS {
                break 'pages;
            }
        }
        offset += number;
        number = total * 10;
        // `while ( $comments_count < $total_items )`: always true here, the fifth having ended the search.
    }

    let mut areas: Vec<&'static str> = Vec::new();
    let mut rows = Vec::with_capacity(found.len());
    for comment in &found {
        let (row, missing) = dashboard_comment_row_areas(p, me, comment)?;
        for area in missing {
            if !areas.contains(&area) {
                areas.push(area);
            }
        }
        rows.push(row);
    }
    if !rows.is_empty() && row_avatars_unavailable(p)? {
        areas.push("avatars");
    }

    let mut views = Value::List(Vec::new());
    let mut views_html = Value::Null;
    if !found.is_empty() && p.identity.can(me, "edit_posts", &[]) {
        let lists = dashboard_comment_list_views(p, me)?;
        views = lists.get("views").cloned().unwrap_or(Value::Null);
        views_html = lists.get("viewsHtml").cloned().unwrap_or(Value::Null);
        if views_html_unavailable(p) {
            areas.push("list-tables");
        }
    }

    let quicktags = p.helpers.quicktags_settings("replycontent", REPLY_BUTTONS);
    let data = Value::map([
        ("comments", Value::List(rows)),
        ("views", views),
        ("viewsHtml", views_html),
        // As wp_comment_reply() starts the reply form's editor.
        ("replyForm", Value::map([("quicktags", quicktags)])),
    ]);
    checked(p, Ok((data, areas)))
}

/// `wp_admin_dashboard_comment_row( get_comment( $id ) )` for the signed-in `user`: the comment's Recent Comments row,
/// and the areas it was built without (`nonces`), which the caller names in `unavailable` (R5). `comments` unbound
/// answers its 501.
pub fn comment_row(
    p: &ContentPorts,
    user: u64,
    id: u64,
) -> Result<(Value, Vec<&'static str>), AdminError> {
    let comments = require(&p.comments, "comments")?;
    match comments.get(id).or_else(|_| port_failed(p))? {
        Some(comment) => dashboard_comment_row_areas(p, Some(user), &comment),
        // The reference's parameter is a `WP_Comment`: called without one, PHP's TypeError is a 500.
        None => Err(internal(p)),
    }
}

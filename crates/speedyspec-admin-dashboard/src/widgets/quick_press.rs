//! The Quick Draft widget's data: `_wp_admin_dashboard_quick_draft()` ([`quick_press`]), over the Quick Draft's own
//! pieces ([`crate::quick_draft`]): the auto-draft the form saves (created, or the user's last one reused) and the
//! drafts list.
//!
//! Pattern: Transaction Script.

use speedyspec_admin_content::errors::require;
use speedyspec_admin_content::{ContentPorts, HookArg, php_string};
use speedyspec_admin_contracts::AdminError;
use speedyspec_operation_contracts::Value;

use super::{WidgetOutcome, outcome_of, widget_failed};
use crate::quick_draft::{dashboard_drafts, quick_draft_post};

/// `_wp_admin_dashboard_quick_draft()` for the signed-in `user`: `{canEdit: false}` for a user who may not edit posts;
/// otherwise `{canEdit, postId, titleLabel, drafts}`, `titleLabel` being `enter_title_here` (given the auto-draft)
/// kept to the inline markup. Every area it calls is resolved before the auto-draft is made: `posts` and
/// `post-editing` unbound make the widget unavailable.
pub fn quick_press(p: &ContentPorts, user: u64) -> WidgetOutcome {
    if !p.identity.can(Some(user), "edit_posts", &[]) {
        return WidgetOutcome::Data(Value::map([("canEdit", Value::Bool(false))]));
    }
    match build(p, user) {
        Ok(data) => WidgetOutcome::Data(data),
        Err(error) => outcome_of(error),
    }
}

fn build(p: &ContentPorts, user: u64) -> Result<Value, AdminError> {
    require(&p.posts, "posts")?;
    require(&p.post_query, "posts")?;
    require(&p.post_editing, "post-editing")?;

    let id = quick_draft_post(p, user)?;
    let post_id = u64::try_from(id).unwrap_or(0);
    let h = p.helpers.as_ref();
    let label = h
        .apply_filters_with(
            "enter_title_here",
            &[
                HookArg::Value(Value::from(h.translate("Title"))),
                HookArg::Post(post_id),
            ],
        )
        .map_err(|_| widget_failed())?;
    let title_label = h.kses_inline(&php_string(&label));
    let drafts = dashboard_drafts(p, user)?;
    Ok(Value::map([
        ("canEdit", Value::Bool(true)),
        ("postId", Value::Int(id)),
        ("titleLabel", Value::from(title_label)),
        ("drafts", drafts),
    ]))
}

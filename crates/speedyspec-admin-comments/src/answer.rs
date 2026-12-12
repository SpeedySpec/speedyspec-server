//! The answer of a comment write: the controller's `answer()` and `wp_admin_comment_answer()`, the builder per
//! screen (after `wp_admin_comment_answer_builders`), the Dashboard's for a screen it does not list.
//!
//! Pattern: Strategy (the builder per `screen`, behind `AnswerBuilders`: a core builder runs in Rust,
//! [`crate::builders`], a plugin's is a PHP callable whose failure the adapter answers, `wp_die` with its status or 500
//! `internal_server_error`).

use speedyspec_admin_content::ContentPorts;
use speedyspec_admin_content::errors::internal;
use speedyspec_admin_contracts::{AdminCall, AdminError, AnswerFamily, BuiltAnswer, CoreBuilder};
use speedyspec_operation_contracts::Value;

use crate::args::param;
use crate::builders::{edit_answer, list_answer, moderate_answer, moderation_answer};

/// `wp_admin_comment_answer_builders()`'s core builders, by screen, in its order.
pub(crate) const CORE_BUILDERS: [CoreBuilder; 4] = [
    CoreBuilder {
        screen: "dashboard",
        function: "_wp_admin_dashboard_comment_answer",
    },
    CoreBuilder {
        screen: "edit-comments",
        function: "wp_admin_comments_list_answer",
    },
    CoreBuilder {
        screen: "comment",
        function: "_wp_admin_comment_edit_answer",
    },
    CoreBuilder {
        screen: "comment-moderate",
        function: "_wp_admin_comment_moderate_answer",
    },
];

/// What was done, as `wp_admin_comment_answer()` gives it to the screen's builder.
#[derive(Clone, Debug, PartialEq)]
pub struct AnswerArgs {
    /// The comment changed (for a reply, the reply).
    pub id: u64,
    /// The comment's post, known before a deletion.
    pub post_id: u64,
    pub changed: bool,
    /// A moderation status, `delete`, `reply` or `edit`.
    pub action: String,
    /// The query of the list the answer is for.
    pub list: Value,
    /// For a reply, the comment replied to; else 0.
    pub parent_id: u64,
    /// The edit form's `referredby`, or empty.
    pub referer: String,
}

fn int(id: u64) -> Value {
    Value::Int(i64::try_from(id).unwrap_or(i64::MAX))
}

impl AnswerArgs {
    /// The arguments as the builder is called with them, in the controller's order: `id, postId, changed, action,
    /// list, parentId, referer`.
    pub fn to_value(&self) -> Value {
        Value::map([
            ("id", int(self.id)),
            ("postId", int(self.post_id)),
            ("changed", Value::Bool(self.changed)),
            ("action", Value::from(self.action.as_str())),
            ("list", self.list.clone()),
            ("parentId", int(self.parent_id)),
            ("referer", Value::from(self.referer.as_str())),
        ])
    }
}

/// What the controller's `answer()` reads of the request: `is_string( $request['screen'] )` or `dashboard`,
/// `is_array( $request['list'] )` or `[]`, `is_string( $request['referredby'] )` or `''`.
pub fn answer_args(call: &AdminCall) -> (String, Value, String) {
    let screen = match param(call, "screen") {
        Some(Value::String(screen)) => screen.clone(),
        _ => "dashboard".to_owned(),
    };
    let list = match param(call, "list") {
        Some(list @ (Value::List(_) | Value::Map(_))) => list.clone(),
        _ => Value::List(Vec::new()),
    };
    let referer = match param(call, "referredby") {
        Some(Value::String(referer)) => referer.clone(),
        _ => String::new(),
    };
    (screen, list, referer)
}

/// `wp_admin_comment_answer( $screen, $args )`: the request's screen's builder. A plugin's answers what it gave (a
/// builder that dies or throws answers its failure, as the adapter maps it); a core builder runs in Rust.
pub fn answer(p: &ContentPorts, call: &AdminCall, args: AnswerArgs) -> Result<Value, AdminError> {
    let (screen, _, _) = answer_args(call);
    let built = p.answers.build(
        AnswerFamily::Comment,
        &CORE_BUILDERS,
        &screen,
        "_wp_admin_dashboard_comment_answer",
        &args.to_value(),
    )?;
    match built {
        BuiltAnswer::Plugin(answer) => Ok(answer),
        BuiltAnswer::Core("_wp_admin_dashboard_comment_answer") => {
            moderation_answer(p, call.user, &args)
        }
        BuiltAnswer::Core("wp_admin_comments_list_answer") => list_answer(p, call.user, &args),
        BuiltAnswer::Core("_wp_admin_comment_edit_answer") => edit_answer(p, &args),
        BuiltAnswer::Core("_wp_admin_comment_moderate_answer") => moderate_answer(p, &args),
        // Unreachable: `build` answers only a function of CORE_BUILDERS or the fallback, all matched above.
        BuiltAnswer::Core(_) => Err(internal(p)),
    }
}

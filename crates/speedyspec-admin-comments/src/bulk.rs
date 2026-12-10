//! `comments/bulk` POST: the Comments list's bulk actions, Undo, and Empty Spam or Trash, as the controller's
//! `bulk_items()` runs them: `wp_admin_bulk_comments()` ([`bulk_comments`]) in the `edit-comments` screen
//! (`_wp_admin_comments_bulk_in_screen()` over `wp_admin_bulk_in_screen()`), answering where to go
//! (`wp_admin_redirect_target()`).
//!
//! The order is the reference's: the arguments (the REST server's validation), the permission check (`check_list`),
//! no action (back to the list, nothing run, no area needed), `delete_all`'s parameters (400) and its read
//! (`wp_admin_comments_to_empty()`, Ruling C8), no ids with an action other than `delete` (back to the list), the
//! comment writes for a core action or `untrash` (501 before the screen is entered; a plugin's action needs none,
//! Ruling C5), then the action in the screen (Ruling C6).
//!
//! The write is not wrapped in `WriteScope` (Ruling C3): the reference's `bulk_items()` neither empties `$_POST` nor
//! captures `wp_die`. A plugin handler's `WP_Error` answers 500 `internal_server_error`, as the reference's
//! `(string) apply_filters( ... )` of it throws and nothing catches it (standing Ruling 4: comments casts, it never
//! checks `is_wp_error( $done['result'] )`).
//!
//! Patterns: Transaction Script ([`bulk_comments`], [`bulk_redirect_to`], after the reference functions); Template
//! Method (the screen bracket, `BulkActions::in_screen`, and `bulk_comments`' `try`/`finally` around the deferred
//! counting); Strategy (the action table: the core writes, else the plugins' `handle_bulk_actions-edit-comments`
//! filter); Value Object ([`BulkCounts`]).

use speedyspec_admin::redirect_target;
use speedyspec_admin::text::rawurlencode;
use speedyspec_admin_content::errors::{failed, internal, port_failed, require};
use speedyspec_admin_content::{
    Args, ContentHelpers, ContentPorts, ContentPortsFactory, ScalarQuery, TextRedirects,
    absint_ids, php_string,
};
use speedyspec_admin_contracts::{
    AdminCall, AdminError, AdminReply, BulkHandlers, PlainRouteHandler,
};
use speedyspec_admin_shell::ShellFailure;
use speedyspec_admin_shell::errors::error;
use speedyspec_operation_contracts::Value;
use speedyspec_wp_comments_contracts::{CommentWriteError, CommentWrites, SetStatus};

use crate::args::{CommentRoute, parse};
use crate::permissions::check_list;

/// The core bulk actions: no `handle_bulk_actions-edit-comments` filter for these (`untrash` gets its write and the
/// filter, as the classic screen).
pub(crate) const CORE_BULK: [&str; 6] =
    ["approve", "unapprove", "spam", "unspam", "trash", "delete"];

/// `_wp_admin_comments_message_args()`: the bulk messages' query arguments.
pub(crate) const MESSAGE_ARGS: [&str; 8] = [
    "trashed",
    "untrashed",
    "deleted",
    "spammed",
    "unspammed",
    "approved",
    "unapproved",
    "ids",
];

/// The actions with a comment write: the core ones and `untrash`.
fn writes_comments(action: &str) -> bool {
    CORE_BULK.contains(&action) || action == "untrash"
}

/// The comments changed, by action, as `wp_admin_bulk_comments()` counts them.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct BulkCounts {
    pub approved: u64,
    pub unapproved: u64,
    pub spammed: u64,
    pub unspammed: u64,
    pub trashed: u64,
    pub untrashed: u64,
    pub deleted: u64,
}

impl BulkCounts {
    /// The message arguments, in the reference's order, each only when not zero.
    pub fn query_args(&self) -> Vec<(String, String)> {
        [
            ("approved", self.approved),
            ("unapproved", self.unapproved),
            ("spammed", self.spammed),
            ("unspammed", self.unspammed),
            ("trashed", self.trashed),
            ("untrashed", self.untrashed),
            ("deleted", self.deleted),
        ]
        .into_iter()
        .filter(|(_, n)| *n > 0)
        .map(|(name, n)| (name.to_owned(), n.to_string()))
        .collect()
    }
}

/// `rawurlencode_deep( $list )`: the values encoded, the keys as they are.
fn encoded(list: &ScalarQuery) -> Vec<(String, String)> {
    list.0
        .iter()
        .map(|(key, value)| (key.clone(), rawurlencode(value)))
        .collect()
}

/// `add_query_arg( rawurlencode_deep( _wp_admin_comments_scalar_query( $list ) ), admin_url( 'edit-comments.php' ) )`:
/// the list's URL, where no action and no ids go back to.
fn list_url(h: &dyn ContentHelpers, list: &ScalarQuery) -> String {
    h.add_query_arg(&encoded(list), &h.admin_url("edit-comments.php"))
}

/// `_wp_admin_comments_bulk_redirect_to( $list )`: the list's URL without the message arguments, with `paged` (at
/// least 1), as the classic bulk handler builds it from its referer.
pub fn bulk_redirect_to(h: &dyn ContentHelpers, list: &ScalarQuery) -> String {
    let mut redirect_to = h.admin_url("edit-comments.php");
    if !list.is_empty() {
        redirect_to = h.add_query_arg(&encoded(list), &redirect_to);
    }
    let redirect_to = h.remove_query_arg(&MESSAGE_ARGS, &redirect_to);
    // As WP_List_Table::get_pagenum() before the items are prepared.
    let pagenum = list
        .get("paged")
        .and_then(|paged| absint_ids(&Value::from(paged)).first().copied())
        .unwrap_or(0);
    h.add_query_arg(
        &[("paged".to_owned(), pagenum.max(1).to_string())],
        &redirect_to,
    )
}

/// `_wp_admin_comments_bulk_query( $list )`: the list's scalar query without the message arguments, the query the
/// screen is entered with.
pub fn bulk_query(list: &ScalarQuery) -> ScalarQuery {
    list.without(&MESSAGE_ARGS)
}

/// A comment write's result as `wp_admin_bulk_comments()` treats it: dropped. Without `$wp_error` the core functions
/// return no `WP_Error`; a failure they cannot hide is a port's failure.
fn written(p: &ContentPorts, result: Result<bool, CommentWriteError>) -> Result<(), AdminError> {
    match result {
        Ok(_) | Err(CommentWriteError::Refused { .. }) => Ok(()),
        Err(_) => port_failed(p),
    }
}

/// The `try` of `wp_admin_bulk_comments()`: each id the user may edit (`edit_comment`) written and counted (whatever
/// the write returns, as the reference counts), then the filter for an action that is not core.
#[allow(clippy::too_many_arguments)]
fn bulk_loop(
    p: &ContentPorts,
    user: Option<u64>,
    writes: Option<&dyn CommentWrites>,
    action: &str,
    ids: &[u64],
    redirect_to: &mut String,
    counts: &mut BulkCounts,
    handlers: &dyn BulkHandlers,
) -> Result<(), AdminError> {
    let as_int = |id: u64| Value::Int(i64::try_from(id).unwrap_or(i64::MAX));
    for id in ids {
        // Check the permissions on each.
        if !p.identity.can(user, "edit_comment", &[as_int(*id)]) {
            continue;
        }
        let (Some(w), true) = (writes, writes_comments(action)) else {
            // A plugin's action: the loop writes nothing.
            continue;
        };
        let id = *id;
        let count = match action {
            "approve" => {
                written(p, w.set_status(id, SetStatus::Approve, false))?;
                &mut counts.approved
            }
            "unapprove" => {
                written(p, w.set_status(id, SetStatus::Hold, false))?;
                &mut counts.unapproved
            }
            "spam" => {
                written(p, w.spam(id))?;
                &mut counts.spammed
            }
            "unspam" => {
                written(p, w.unspam(id))?;
                &mut counts.unspammed
            }
            "trash" => {
                written(p, w.trash(id))?;
                &mut counts.trashed
            }
            "untrash" => {
                written(p, w.untrash(id))?;
                &mut counts.untrashed
            }
            "delete" => {
                written(p, w.delete(id, false))?;
                &mut counts.deleted
            }
            // `writes_comments()` holds only the actions above.
            _ => return Err(internal(p)),
        };
        *count += 1;
    }

    if !CORE_BULK.contains(&action) {
        let ids = Value::List(ids.iter().map(|id| as_int(*id)).collect());
        // `(string)` of a handler's WP_Error throws in PHP 8, and nothing catches it: WordPress's fatal error handler
        // answers.
        let given = handlers
            .apply(&[Value::from(redirect_to.as_str()), Value::from(action), ids])
            .map_err(|refusal| match refusal {
                AdminError::Handler { .. } => failed(
                    p,
                    ShellFailure::Thrown {
                        detail: "Object of class WP_Error could not be converted to string"
                            .to_owned(),
                    },
                ),
                other => other,
            })?;
        *redirect_to = php_string(&given);
    }
    Ok(())
}

/// `wp_admin_bulk_comments( $action, $comment_ids, $redirect_to )`, run in the screen: counting deferred, each id the
/// user may edit written ([`bulk_loop`]), counting turned back on also when a write or a hook failed (`finally`),
/// then the counts and, after Trash or Spam, every given id (`ids`) added to the URL.
///
/// `writes` is `None` only for a plugin's action with `comments` unbound: no Rust comment write happens, so counting
/// is not deferred (Ruling C5).
pub fn bulk_comments(
    p: &ContentPorts,
    user: Option<u64>,
    writes: Option<&dyn CommentWrites>,
    action: &str,
    ids: &[u64],
    redirect_to: &str,
    handlers: &dyn BulkHandlers,
) -> Result<String, AdminError> {
    let mut counts = BulkCounts::default();
    let mut redirect_to = redirect_to.to_owned();

    if let Some(w) = writes {
        w.defer_counting(true).or_else(|_| port_failed(p))?;
    }
    let looped = bulk_loop(
        p,
        user,
        writes,
        action,
        ids,
        &mut redirect_to,
        &mut counts,
        handlers,
    );
    // Also when a hook failed: the deferred counts are written, and counting is not left deferred.
    if let Some(w) = writes {
        let flushed = w.defer_counting(false).or_else(|_| port_failed(p));
        // As PHP's `finally`: a failure there replaces the loop's.
        flushed?;
    }
    looped?;

    let h = p.helpers.as_ref();
    let args = counts.query_args();
    if !args.is_empty() {
        redirect_to = h.add_query_arg(&args, &redirect_to);
    }
    if counts.trashed > 0 || counts.spammed > 0 {
        let all: Vec<String> = ids.iter().map(u64::to_string).collect();
        redirect_to = h.add_query_arg(&[("ids".to_owned(), all.join(","))], &redirect_to);
    }
    Ok(redirect_to)
}

/// `! empty( $request[ $name ] )`, of the parsed arguments: both are strings once checked, so empty is `""` or `"0"`.
fn given(args: &Args, name: &str) -> Option<String> {
    args.str(name)
        .filter(|value| !value.is_empty() && *value != "0")
        .map(str::to_owned)
}

/// `comments/bulk` POST: the arguments (400), `get_items_permissions_check()` (401, 403: `edit_posts`), then the
/// bulk action and the answer: where to go, a handler's redirect winning over the loop's URL.
pub(crate) struct BulkComments {
    pub(crate) ports: ContentPortsFactory,
}

impl PlainRouteHandler for BulkComments {
    fn handle(&self, call: &AdminCall) -> Result<AdminReply, AdminError> {
        let p = (self.ports)();
        let args = match parse(&p, call, CommentRoute::Bulk) {
            Ok(args) => args,
            Err(reply) => return Ok(reply),
        };
        check_list(&p, call)?;
        let user = call.user;

        let h = p.helpers.as_ref();
        let mut action = args.get("action").map(php_string).unwrap_or_default();
        let list = match args.get("list") {
            Some(list @ (Value::List(_) | Value::Map(_))) => ScalarQuery::from_list(list),
            _ => ScalarQuery::default(),
        };
        let fallback = h.admin_url("edit-comments.php");
        let target = |url: &str| {
            AdminReply::ok(redirect_target(url, &fallback, &TextRedirects(h)).to_value())
        };

        // As edit-comments.php: no action (the "Bulk actions" placeholder) runs nothing.
        if action.is_empty() || action == "-1" {
            return Ok(target(&list_url(h, &list)));
        }

        let ids = if action == "delete_all" {
            let (Some(status), Some(timestamp)) = (
                given(&args, "emptyStatus"),
                given(&args, "pagegenTimestamp"),
            ) else {
                return Err(error(
                    "rest_missing_callback_param",
                    h.translate("Emptying needs the status and the time of the list."),
                    400,
                ));
            };
            let comments = require(&p.comments, "comments")?;
            action = "delete".to_owned();
            comments
                .ids_to_empty(&status, &timestamp)
                .or_else(|_| port_failed(&p))?
        } else {
            absint_ids(args.get("ids").unwrap_or(&Value::Null))
        };

        // As the classic screen without comments: back to the list.
        if ids.is_empty() && action != "delete" {
            return Ok(target(&list_url(h, &list)));
        }

        // Every port a core action (or `untrash`) calls, before the screen is entered; a plugin's action needs none.
        let writes = if writes_comments(&action) {
            Some(require(&p.comment_writes, "comments")?)
        } else {
            p.comment_writes.clone()
        };

        let redirect_to = bulk_redirect_to(h, &list);
        let query = bulk_query(&list);
        let done = p
            .bulk
            .in_screen("edit-comments", &query.0, None, &mut |handlers| {
                bulk_comments(
                    &p,
                    user,
                    writes.as_deref(),
                    &action,
                    &ids,
                    &redirect_to,
                    handlers,
                )
                .map(Value::String)
            })?;

        // What `$run` threw ends the request, a handler's captured redirect with it; else the redirect wins.
        let result = done.result?;
        let url = match done.redirect {
            Some(redirect) => redirect,
            None => php_string(&result),
        };
        Ok(target(&url))
    }
}

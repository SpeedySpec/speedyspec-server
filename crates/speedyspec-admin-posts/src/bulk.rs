//! `POST posts/bulk`: the Posts list's bulk actions, Bulk Edit, Undo and Empty Trash, as
//! `WP_REST_Admin_Posts_Controller::bulk_items()` runs them: `wp_admin_bulk_posts()` in the list's classic screen
//! (`wp_admin_bulk_in_screen()`), inside `_wp_admin_without_posted_body()`, answering where to go
//! (`wp_admin_redirect_target()`).
//!
//! The order is the reference's: the arguments (the REST server's validation), the permission check (`check_list`),
//! the list's URL, no action and no ids (back to the list, nothing run), Bulk Edit's fields (400), then every area the
//! action calls (501, before anything changes), then the action. Each refusal `wp_admin_bulk_posts()` returns is made
//! text once (`_wp_admin_rest_text_error()`) where it is met; a plugin handler's `WP_Error` is a fatal (500), as PHP's
//! `(string)` of it throws.
//!
//! Patterns: Transaction Script (`bulk_posts`, `posts_to_empty`, after the reference functions); Template Method (the
//! brackets, `WriteScope::without_posted_body` and `BulkActions::in_screen`); Strategy (the action table: the core
//! actions, else the plugins' `handle_bulk_actions-edit-{post_type}` filter; the delete path per post type).

use speedyspec_admin::redirect_target;
use speedyspec_admin_content::errors::{
    checked, failed, internal, require, run_without_posted_body, text_error,
};
use speedyspec_admin_content::{
    ArgSpec, ArgType, ContentPorts, ContentPortsFactory, FormValue, FormValues,
    POSTS_TRANSIENT_ARGS, ScalarQuery, TextRedirects, absint_ids, form_values, parse_args,
    posts_sendback,
};
use speedyspec_admin_contracts::{
    AdminCall, AdminError, AdminReply, BulkHandlers, BulkRun, PlainRouteHandler,
};
use speedyspec_admin_shell::ShellFailure;
use speedyspec_admin_shell::errors::error;
use speedyspec_operation_contracts::Value;
use speedyspec_php_serialize::semantics::is_empty;
use speedyspec_php_serialize::{PhpKey, PhpValue};
use speedyspec_wp_posts_contracts::{EditRefused, Filter, PostArg, PostId, PostRef, PostReturn};

use crate::permissions::check_list;

/// `wp_admin_bulk_edit_fields()`: the Bulk Edit form's fields a bulk edit takes from its caller.
pub(crate) const BULK_EDIT_FIELDS: [&str; 11] = [
    "post_author",
    "comment_status",
    "ping_status",
    "_status",
    "sticky",
    "post_format",
    "post_parent",
    "page_template",
    "post_category",
    "indeterminate_post_category",
    "tax_input",
];

/// The classic form's arguments `wp_admin_bulk_posts()` removes from the URL it answers.
pub(crate) const BULK_REMOVED_ARGS: [&str; 10] = [
    "action",
    "action2",
    "tags_input",
    "post_author",
    "comment_status",
    "ping_status",
    "_status",
    "post",
    "bulk_edit",
    "post_view",
];

/// The Bulk Edit fields `form_values()` keeps as arrays.
const BULK_ARRAY_FIELDS: [&str; 3] = ["post_category", "indeterminate_post_category", "tax_input"];

/// `wp_admin_bulk_posts()`'s `$args`.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct BulkPostsArgs {
    /// Whether `untrash` is the Undo of a move to the Trash.
    pub undo: bool,
    /// The Bulk Edit form's fields, slashed, as `bulk_edit_posts()` takes them.
    pub fields: Option<PhpValue>,
}

/// The route's handler.
pub(crate) struct Bulk {
    pub(crate) ports: ContentPortsFactory,
}

impl Bulk {
    fn specs() -> Vec<ArgSpec> {
        vec![
            ArgSpec::new("postType", ArgType::String).required(),
            ArgSpec::new("action", ArgType::String).required(),
            ArgSpec::new("ids", ArgType::Array(Some(Box::new(ArgType::Integer))))
                .default(Value::List(Vec::new())),
            ArgSpec::new("undo", ArgType::Boolean).default(Value::Bool(false)),
            ArgSpec::new("fields", ArgType::Object).default(Value::List(Vec::new())),
            ArgSpec::new("emptyStatus", ArgType::String),
            ArgSpec::new("list", ArgType::Object).default(Value::List(Vec::new())),
        ]
    }
}

impl PlainRouteHandler for Bulk {
    fn handle(&self, call: &AdminCall) -> Result<AdminReply, AdminError> {
        let p = (self.ports)();
        let args = match parse_args(&p, call, &Self::specs()) {
            Ok(args) => args,
            Err(reply) => return Ok(reply),
        };
        let user = call.user;
        check_list(&p, user, args.get("postType").unwrap_or(&Value::Null))?;

        let post_type = args.str("postType").unwrap_or_default().to_owned();
        let mut action = args.str("action").unwrap_or_default().to_owned();
        let list = match args.get("list") {
            Some(list @ (Value::List(_) | Value::Map(_))) => list.clone(),
            _ => Value::List(Vec::new()),
        };
        let h = p.helpers.as_ref();
        let sendback = posts_sendback(h, &post_type, &ScalarQuery::from_list(&list));
        let fallback = if post_type == "post" {
            h.admin_url("edit.php")
        } else {
            h.add_query_arg(
                &[("post_type".to_owned(), post_type.clone())],
                &h.admin_url("edit.php"),
            )
        };
        let target = |url: &str| {
            AdminReply::ok(redirect_target(url, &fallback, &TextRedirects(h)).to_value())
        };
        let mut bulk_args = BulkPostsArgs {
            undo: args.bool("undo").unwrap_or(false),
            fields: None,
        };

        // As edit.php: no action (the "Bulk actions" placeholder) runs nothing.
        if action.is_empty() || action == "-1" {
            return Ok(target(&sendback));
        }

        let ids = if action == "delete_all" {
            // `post-editing` is required inside, after the status is checked, as the reference checks it first.
            let status = match args.get("emptyStatus") {
                Some(status) => php_string(status),
                None => list_value(&list, "post_status").map_or_else(String::new, php_string),
            };
            action = "delete".to_owned();
            posts_to_empty(&p, &post_type, &status)?
        } else {
            absint_ids(args.get("ids").unwrap_or(&Value::Null))
        };

        // As the classic screen without posts: back to the list.
        if ids.is_empty() {
            return Ok(target(&sendback));
        }

        if action == "edit" {
            let given = form_values(
                args.get("fields").unwrap_or(&Value::Null),
                &BULK_EDIT_FIELDS,
                &BULK_ARRAY_FIELDS,
            )
            .map_err(|shape| shape.error(&p))?;
            // Never empty: bulk_edit_posts() would read `$_POST` instead.
            let mut fields = FormValues::default();
            fields
                .0
                .insert("_status".to_owned(), FormValue::Text("-1".to_owned()));
            fields.0.extend(given.0);
            fields.0.insert(
                "post".to_owned(),
                FormValue::List(
                    ids.iter()
                        .map(|id| FormValue::Text(id.to_string()))
                        .collect(),
                ),
            );
            fields
                .0
                .insert("post_type".to_owned(), FormValue::Text(post_type.clone()));
            fields
                .0
                .insert("bulk_edit".to_owned(), FormValue::Text("Update".to_owned()));
            bulk_args.fields = Some(fields.slashed());
        }

        // Every area the action calls, before anything changes.
        resolve(&p, &action, &ids, bulk_args.undo)?;

        // As edit.php's address: the list's filters, and the post type when the list names it (the posts list does
        // not).
        let mut query = ScalarQuery::from_list(&list)
            .without(POSTS_TRANSIENT_ARGS)
            .0;
        if post_type != "post" {
            match query.iter_mut().find(|(key, _)| key == "post_type") {
                Some(entry) => entry.1 = post_type.clone(),
                None => query.push(("post_type".to_owned(), post_type.clone())),
            }
        }

        let screen = format!("edit-{post_type}");
        let mut done: Option<BulkRun> = None;
        run_without_posted_body(&p, &mut || {
            let run = p.bulk.in_screen(&screen, &query, None, &mut |handlers| {
                bulk_posts(
                    &p, user, &post_type, &action, &ids, &sendback, &bulk_args, handlers,
                )
                .map(Value::String)
            })?;
            done = Some(run);
            Ok(Value::Null)
        })
        .map_err(|refused| text_error(&p, refused))?;

        let Some(done) = done else {
            return Err(internal(&p));
        };
        let url = match done.redirect {
            Some(redirect) => redirect,
            // The refusals are already text: made so where they were met.
            None => php_string(&done.result?),
        };
        Ok(target(&url))
    }
}

/// The areas `action` calls, resolved before it runs: an unbound one answers 501 and nothing has changed. `delete`
/// reads the posts (once `posts` is known to be bound) to know whether it deletes an attachment.
fn resolve(p: &ContentPorts, action: &str, ids: &[u64], undo: bool) -> Result<(), AdminError> {
    match action {
        "trash" => {
            require(&p.post_writes, "posts")?;
            require(&p.post_locks, "post-editing")?;
        }
        "untrash" => {
            require(&p.post_writes, "posts")?;
            if undo {
                require(&p.post_editing, "post-editing")?;
            }
        }
        "delete" => {
            let posts = require(&p.posts, "posts")?;
            require(&p.post_writes, "posts")?;
            for id in ids {
                let post = posts
                    .get(PostRef::Id(PostId(*id)), Filter::Raw)
                    .or_else(|_| checked(p, Err(internal(p))))?;
                if post.is_some_and(|post| post.post_type.as_str() == "attachment") {
                    require(&p.attachments, "media")?;
                    break;
                }
            }
        }
        "edit" => {
            require(&p.post_editing, "post-editing")?;
        }
        _ => {}
    }
    Ok(())
}

/// `wp_admin_posts_to_empty( $post_type, $post_status )`: the posts Empty Trash deletes. The status is sanitized to
/// `[a-z0-9_-]` and must be registered; none otherwise.
pub(crate) fn posts_to_empty(
    p: &ContentPorts,
    post_type: &str,
    status: &str,
) -> Result<Vec<u64>, AdminError> {
    let status: String = status
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-'))
        .collect();

    // Validate the post status exists.
    if !p.helpers.post_status_exists(&status) {
        return Ok(Vec::new());
    }

    let editing = require(&p.post_editing, "post-editing")?;
    editing
        .ids_to_empty(post_type, &status)
        .or_else(|_| checked(p, Err(internal(p))))
}

/// `wp_admin_bulk_posts( $post_type, $action, $post_ids, $sendback, $args )`: runs `action` on the posts as the
/// classic list does, each id checked inside the loop (the first refusal stops it, the posts before it changed), and
/// answers the URL with the message arguments, the classic form's arguments removed.
///
/// A refusal is the reference's `WP_Error`, made text here (once); a `wp_die()` in `bulk_edit_posts()` answers as
/// WordPress's JSON die handler does; a port failure as the Global Constraints say.
#[allow(clippy::too_many_arguments)]
pub(crate) fn bulk_posts(
    p: &ContentPorts,
    user: Option<u64>,
    post_type: &str,
    action: &str,
    ids: &[u64],
    sendback: &str,
    args: &BulkPostsArgs,
    handlers: &dyn BulkHandlers,
) -> Result<String, AdminError> {
    let h = p.helpers.as_ref();
    let refused = |code: &str, message: &str, status: u16| {
        text_error(p, error(code, h.translate(message), status))
    };
    let as_int = |id: u64| i64::try_from(id).unwrap_or(i64::MAX);
    let may_delete = |id: u64| {
        p.identity
            .can(user, "delete_post", &[Value::Int(as_int(id))])
    };
    let reference = |id: u64| PostArg::Ref(PostRef::Id(PostId(id)));

    let sendback = match action {
        "trash" => {
            let writes = require(&p.post_writes, "posts")?;
            let locks = require(&p.post_locks, "post-editing")?;
            let (mut trashed, mut locked) = (0, 0);
            for id in ids {
                if !may_delete(*id) {
                    return Err(refused(
                        "admin_bulk_posts_forbidden",
                        "Sorry, you are not allowed to move this item to the Trash.",
                        403,
                    ));
                }
                if locks
                    .check(as_int(*id))
                    .or_else(|_| port_failed(p))?
                    .is_some()
                {
                    locked += 1;
                    continue;
                }
                if !returned(&writes.trash(reference(*id)).or_else(|_| port_failed(p))?) {
                    return Err(refused(
                        "admin_bulk_posts_failed",
                        "Error in moving the item to Trash.",
                        500,
                    ));
                }
                trashed += 1;
            }
            let all: Vec<String> = ids.iter().map(u64::to_string).collect();
            h.add_query_arg(
                &[
                    ("trashed".to_owned(), trashed.to_string()),
                    ("ids".to_owned(), all.join(",")),
                    ("locked".to_owned(), locked.to_string()),
                ],
                sendback,
            )
        }
        "untrash" => {
            let writes = require(&p.post_writes, "posts")?;
            if args.undo {
                require(&p.post_editing, "post-editing")?
                    .previous_status_on_untrash(true)
                    .or_else(|_| port_failed(p))?;
            }
            let restored = (|| {
                let mut untrashed = 0;
                for id in ids {
                    if !may_delete(*id) {
                        return Err(refused(
                            "admin_bulk_posts_forbidden",
                            "Sorry, you are not allowed to restore this item from the Trash.",
                            403,
                        ));
                    }
                    if !returned(&writes.untrash(reference(*id)).or_else(|_| port_failed(p))?) {
                        return Err(refused(
                            "admin_bulk_posts_failed",
                            "Error in restoring the item from Trash.",
                            500,
                        ));
                    }
                    untrashed += 1;
                }
                Ok(untrashed)
            })();
            // As the classic screen does, also when the Undo filter was not added here; without `post-editing` the
            // route added nothing and has nothing to remove it with (R-7A3).
            if let Some(editing) = &p.post_editing {
                editing
                    .previous_status_on_untrash(false)
                    .or_else(|_| port_failed(p))?;
            }
            h.add_query_arg(&[("untrashed".to_owned(), restored?.to_string())], sendback)
        }
        "delete" => {
            let posts = require(&p.posts, "posts")?;
            let writes = require(&p.post_writes, "posts")?;
            let mut deleted = 0;
            for id in ids {
                let post = posts
                    .get(PostRef::Id(PostId(*id)), Filter::Raw)
                    .or_else(|_| port_failed(p))?;
                if !may_delete(*id) {
                    return Err(refused(
                        "admin_bulk_posts_forbidden",
                        "Sorry, you are not allowed to delete this item.",
                        403,
                    ));
                }
                if post.is_some_and(|post| post.post_type.as_str() == "attachment") {
                    let attachments = require(&p.attachments, "media")?;
                    if !attachments.delete(*id, false).or_else(|_| port_failed(p))? {
                        return Err(refused(
                            "admin_bulk_posts_failed",
                            "Error in deleting the attachment.",
                            500,
                        ));
                    }
                } else if !returned(
                    &writes
                        .delete(as_int(*id), false)
                        .or_else(|_| port_failed(p))?,
                ) {
                    return Err(refused(
                        "admin_bulk_posts_failed",
                        "Error in deleting the item.",
                        500,
                    ));
                }
                deleted += 1;
            }
            h.add_query_arg(&[("deleted".to_owned(), deleted.to_string())], sendback)
        }
        "edit" => match args.fields.as_ref().filter(|fields| !is_empty(fields)) {
            // Not empty: bulk_edit_posts() would read `$_POST` instead.
            Some(PhpValue::Array(fields)) => {
                let editing = require(&p.post_editing, "post-editing")?;
                let mut fields = fields.clone();
                // `$fields['post'] = $post_ids`: the ids as integers, in the place the caller gave `post`.
                let posts = PhpValue::Array(
                    ids.iter()
                        .enumerate()
                        .map(|(i, id)| (PhpKey::Int(i as i64), PhpValue::Int(as_int(*id))))
                        .collect(),
                );
                match fields
                    .iter_mut()
                    .find(|(key, _)| matches!(key, PhpKey::Str(k) if k == b"post"))
                {
                    Some(entry) => entry.1 = posts,
                    None => fields.push((PhpKey::Str(b"post".to_vec()), posts)),
                }
                match editing.bulk_edit_posts(PhpValue::Array(fields)) {
                    Ok(done) => h.add_query_arg(
                        &[
                            ("updated".to_owned(), done.updated.len().to_string()),
                            ("skipped".to_owned(), done.skipped.len().to_string()),
                            ("locked".to_owned(), done.locked.len().to_string()),
                        ],
                        sendback,
                    ),
                    // WordPress's JSON die handler: the die's message as it is.
                    Err(EditRefused::Died { message, status }) => {
                        return Err(error(
                            "wp_die",
                            message,
                            if status >= 400 { status } else { 500 },
                        ));
                    }
                    // Not an array: the URL passes unchanged, as the reference's `is_array( $done )`.
                    Err(EditRefused::Error { .. }) => sendback.to_owned(),
                }
            }
            _ => sendback.to_owned(),
        },
        _ => {
            let ids = Value::List(ids.iter().map(|id| Value::Int(as_int(*id))).collect());
            // `(string)` of a handler's WP_Error throws in PHP 8, and nothing catches it: WordPress's fatal error
            // handler answers.
            let given = handlers
                .apply(&[Value::from(sendback), Value::from(action), ids])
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
            php_string(&given)
        }
    };
    // The screen (`edit-{post_type}`) is the caller's to enter: `handlers` applies its filter.
    let _ = post_type;

    Ok(h.remove_query_arg(&BULK_REMOVED_ARGS, &sendback))
}

/// A port's failure, as the Global Constraints answer it.
pub(crate) fn port_failed<T>(p: &ContentPorts) -> Result<T, AdminError> {
    checked(p, Err(internal(p)))
}

/// Whether `wp_trash_post()`, `wp_untrash_post()` or `wp_delete_post()` returned something truthy (the reference's
/// `! wp_trash_post( $post_id )` is the failure).
pub(crate) fn returned(answer: &PostReturn) -> bool {
    match answer {
        PostReturn::Post(_) => true,
        PostReturn::Value(value) => !is_empty(value),
    }
}

/// PHP's `(string)` of a request value: a scalar as PHP writes it, `null` empty, an array `Array`.
fn php_string(value: &Value) -> String {
    match value {
        Value::Null => String::new(),
        Value::List(_) | Value::Map(_) => "Array".to_owned(),
        other => speedyspec_admin_shell::area::php_strval(other).unwrap_or_default(),
    }
}

/// `$list[ $key ]`, when the list has it (`null` counts as absent, as `??` reads it).
fn list_value<'a>(list: &'a Value, key: &str) -> Option<&'a Value> {
    match list {
        Value::Map(map) => map.get(key),
        Value::List(items) => key.parse::<usize>().ok().and_then(|i| items.get(i)),
        _ => None,
    }
    .filter(|value| !matches!(value, Value::Null))
}

//! `POST media/bulk`: the Media Library's bulk actions, Empty Trash and Attach/Detach, as
//! `WP_REST_Admin_Media_Controller::bulk_items()` runs them: `wp_admin_bulk_media()` ([`bulk_media`]) in the
//! `upload` screen (`wp_admin_bulk_in_screen()`), inside `_wp_admin_without_posted_body()`, answering where to go
//! (`wp_admin_redirect_target()`), all in the controller's `run()` ([`run`]), which `media/attach` shares.
//!
//! The order is the reference's: the arguments (the REST server's validation), the permission check
//! (`upload_files`), the list's URL, no action (back to the list, nothing run), then every area the action calls
//! (501, before anything changes; Attach checks the parent first, R-7A6), then the action. Empty ids still enter the
//! screen, as the reference. Each refusal is made text once (`_wp_admin_rest_text_error()`) where it is met; a
//! plugin handler's `WP_Error` is a fatal (500), as PHP's `(string)` of it throws.
//!
//! Patterns: Transaction Script (`bulk_media`, `run`, after the reference functions); Template Method (the
//! brackets, `WriteScope::without_posted_body` and `BulkActions::in_screen`); Strategy (the action table: the core
//! actions, else the plugins' `handle_bulk_actions-upload` filter).

use speedyspec_admin::redirect_target;
use speedyspec_admin_content::errors::{
    failed, internal, port_failed, require, run_without_posted_body, text_error, unavailable,
};
use speedyspec_admin_content::{
    ArgSpec, ArgType, ContentPorts, ContentPortsFactory, MEDIA_TRANSIENT_ARGS, ScalarQuery,
    TextRedirects, absint_ids, media_location, parse_args, php_string, returned,
};
use speedyspec_admin_contracts::{
    AdminCall, AdminError, AdminReply, BulkHandlers, BulkRun, PlainRouteHandler,
};
use speedyspec_admin_shell::ShellFailure;
use speedyspec_admin_shell::errors::error;
use speedyspec_operation_contracts::Value;
use speedyspec_wp_posts_contracts::{PostArg, PostId, PostRef};

use crate::attach::{
    AttachRefused, attach_forbidden, may_edit, media_attach, media_attach_redirect,
};
use crate::permissions::check_upload_files;

/// `wp_admin_bulk_media()`'s `$args`.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct BulkMediaArgs {
    /// The list's URL, the referer of Attach and Detach.
    pub referer: String,
    /// The post of Attach and Detach (only those actions have one).
    pub parent_id: Option<i64>,
}

/// The route's handler.
pub(crate) struct Bulk {
    pub(crate) ports: ContentPortsFactory,
}

impl Bulk {
    fn specs() -> Vec<ArgSpec> {
        vec![
            ArgSpec::new("action", ArgType::String).required(),
            ArgSpec::new("ids", ArgType::Array(Some(Box::new(ArgType::Integer))))
                .default(Value::List(Vec::new())),
            // Accepted, unused: attachments are restored the same way either way, as on the classic screen.
            ArgSpec::new("undo", ArgType::Boolean).default(Value::Bool(false)),
            ArgSpec::new("parentId", ArgType::Integer).default(Value::Int(0)),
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
        check_upload_files(&p, call.user)?;

        let list = match args.get("list") {
            Some(list @ (Value::List(_) | Value::Map(_))) => list.clone(),
            _ => Value::List(Vec::new()),
        };
        let query = ScalarQuery::from_list(&list);
        let location = media_location(p.helpers.as_ref(), &query);
        let action = args.str("action").unwrap_or_default().to_owned();

        // As upload.php: no action (the "Bulk actions" placeholder) runs nothing.
        if action.is_empty() || action == "-1" {
            return Ok(target(&p, &location));
        }

        let (action, ids) = if action == "delete_all" {
            let attachments = require(&p.attachments, "media")?;
            let ids = attachments.trash_ids().or_else(|_| port_failed(&p))?;
            ("delete".to_owned(), ids)
        } else {
            let ids = absint_ids(args.get("ids").unwrap_or(&Value::Null));
            (action, ids)
        };

        run(
            &p,
            call.user,
            &action,
            &ids,
            &location,
            args.int("parentId").unwrap_or(0),
            &query.without(MEDIA_TRANSIENT_ARGS),
        )
    }
}

/// `wp_admin_redirect_target( $url, admin_url( 'upload.php' ) )` as the answer.
fn target(p: &ContentPorts, url: &str) -> AdminReply {
    let h = p.helpers.as_ref();
    AdminReply::ok(redirect_target(url, &h.admin_url("upload.php"), &TextRedirects(h)).to_value())
}

/// The controller's `run( $action, $ids, $location, $parent_id, $query )`: every area the action calls resolved
/// first, then [`bulk_media`] in the `upload` screen without the posted body; a handler's redirect wins, else the
/// result, else its refusal (already text).
pub(crate) fn run(
    p: &ContentPorts,
    user: Option<u64>,
    action: &str,
    ids: &[u64],
    location: &str,
    parent: i64,
    query: &ScalarQuery,
) -> Result<AdminReply, AdminError> {
    let args = BulkMediaArgs {
        referer: location.to_owned(),
        parent_id: matches!(action, "attach" | "detach").then_some(parent),
    };

    resolve(p, user, action, ids, args.parent_id)?;

    let mut done: Option<BulkRun> = None;
    run_without_posted_body(p, &mut || {
        let run = p
            .bulk
            .in_screen("upload", &query.0, None, &mut |handlers| {
                bulk_media(p, user, action, ids, location, &args, handlers).map(Value::String)
            })?;
        done = Some(run);
        Ok(Value::Null)
    })
    .map_err(|refused| text_error(p, refused))?;

    let Some(done) = done else {
        return Err(internal(p));
    };
    // `wp_admin_bulk_in_screen()` is try/finally with no catch: a throw wins over a redirect a handler captured
    // before it. The refusals are already text: made so where they were met.
    let result = done.result?;
    let url = done.redirect.unwrap_or_else(|| php_string(&result));
    Ok(target(p, &url))
}

/// The areas `action` calls, resolved before it runs: an unbound one answers 501 and nothing has changed. Nothing
/// is required for what calls nothing (empty ids, no parent). Attach with `media` unbound checks the parent first
/// (R-7A6); with `media` bound the parent is checked in the screen, where the reference checks it.
fn resolve(
    p: &ContentPorts,
    user: Option<u64>,
    action: &str,
    ids: &[u64],
    parent: Option<i64>,
) -> Result<(), AdminError> {
    match action {
        "trash" | "untrash" if !ids.is_empty() => {
            require(&p.post_writes, "posts")?;
        }
        "delete" if !ids.is_empty() => {
            require(&p.attachments, "media")?;
        }
        "attach" | "detach" => {
            if let Some(parent) = parent.filter(|parent| *parent != 0)
                && p.attachments.is_none()
            {
                if !may_edit(p, user, parent) {
                    return Err(attach_forbidden(p));
                }
                return Err(unavailable("media"));
            }
        }
        _ => {}
    }
    Ok(())
}

/// `wp_admin_bulk_media( $action, $ids, $location, $args )`: runs `action` on the attachments as `upload.php` does,
/// each id checked inside the loop (the first refusal stops it, the attachments before it changed), and answers the
/// URL with the message arguments.
pub(crate) fn bulk_media(
    p: &ContentPorts,
    user: Option<u64>,
    action: &str,
    ids: &[u64],
    location: &str,
    args: &BulkMediaArgs,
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
    let count = ids.len().to_string();

    let location = match action {
        "attach" | "detach" => {
            let parent = args.parent_id.unwrap_or(0);
            if parent == 0 {
                return Ok(location.to_owned());
            }
            return match media_attach(p, user, parent, ids, action) {
                Ok(changed) => Ok(media_attach_redirect(h, &args.referer, action, changed)),
                Err(AttachRefused::None) => Ok(location.to_owned()),
                Err(AttachRefused::Forbidden(refusal) | AttachRefused::Failed(refusal)) => {
                    Err(refusal)
                }
            };
        }
        "trash" => {
            if ids.is_empty() {
                return Ok(location.to_owned());
            }
            let writes = require(&p.post_writes, "posts")?;
            for id in ids {
                if !may_delete(*id) {
                    return Err(refused(
                        "admin_bulk_media_forbidden",
                        "Sorry, you are not allowed to move this item to the Trash.",
                        403,
                    ));
                }
                if !returned(&writes.trash(reference(*id)).or_else(|_| port_failed(p))?) {
                    return Err(refused(
                        "admin_bulk_media_failed",
                        "Error in moving the item to Trash.",
                        500,
                    ));
                }
            }
            let all: Vec<String> = ids.iter().map(u64::to_string).collect();
            h.add_query_arg(
                &[
                    ("trashed".to_owned(), count),
                    ("ids".to_owned(), all.join(",")),
                ],
                location,
            )
        }
        "untrash" => {
            if ids.is_empty() {
                return Ok(location.to_owned());
            }
            let writes = require(&p.post_writes, "posts")?;
            for id in ids {
                if !may_delete(*id) {
                    return Err(refused(
                        "admin_bulk_media_forbidden",
                        "Sorry, you are not allowed to restore this item from the Trash.",
                        403,
                    ));
                }
                if !returned(&writes.untrash(reference(*id)).or_else(|_| port_failed(p))?) {
                    return Err(refused(
                        "admin_bulk_media_failed",
                        "Error in restoring the item from Trash.",
                        500,
                    ));
                }
            }
            h.add_query_arg(&[("untrashed".to_owned(), count)], location)
        }
        "delete" => {
            if ids.is_empty() {
                return Ok(location.to_owned());
            }
            let attachments = require(&p.attachments, "media")?;
            for id in ids {
                if !may_delete(*id) {
                    return Err(refused(
                        "admin_bulk_media_forbidden",
                        "Sorry, you are not allowed to delete this item.",
                        403,
                    ));
                }
                // `wp_delete_attachment( $id )`: never forced, as upload.php.
                if !attachments.delete(*id, false).or_else(|_| port_failed(p))? {
                    return Err(refused(
                        "admin_bulk_media_failed",
                        "Error in deleting the attachment.",
                        500,
                    ));
                }
            }
            h.add_query_arg(&[("deleted".to_owned(), count)], location)
        }
        _ => {
            let ids = Value::List(ids.iter().map(|id| Value::Int(as_int(*id))).collect());
            // `(string)` of a handler's WP_Error throws in PHP 8, and nothing catches it: WordPress's fatal error
            // handler answers.
            let given = handlers
                .apply(&[Value::from(location), Value::from(action), ids])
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

    Ok(location)
}

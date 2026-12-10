//! `POST media/upload`: one upload of Upload New Media, as `WP_REST_Admin_Media_Controller::upload_item()` stores
//! it (`wp_admin_upload_media()`: `media_handle_upload()` attached to [`upload_post_id`]) and answers its item
//! ([`crate::item::media_item`]), with the `X-WP-Upload-Attachment-ID` header (R-7A9).
//!
//! The order is the reference's: the arguments (the REST server's validation), signed out 401, then
//! `upload_permissions_check()` (no `upload_files` is the upload's failure, 403), then every area the upload calls
//! (`uploads`, then `posts`: 501 before anything runs), then the file (none is the upload's failure, 400), then the
//! upload inside the prefilter bracket (`DieCapture::run_until_prefilters`): a prefilter's `wp_die()` (over the
//! quota) or a refused upload is the upload's failure (400). `$_POST` and `$_FILES` stay the request's (no write
//! scope), so a posted `upload_post_params` field reaches the plugins' upload filters. Every failure's reason is made
//! text once (`_wp_admin_list_table_text()`), in [`upload_failed`].
//!
//! Patterns: Transaction Script (`upload_post_id`, the handler, after the reference functions); Template Method (the
//! prefilter bracket); Repository (`Uploads::upload`, `media_handle_upload()`).

use speedyspec_admin::text::list_table_text;
use speedyspec_admin_content::errors::{checked, not_logged_in, port_failed, require};
use speedyspec_admin_content::{ArgSpec, ArgType, ContentPorts, ContentPortsFactory, parse_args};
use speedyspec_admin_contracts::{AdminCall, AdminError, AdminReply, PlainRouteHandler};
use speedyspec_operation_contracts::Value;
use speedyspec_wp_media_contracts::UploadOutcome;
use speedyspec_wp_posts_contracts::{Filter, PostId, PostRef, Posts};

use crate::item::media_item;

/// The `$_FILES` field Plupload and the browser uploader send.
const FIELD: &str = "async-upload";

/// The header `media_handle_upload()` sends, which the route adds to its own reply.
pub const UPLOAD_ID_HEADER: &str = "X-WP-Upload-Attachment-ID";

/// `upload_failed( $request, $reason, $status )`: `upload_failed`, "“{name}” has failed to upload." with the file's
/// name as sent (`""` when none), and `data` `{status, detail}`, the reason made text. A reply, not an error: the
/// error envelope has no `detail` (F62). The translated format goes through PHP's `sprintf()` (a `gettext` filter may
/// supply it); its throw is a fatal.
pub(crate) fn upload_failed(
    p: &ContentPorts,
    name: &str,
    reason: &str,
    status: u16,
) -> Result<AdminReply, AdminError> {
    let h = p.helpers.as_ref();
    let format = h.entity_decode(&h.translate("&#8220;%s&#8221; has failed to upload."));
    let message = checked(p, Ok(h.sprintf(&format, &[Value::from(name)])))?;
    Ok(AdminReply {
        status,
        body: Value::map([
            ("code", Value::from("upload_failed")),
            ("message", Value::from(message)),
            (
                "data",
                Value::map([
                    ("status", Value::Int(i64::from(status))),
                    ("detail", Value::from(list_table_text(h, reason))),
                ]),
            ),
        ]),
        headers: Vec::new(),
    })
}

/// `_wp_admin_upload_post_id( $post_id )`: the posted post (`absint()`) when it exists and the user may edit it,
/// else 0. No post is read for 0.
pub(crate) fn upload_post_id(
    p: &ContentPorts,
    posts: &dyn Posts,
    user: Option<u64>,
    post_id: i64,
) -> Result<u64, AdminError> {
    let post_id = post_id.unsigned_abs();
    if post_id == 0 {
        return Ok(0);
    }
    let exists = posts
        .get(PostRef::Id(PostId(post_id)), Filter::Raw)
        .or_else(|_| port_failed(p))?
        .is_some();
    let php_id = i64::try_from(post_id).unwrap_or(i64::MAX);
    if !exists || !p.identity.can(user, "edit_post", &[Value::Int(php_id)]) {
        return Ok(0);
    }
    Ok(post_id)
}

/// The route's handler.
pub(crate) struct Upload {
    pub(crate) ports: ContentPortsFactory,
}

impl Upload {
    fn specs() -> Vec<ArgSpec> {
        vec![ArgSpec::new("post_id", ArgType::Integer).default(Value::Int(0))]
    }
}

/// How the upload in the bracket ended, short of a die.
enum Stored {
    Uploaded(u64),
    Refused(String),
}

impl PlainRouteHandler for Upload {
    fn handle(&self, call: &AdminCall) -> Result<AdminReply, AdminError> {
        let p = (self.ports)();
        let args = match parse_args(&p, call, &Self::specs()) {
            Ok(args) => args,
            Err(reply) => return Ok(reply),
        };
        if call.user.is_none() {
            return Err(not_logged_in(&p));
        }
        let name = || {
            p.helpers
                .uploaded_file(FIELD)
                .map(|f| f.name)
                .unwrap_or_default()
        };
        if !p.identity.can(call.user, "upload_files", &[]) {
            let reason = p
                .helpers
                .translate("Sorry, you are not allowed to upload files.");
            return upload_failed(&p, &name(), &reason, 403);
        }
        let uploads = require(&p.uploads, "uploads")?;
        let posts = require(&p.posts, "posts")?;

        let Some(file) = p.helpers.uploaded_file(FIELD) else {
            let reason = p.helpers.translate("No file was uploaded.");
            return upload_failed(&p, "", &reason, 400);
        };

        let posted = args.int("post_id").unwrap_or(0);
        let mut stored = None;
        let ran = p
            .die_capture
            .run_until_prefilters("upload_error", 400, &mut || {
                let post_id = upload_post_id(&p, posts.as_ref(), call.user, posted)?;
                stored = Some(
                    match uploads
                        .upload(FIELD, post_id)
                        .or_else(|_| port_failed(&p))?
                    {
                        UploadOutcome::Uploaded(id) => Stored::Uploaded(id),
                        UploadOutcome::Refused { message } => Stored::Refused(message),
                    },
                );
                Ok(Value::Null)
            });
        let id = match (ran, stored) {
            // A prefilter's die: its reason.
            (Err(AdminError::Handler { code, message, .. }), _) if code == "upload_error" => {
                return upload_failed(&p, &file.name, &message, 400);
            }
            (Err(other), _) => return Err(other),
            (Ok(_), Some(Stored::Refused(message))) => {
                return upload_failed(&p, &file.name, &message, 400);
            }
            (Ok(_), Some(Stored::Uploaded(id))) => id,
            (Ok(_), None) => return port_failed(&p),
        };

        let item = media_item(&p, posts.as_ref(), uploads.as_ref(), call.user, id)?;
        let mut reply = AdminReply::ok(Value::map([("item", item)]));
        reply
            .headers
            .push((UPLOAD_ID_HEADER.to_owned(), id.to_string()));
        Ok(reply)
    }
}

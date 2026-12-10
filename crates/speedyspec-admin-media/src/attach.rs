//! `POST media/attach`: Attach and Detach, as `WP_REST_Admin_Media_Controller::attach_items()` runs them, and the
//! attach pieces `wp_admin_bulk_media()` calls: `wp_admin_media_attach()` ([`media_attach`]) and
//! `_wp_admin_media_attach_redirect()` ([`media_attach_redirect`]).
//!
//! The order is the reference's: the arguments (the REST server's validation), the permission check
//! (`upload_files`), then the controller's `run()` (in [`crate::bulk`]): the `upload` screen entered, the parent
//! checked (`edit_post`), each attachment checked (the ones the user may not edit skipped), the parent set, then per
//! attachment `wp_media_attach_action` and the cache cleaned. With `media` unbound, the parent is checked before the
//! 501 (R-7A6) and the screen is never entered.
//!
//! Patterns: Transaction Script (`media_attach`, `media_attach_redirect`, after the reference functions); Repository
//! (`AttachmentWrites::set_parent`, the attach `UPDATE`).

use speedyspec_admin_content::errors::{failed, port_failed, require, text_error};
use speedyspec_admin_content::{
    ArgSpec, ArgType, ContentHelpers, ContentPorts, ContentPortsFactory, MEDIA_TRANSIENT_ARGS,
    ScalarQuery, absint_ids, media_location, parse_args,
};
use speedyspec_admin_contracts::{AdminCall, AdminError, AdminReply, PlainRouteHandler};
use speedyspec_admin_shell::errors::error;
use speedyspec_operation_contracts::Value;

use crate::bulk::run;
use crate::permissions::check_upload_files;

/// Why `wp_admin_media_attach()` changed nothing.
#[derive(Debug)]
pub(crate) enum AttachRefused {
    /// `admin_media_attach_none`: no parent, or no attachment the user may edit; the caller goes back to the list.
    None,
    /// `admin_media_attach_forbidden` (403), made text.
    Forbidden(AdminError),
    /// A port failed, or a `wp_media_attach_action` callback died or threw, after the parent was set.
    Failed(AdminError),
}

/// `admin_media_attach_forbidden`, 403, made text (once).
pub(crate) fn attach_forbidden(p: &ContentPorts) -> AdminError {
    text_error(
        p,
        error(
            "admin_media_attach_forbidden",
            p.helpers
                .translate("Sorry, you are not allowed to edit this post."),
            403,
        ),
    )
}

/// `current_user_can( 'edit_post', $id )`.
pub(crate) fn may_edit(p: &ContentPorts, user: Option<u64>, id: i64) -> bool {
    p.identity.can(user, "edit_post", &[Value::Int(id)])
}

/// The route's handler.
pub(crate) struct Attach {
    pub(crate) ports: ContentPortsFactory,
}

impl Attach {
    fn specs() -> Vec<ArgSpec> {
        vec![
            ArgSpec::new("parentId", ArgType::Integer).required(),
            ArgSpec::new("ids", ArgType::Array(Some(Box::new(ArgType::Integer)))).required(),
            ArgSpec::new("action", ArgType::String)
                .one_of(&["attach", "detach"])
                .default(Value::from("attach")),
            ArgSpec::new("list", ArgType::Object).default(Value::List(Vec::new())),
        ]
    }
}

impl PlainRouteHandler for Attach {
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
        let ids = absint_ids(args.get("ids").unwrap_or(&Value::Null));
        let action = args.str("action").unwrap_or("attach").to_owned();
        let parent = args.int("parentId").unwrap_or(0);

        run(
            &p,
            call.user,
            &action,
            &ids,
            &location,
            parent,
            &query.without(MEDIA_TRANSIENT_ARGS),
        )
    }
}

/// `wp_admin_media_attach( $parent_id, $ids, $action )`: the user must be able to edit the parent; each attachment
/// the user may not edit is skipped; the others get the parent (`attach`) or none (any other action); then, for
/// each in order, `wp_media_attach_action` fires and its cache is cleaned. Answers the rows the `UPDATE` changed.
pub(crate) fn media_attach(
    p: &ContentPorts,
    user: Option<u64>,
    parent: i64,
    ids: &[u64],
    action: &str,
) -> Result<u64, AttachRefused> {
    if parent == 0 {
        return Err(AttachRefused::None);
    }
    if !may_edit(p, user, parent) {
        return Err(AttachRefused::Forbidden(attach_forbidden(p)));
    }

    let kept: Vec<u64> = ids
        .iter()
        .copied()
        .filter(|id| may_edit(p, user, i64::try_from(*id).unwrap_or(i64::MAX)))
        .collect();
    if kept.is_empty() {
        return Err(AttachRefused::None);
    }

    let attachments = require(&p.attachments, "media").map_err(AttachRefused::Failed)?;
    // `%d` of a negative parent: no post has it, and the reference's `edit_post` check refuses it first.
    let to = if action == "attach" {
        u64::try_from(parent).unwrap_or(0)
    } else {
        0
    };
    let rows = attachments
        .set_parent(&kept, to)
        .or_else(|_| port_failed(p))
        .map_err(AttachRefused::Failed)?;

    for id in &kept {
        p.hooks
            .do_action(
                "wp_media_attach_action",
                &[
                    Value::from(action),
                    Value::Int(i64::try_from(*id).unwrap_or(i64::MAX)),
                    Value::Int(parent),
                ],
            )
            .map_err(|failure| AttachRefused::Failed(failed(p, failure)))?;
        attachments
            .clean_cache(*id)
            .or_else(|_| port_failed(p))
            .map_err(AttachRefused::Failed)?;
    }

    Ok(rows)
}

/// `_wp_admin_media_attach_redirect( $referer, $action, $changed )`: the referer when it is the Media Library,
/// without `attached` and `detach`, else the relative `upload.php`; with the number changed as `attached` (attach)
/// or `detach` (anything else).
pub(crate) fn media_attach_redirect(
    h: &dyn ContentHelpers,
    referer: &str,
    action: &str,
    changed: u64,
) -> String {
    let mut location = "upload.php".to_owned();
    // `if ( $referer )`: PHP's truthiness, so `"0"` is none.
    if !referer.is_empty() && referer != "0" && referer.contains("upload.php") {
        location = h.remove_query_arg(&["attached", "detach"], referer);
    }
    let key = if action == "attach" {
        "attached"
    } else {
        "detach"
    };
    h.add_query_arg(&[(key.to_owned(), changed.to_string())], &location)
}

#[cfg(test)]
mod tests {
    use speedyspec_admin_content_testing::{ADMIN, World};

    use super::media_attach_redirect;

    #[test]
    fn attach_redirect_relative_upload_php() {
        let world = World::with_types();
        let h = world.helpers.as_ref();
        assert_eq!(
            media_attach_redirect(h, &format!("{ADMIN}edit.php"), "attach", 2),
            "upload.php?attached=2"
        );
        assert_eq!(
            media_attach_redirect(h, "", "detach", 1),
            "upload.php?detach=1"
        );
        assert_eq!(
            media_attach_redirect(
                h,
                &format!("{ADMIN}upload.php?mode=list&attached=5&detach=1"),
                "attach",
                2
            ),
            format!("{ADMIN}upload.php?mode=list&attached=2")
        );
    }
}

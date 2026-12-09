//! `terms/{id}` DELETE: delete, from the list (`wp_ajax_delete_tag()`) or the term edit screen (`edit-tags.php`'s
//! `delete` case), as `delete_item()` does it, over `wp_admin_delete_term()`.
//!
//! Patterns: Transaction Script ([`delete_term`], over `Identity`, `Terms` and `TermWrites`); Template Method (the
//! write bracket, [`write`]); Strategy (the answer per screen, [`answer`]).

use speedyspec_admin::text::{WRITE_FAILED_MESSAGE, write_failed};
use speedyspec_admin_content::errors::{internal, require, text_error};
use speedyspec_admin_content::{ContentPorts, ContentPortsFactory};
use speedyspec_admin_contracts::{AdminCall, AdminError, AdminReply, PlainRouteHandler};
use speedyspec_admin_shell::errors::error;
use speedyspec_operation_contracts::Value;
use speedyspec_wp_taxonomy_contracts::{
    TermDeleted, TermLookup, TermWriteError, TermWrites, Terms,
};

use crate::answers::{AnswerArgs, answer};
use crate::args::{TermRoute, parse_args};
use crate::errors::term_forbidden;
use crate::permissions::{check_delete, id_arg};
use crate::redirect::{referer, term_redirect};
use crate::write::write;

/// `wp_admin_delete_term( $term_id, $taxonomy )`: `delete_term` of the id checked again (`term_forbidden`, 403; the
/// id 0 is asked too, as the reference asks it), then `get_term()`: no `WP_Term` (null, or its `WP_Error`) is 1 with
/// nothing deleted. Else `wp_delete_term( $term_id, $taxonomy ) ? 1 : 0`: `true` and a `WP_Error` (truthy) are 1,
/// `false` (no such term) and `0` (the default term) are 0. A failure the write or the read cannot hide is
/// `term_write_failed` (500), the controller's caught `Throwable`.
pub fn delete_term(
    p: &ContentPorts,
    user: Option<u64>,
    terms: &dyn Terms,
    writes: &dyn TermWrites,
    id: u64,
    taxonomy: &str,
) -> Result<u8, AdminError> {
    if !p.identity.can(user, "delete_term", &[id_arg(id)]) {
        return Err(term_forbidden(
            p,
            "Sorry, you are not allowed to delete this item.",
        ));
    }

    let failed = || write_failed("term", &p.helpers.translate(WRITE_FAILED_MESSAGE));
    match terms.get(id, taxonomy).map_err(|_| failed())? {
        TermLookup::Found(_) => {}
        TermLookup::Missing | TermLookup::Refused(_) => return Ok(1),
    }

    match writes.delete(id, taxonomy) {
        // A `WP_Error` is an object, so truthy: `? 1 : 0` gives 1.
        Ok(TermDeleted::Deleted) | Err(TermWriteError::Refused(_)) => Ok(1),
        Ok(TermDeleted::Missing | TermDeleted::DefaultTerm) => Ok(0),
        Err(TermWriteError::Failed(_)) => Err(failed()),
    }
}

/// `terms/{id}` DELETE: the arguments (400; `screen` validated, so `wp_admin_term_answer_builders` fires),
/// `delete_item_permissions_check()` (401, 400, 403: `manage_terms` first from the term edit screen, then
/// `delete_term`), the term ports (501 area `terms`, nothing written), then the delete and the answer for the
/// request's screen. For the list a result other than 1 is `term_not_deleted` (500); for the term edit screen the
/// result is not looked at, and the answer is the referer with `message=2`, without `tag_ID`, `action` and `paged`,
/// through `redirect_term_location`.
pub(crate) struct DeleteTerm {
    pub(crate) ports: ContentPortsFactory,
}

impl PlainRouteHandler for DeleteTerm {
    fn handle(&self, call: &AdminCall) -> Result<AdminReply, AdminError> {
        let p = (self.ports)();
        let user = call.user;
        let args = match parse_args(&p, call, TermRoute::Delete) {
            Ok(args) => args,
            Err(reply) => return Ok(reply),
        };
        let id = args.id.unwrap_or(0);
        check_delete(&p, user, &args.taxonomy, id, &args.screen)?;

        // Every area the write and its answer call, before anything changes.
        let terms = require(&p.terms, "terms")?;
        let writes = require(&p.term_writes, "terms")?;

        let taxonomy = args.taxonomy_name();
        let mut deleted = None;
        write(&p, &mut || {
            deleted = Some(delete_term(
                &p,
                user,
                terms.as_ref(),
                writes.as_ref(),
                id,
                &taxonomy,
            )?);
            Ok(Value::Null)
        })
        .map_err(|refused| text_error(&p, refused))?;
        let Some(deleted) = deleted else {
            // Unreachable with a real `WriteScope`, which always runs the write: a bracket that answered without
            // running it is a port's failure (500). R7B-7: no fallback for a result the typed contract cannot
            // produce.
            return Err(internal(&p));
        };

        if args.screen != "term" && deleted != 1 {
            return Err(error(
                "term_not_deleted",
                p.helpers.translate(
                    "An error occurred while processing your request. Please try again later.",
                ),
                500,
            ));
        }

        // Only the term edit screen redirects: the list's Ajax delete applies no redirect filter.
        let mut location = String::new();
        if args.screen == "term" {
            location = p.helpers.add_query_arg(
                &[("message".to_owned(), "2".to_owned())],
                &referer(&p, &args.referer, &taxonomy),
            );
            location = p.helpers.remove_query_arg(&["tag_ID", "action"], &location);
            location = term_redirect(&p, &location, 1, &taxonomy)?;
        }

        answer(
            &p,
            user,
            &args.screen,
            AnswerArgs {
                id,
                taxonomy,
                list: args.list,
                write: "delete",
                location,
            },
        )
    }
}

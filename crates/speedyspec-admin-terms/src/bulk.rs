//! `terms/bulk` POST: a terms list's bulk actions, as `bulk_items()` runs them: delete of the ids the user may delete
//! (`wp_admin_deletable_term_ids()`, [`deletable_term_ids`]), else a plugin's action, each through
//! `wp_admin_bulk_terms()` ([`bulk_terms`]) in the `edit-{taxonomy}` screen (`wp_admin_bulk_in_screen()`), inside the
//! controller's `write()`, answering where to go (`wp_admin_redirect_target()`).
//!
//! The order is the reference's: the arguments (the REST server's validation), the permission check
//! (`check_manage_terms`), the list's query and URL, no action or no ids (back to the list through
//! `redirect_term_location`, nothing run), the deletable ids, the term writes (501 before anything is deleted; a
//! plugin's action needs none), then the action. The write's error and a delete's refusal are made text once, after
//! the write; a plugin handler's `WP_Error` is a fatal (500, standing ruling 4), as PHP's `(string)` of it throws.
//!
//! Patterns: Transaction Script ([`bulk_terms`], [`bulk_delete_terms`], [`deletable_term_ids`], after the reference
//! functions); Template Method (the brackets, `WriteScope::run( "term", .. )` and `BulkActions::in_screen`); Strategy
//! (the action table: the core delete, else the plugins' `handle_bulk_actions-edit-{taxonomy}` filter).

use speedyspec_admin::redirect_target;
use speedyspec_admin::text::{WRITE_FAILED_MESSAGE, write_failed};
use speedyspec_admin_content::errors::{failed, internal, require, text_error};
use speedyspec_admin_content::{ContentPorts, ContentPortsFactory, ScalarQuery, TextRedirects};
use speedyspec_admin_contracts::{
    AdminCall, AdminError, AdminReply, BulkHandlers, BulkRun, PlainRouteHandler,
};
use speedyspec_admin_shell::ShellFailure;
use speedyspec_admin_shell::errors::error;
use speedyspec_operation_contracts::Value;
use speedyspec_wp_taxonomy_contracts::{TermWriteError, TermWrites};

use crate::args::{TermRoute, parse_args};
use crate::errors::term_forbidden;
use crate::list::{terms_list_path, terms_list_query};
use crate::permissions::{check_bulk, id_arg};
use crate::redirect::{term_redirect, term_referer};
use crate::taxonomy::taxonomy_facts;
use crate::write::write;

/// `array_values( array_filter( array_map( 'absint', (array) $request['ids'] ) ) )`: the posts and media routes'
/// reading of a bulk action's ids, shared.
pub use speedyspec_admin_content::absint_ids;

/// Whether `action` is the core delete (`delete`, or `bulk-delete` of the list's second selector).
fn is_delete(action: &str) -> bool {
    action == "delete" || action == "bulk-delete"
}

/// `wp_admin_deletable_term_ids( $term_ids )`: the ids the user may delete (`delete_term`), in their order. An id that
/// is not positive is dropped without being asked; a default term is dropped as `map_meta_cap()` refuses it (R7B-8).
pub fn deletable_term_ids(p: &ContentPorts, user: Option<u64>, ids: &[u64]) -> Vec<u64> {
    ids.iter()
        .copied()
        .filter(|id| *id > 0 && p.identity.can(user, "delete_term", &[id_arg(*id)]))
        .collect()
}

/// `wp_admin_bulk_terms( $taxonomy, $action, $term_ids, $location )`'s delete branch: the taxonomy read again
/// (`invalid_taxonomy`, 400), its `delete_terms` checked (`term_forbidden`, 403), then `wp_delete_term()` of each id,
/// its result ignored, and the location with `message=6`. A failure a delete cannot hide is the controller's caught
/// `Throwable`, `term_write_failed` (500), stopping the batch (R7B-1).
pub fn bulk_delete_terms(
    p: &ContentPorts,
    user: Option<u64>,
    writes: &dyn TermWrites,
    taxonomy: &str,
    ids: &[u64],
    location: &str,
) -> Result<String, AdminError> {
    let Some(tax) = taxonomy_facts(p, taxonomy)? else {
        return Err(error(
            "invalid_taxonomy",
            p.helpers.translate("Invalid taxonomy."),
            400,
        ));
    };
    if !p.identity.can(user, &tax.caps.delete_terms, &[]) {
        return Err(term_forbidden(
            p,
            "Sorry, you are not allowed to delete these items.",
        ));
    }
    for id in ids {
        match writes.delete(*id, taxonomy) {
            Ok(_) | Err(TermWriteError::Refused(_)) => {}
            Err(TermWriteError::Failed(_)) => {
                return Err(write_failed(
                    "term",
                    &p.helpers.translate(WRITE_FAILED_MESSAGE),
                ));
            }
        }
    }
    Ok(p.helpers
        .add_query_arg(&[("message".to_owned(), "6".to_owned())], location))
}

/// `wp_admin_bulk_terms( $taxonomy, $action, $term_ids, $location )`, run in the screen: the delete branch
/// ([`bulk_delete_terms`], `writes` resolved by the caller), else the screen's `handle_bulk_actions-{$screen}` filter
/// with `false`, the action and the ids (`handlers`, isolated). `writes` is `None` only for a plugin's action.
#[allow(clippy::too_many_arguments)]
pub fn bulk_terms(
    p: &ContentPorts,
    user: Option<u64>,
    writes: Option<&dyn TermWrites>,
    taxonomy: &str,
    action: &str,
    ids: &[u64],
    location: &str,
    handlers: &dyn BulkHandlers,
) -> Result<Value, AdminError> {
    if is_delete(action) {
        let Some(writes) = writes else {
            // Unreachable: the route resolves the term writes before it runs a delete.
            return Err(internal(p));
        };
        return bulk_delete_terms(p, user, writes, taxonomy, ids, location).map(Value::String);
    }
    let ids = Value::List(ids.iter().map(|id| id_arg(*id)).collect());
    handlers.apply(&[Value::Bool(false), Value::from(action), ids])
}

/// `terms/bulk` POST: the arguments (400), `bulk_items_permissions_check()` (401, 400, 403: `manage_terms`), then
/// the bulk action and the answer: a handler's redirect as it is; else the result (a non-empty string, or the list)
/// given the list's page again through `redirect_term_location`.
pub(crate) struct BulkTerms {
    pub(crate) ports: ContentPortsFactory,
}

impl PlainRouteHandler for BulkTerms {
    fn handle(&self, call: &AdminCall) -> Result<AdminReply, AdminError> {
        let p = (self.ports)();
        let user = call.user;
        let args = match parse_args(&p, call, TermRoute::Bulk) {
            Ok(args) => args,
            Err(reply) => return Ok(reply),
        };
        check_bulk(&p, user, &args.taxonomy)?;

        let taxonomy = args.taxonomy_name();
        let action = args.action.clone();
        let query = terms_list_query(&args.list, &taxonomy);
        let path = p.helpers.admin_url(&terms_list_path(&query));
        let pagenum = page_number(&query);
        let mut ids = absint_ids(&args.ids);

        let h = p.helpers.as_ref();
        let target =
            |url: &str| AdminReply::ok(redirect_target(url, &path, &TextRedirects(h)).to_value());

        // As edit-tags.php: no action, or no terms, goes back to the list.
        if action.is_empty() || action == "-1" || ids.is_empty() {
            return Ok(target(&term_redirect(&p, &path, pagenum, &taxonomy)?));
        }

        // Every area the action calls, before anything changes: a plugin's action calls none.
        let writes = if is_delete(&action) {
            ids = deletable_term_ids(&p, user, &ids);
            Some(require(&p.term_writes, "terms")?)
        } else {
            None
        };

        let location = term_referer(&p, &path);
        let screen = format!("edit-{taxonomy}");
        let mut done: Option<BulkRun> = None;
        write(&p, &mut || {
            let run = p.bulk.in_screen(&screen, &query.0, None, &mut |handlers| {
                bulk_terms(
                    &p,
                    user,
                    writes.as_deref(),
                    &taxonomy,
                    &action,
                    &ids,
                    &location,
                    handlers,
                )
            })?;
            done = Some(run);
            Ok(Value::Null)
        })
        .map_err(|refused| text_error(&p, refused))?;

        let Some(done) = done else {
            // Unreachable with a real `WriteScope`, which always runs the write: a bracket that answered without
            // running it is a port's failure (500).
            return Err(internal(&p));
        };
        if let Some(redirect) = done.redirect {
            return Ok(target(&redirect));
        }
        let result = match done.result {
            Ok(result) => result,
            // `(string)` of a handler's WP_Error throws in PHP 8, and nothing catches it: WordPress's fatal error
            // handler answers (standing ruling 4).
            Err(AdminError::Handler { .. }) if !is_delete(&action) => {
                return Err(failed(
                    &p,
                    ShellFailure::Thrown {
                        detail: "Object of class WP_Error could not be converted to string"
                            .to_owned(),
                    },
                ));
            }
            Err(refused) => return Err(text_error(&p, refused)),
        };
        let url = match result {
            Value::String(url) if !url.is_empty() => url,
            _ => path.clone(),
        };
        Ok(target(&term_redirect(&p, &url, pagenum, &taxonomy)?))
    }
}

/// `max( 1, isset( $list['paged'] ) ? absint( $list['paged'] ) : 0 )`, of the list's query.
fn page_number(query: &ScalarQuery) -> u64 {
    query
        .get("paged")
        .and_then(|paged| absint_ids(&Value::from(paged)).first().copied())
        .unwrap_or(0)
        .max(1)
}

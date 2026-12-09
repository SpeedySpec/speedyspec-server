//! `terms/{id}` POST: the term edit screen's save (`update_item()`), over `wp_admin_update_term()`.
//!
//! Patterns: Transaction Script ([`update_term`], over `Identity`, `Terms` and `TermWrites`); Template Method (the
//! write bracket, [`write`]); Strategy (the answer through the `term` builder, [`answer`]).

use indexmap::IndexMap;
use speedyspec_admin::text::{WRITE_FAILED_MESSAGE, write_failed};
use speedyspec_admin_content::errors::{internal, require, text_error};
use speedyspec_admin_content::{ContentPorts, ContentPortsFactory};
use speedyspec_admin_contracts::{AdminCall, AdminError, AdminReply, PlainRouteHandler};
use speedyspec_admin_shell::errors::error;
use speedyspec_operation_contracts::Value;
use speedyspec_php_serialize::PhpValue;
use speedyspec_wp_taxonomy_contracts::{
    Term, TermLookup, TermRefusal, TermWriteError, TermWrites, Terms,
};

use crate::answers::{AnswerArgs, answer};
use crate::args::{TERM_FIELDS, TermRoute, fields, parse_args, slashed};
use crate::errors::{refusal_error, term_forbidden};
use crate::permissions::{check_update, id_arg};
use crate::redirect::{referer, term_redirect};
use crate::write::write;

/// The `WP_Error` codes `update_item()` answers as errors; any other is a refused save, answered 200 with
/// `error=1&message=5`.
const ERROR_CODES: [&str; 4] = [
    "term_forbidden",
    "term_missing",
    "term_write_died",
    "term_write_failed",
];

/// What `wp_admin_update_term()` gives back that is not an error answer.
#[derive(Clone, Debug, PartialEq)]
pub enum Saved {
    /// The updated `WP_Term`.
    Saved(Term),
    /// A `WP_Error` of the save (`duplicate_term_slug`, `empty_term_name`, `term_not_updated`, a plugin's): the classic
    /// screen's `error=1&message=5`, its text lost.
    Refused(TermRefusal),
}

/// `wp_admin_update_term( $term_id, $taxonomy, $fields )`: `edit_term` of the id checked again (`term_forbidden`,
/// 403), the term read (`term_missing`, 404, when `get_term()` gives null; its `WP_Error` is truthy and passes on),
/// then `wp_update_term( $term_id, $taxonomy, wp_slash( $fields ) )`. Its `WP_Error` is [`Saved::Refused`]; the term
/// read back that is not a `WP_Term` is `term_not_updated`, "Item not updated.". A failure the write cannot hide, or a
/// read that fails, is `term_write_failed` (500), the controller's caught `Throwable`.
pub fn update_term(
    p: &ContentPorts,
    user: Option<u64>,
    terms: &dyn Terms,
    writes: &dyn TermWrites,
    id: u64,
    taxonomy: &str,
    fields: &IndexMap<String, String>,
) -> Result<Saved, AdminError> {
    // `edit_term` of 0 is always refused (`map_meta_cap()` finds no term).
    if id == 0 || !p.identity.can(user, "edit_term", &[id_arg(id)]) {
        return Err(term_forbidden(
            p,
            "Sorry, you are not allowed to edit this item.",
        ));
    }

    let failed = || write_failed("term", &p.helpers.translate(WRITE_FAILED_MESSAGE));
    if let TermLookup::Missing = terms.get(id, taxonomy).map_err(|_| failed())? {
        return Err(error(
            "term_missing",
            p.helpers.translate(
                "You attempted to edit an item that does not exist. Perhaps it was deleted?",
            ),
            404,
        ));
    }

    let updated = match writes.update(id, taxonomy, slashed(fields)) {
        Ok(updated) => updated,
        Err(TermWriteError::Refused(refusal)) => return Ok(Saved::Refused(refusal)),
        Err(TermWriteError::Failed(_)) => return Err(failed()),
    };
    match terms.get(updated.term_id, taxonomy).map_err(|_| failed())? {
        TermLookup::Found(term) => Ok(Saved::Saved(term)),
        TermLookup::Missing | TermLookup::Refused(_) => Ok(Saved::Refused(TermRefusal {
            code: "term_not_updated".to_owned(),
            message: p.helpers.translate("Item not updated."),
            data: PhpValue::Null,
        })),
    }
}

/// `terms/{id}` POST: the arguments (400), `update_item_permissions_check()` (401, 400, 403: `manage_terms`, then
/// `edit_term`, the taxonomy checked before each), the term ports (501 area `terms`, nothing written), then the save
/// of the four fields and the answer of the `term` builder: the referer with `message=3`, or `error=1&message=5` for
/// a refused save, without `paged`, through `redirect_term_location`.
pub(crate) struct UpdateTerm {
    pub(crate) ports: ContentPortsFactory,
}

impl PlainRouteHandler for UpdateTerm {
    fn handle(&self, call: &AdminCall) -> Result<AdminReply, AdminError> {
        let p = (self.ports)();
        let user = call.user;
        let args = match parse_args(&p, call, TermRoute::Update) {
            Ok(args) => args,
            Err(reply) => return Ok(reply),
        };
        let id = args.id.unwrap_or(0);
        check_update(&p, user, &args.taxonomy, id)?;

        // Every area the write and its answer call, before anything changes.
        let terms = require(&p.terms, "terms")?;
        let writes = require(&p.term_writes, "terms")?;

        let taxonomy = match &args.taxonomy {
            Value::String(name) => name.clone(),
            _ => String::new(),
        };
        let fields = fields(&args.fields, &TERM_FIELDS);
        let mut saved = None;
        write(&p, &mut || {
            saved = Some(update_term(
                &p,
                user,
                terms.as_ref(),
                writes.as_ref(),
                id,
                &taxonomy,
                &fields,
            )?);
            Ok(Value::Null)
        })
        .map_err(|refused| text_error(&p, refused))?;
        let refused = match saved {
            Some(Saved::Saved(_)) => false,
            Some(Saved::Refused(refusal)) if ERROR_CODES.contains(&refusal.code.as_str()) => {
                return Err(text_error(&p, refusal_error(&p, &refusal)));
            }
            Some(Saved::Refused(_)) => true,
            None => {
                // Unreachable with a real `WriteScope`, which always runs the write: a bracket that answered
                // without running it is a port's failure (500). R7B-7: no fallback for a result that is neither a
                // term nor a `WP_Error`, as the typed contract cannot produce one.
                return Err(internal(&p));
            }
        };

        let back = referer(&p, &args.referer, &taxonomy);
        let query = if refused {
            vec![
                ("error".to_owned(), "1".to_owned()),
                ("message".to_owned(), "5".to_owned()),
            ]
        } else {
            vec![("message".to_owned(), "3".to_owned())]
        };
        let location = term_redirect(&p, &p.helpers.add_query_arg(&query, &back), 1, &taxonomy)?;

        answer(
            &p,
            user,
            "term",
            AnswerArgs {
                id,
                taxonomy,
                list: args.list,
                write: "edit",
                location,
            },
        )
    }
}

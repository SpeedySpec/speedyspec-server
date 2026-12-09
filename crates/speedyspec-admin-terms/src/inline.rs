//! `terms/{id}/inline` POST: Quick Edit (`inline_item()`), over `wp_admin_inline_save_term()`.
//!
//! Patterns: Transaction Script ([`inline_save_term`], over `Taxonomies`, `Identity`, `Terms` and `TermWrites`);
//! Template Method (the write bracket, [`write`]); Strategy (the answer per screen, [`answer`]).

use indexmap::IndexMap;
use speedyspec_admin::text::{WRITE_FAILED_MESSAGE, write_failed};
use speedyspec_admin_content::ContentPorts;
use speedyspec_admin_content::ContentPortsFactory;
use speedyspec_admin_content::errors::{internal, require, text_error};
use speedyspec_admin_contracts::{AdminCall, AdminError, AdminReply, PlainRouteHandler};
use speedyspec_admin_shell::errors::error;
use speedyspec_operation_contracts::Value;
use speedyspec_php_serialize::{PhpKey, PhpValue};
use speedyspec_wp_taxonomy_contracts::{Term, TermLookup, TermWriteError, TermWrites, Terms};

use crate::answers::{AnswerArgs, answer};
use crate::args::{INLINE_FIELDS, TermRoute, fields, parse_args, slashed};
use crate::errors::{refusal_error, term_forbidden};
use crate::permissions::check_inline;
use crate::taxonomy::taxonomy_facts;
use crate::write::write;

/// `wp_admin_inline_save_term( $term_id, $taxonomy, $fields )`: the taxonomy read again (`invalid_taxonomy`, 400),
/// `edit_term` of the id checked again (`term_forbidden`, 403, also for id 0), then
/// `wp_update_term( $term_id, $taxonomy, $args )` with `$args = wp_slash( $fields )` and `description` the stored
/// term's, not slashed (null when `get_term()` gives no `WP_Term`), as Quick Edit sends it. The updated term is read
/// again. A `WP_Error` with a message (the update's, or the read's) is answered as it is ([`refusal_error`]);
/// anything else that is not a term is `term_not_updated`, "Item not updated." (400). A failure the write cannot
/// hide, or a read that fails, is `term_write_failed` (500), the controller's caught `Throwable`.
pub fn inline_save_term(
    p: &ContentPorts,
    user: Option<u64>,
    terms: &dyn Terms,
    writes: &dyn TermWrites,
    id: u64,
    taxonomy: &str,
    fields: &IndexMap<String, String>,
) -> Result<Term, AdminError> {
    if taxonomy_facts(p, taxonomy)?.is_none() {
        return Err(error(
            "invalid_taxonomy",
            p.helpers.translate("Invalid taxonomy."),
            400,
        ));
    }
    if id == 0 || !p.identity.can(user, "edit_term", &[id_arg(id)]) {
        return Err(term_forbidden(
            p,
            "Sorry, you are not allowed to edit this item.",
        ));
    }

    let failed = || write_failed("term", &p.helpers.translate(WRITE_FAILED_MESSAGE));
    let description = match terms.get(id, taxonomy).map_err(|_| failed())? {
        TermLookup::Found(tag) => PhpValue::Str(tag.description.into_bytes()),
        TermLookup::Missing | TermLookup::Refused(_) => PhpValue::Null,
    };
    let mut args = slashed(fields);
    if let PhpValue::Array(entries) = &mut args {
        entries.push((PhpKey::Str(b"description".to_vec()), description));
    }

    let not_updated = || {
        error(
            "term_not_updated",
            p.helpers.translate("Item not updated."),
            400,
        )
    };
    let refused = match writes.update(id, taxonomy, args) {
        Ok(updated) => match terms.get(updated.term_id, taxonomy).map_err(|_| failed())? {
            TermLookup::Found(tag) => return Ok(tag),
            TermLookup::Missing => return Err(not_updated()),
            TermLookup::Refused(refusal) => refusal,
        },
        Err(TermWriteError::Refused(refusal)) => refusal,
        Err(TermWriteError::Failed(_)) => return Err(failed()),
    };
    if refused.message.is_empty() {
        return Err(not_updated());
    }
    Err(refusal_error(p, &refused))
}

/// `terms/{id}/inline` POST: the arguments (400), `inline_item_permissions_check()` (401, 400, 403), the term ports
/// (501 area `terms`, nothing written), then the write of `name` and `slug` only (the body's `parent` and
/// `description` are not Quick Edit's) and the answer for the request's screen.
pub(crate) struct InlineTerm {
    pub(crate) ports: ContentPortsFactory,
}

impl PlainRouteHandler for InlineTerm {
    fn handle(&self, call: &AdminCall) -> Result<AdminReply, AdminError> {
        let p = (self.ports)();
        let user = call.user;
        let args = match parse_args(&p, call, TermRoute::Inline) {
            Ok(args) => args,
            Err(reply) => return Ok(reply),
        };
        let id = args.id.unwrap_or(0);
        check_inline(&p, user, &args.taxonomy, id)?;

        // Every area the write and its answer call, before anything changes.
        let terms = require(&p.terms, "terms")?;
        let writes = require(&p.term_writes, "terms")?;

        let taxonomy = match &args.taxonomy {
            Value::String(name) => name.clone(),
            _ => String::new(),
        };
        let fields = fields(&args.fields, &INLINE_FIELDS);
        let mut saved = None;
        write(&p, &mut || {
            let term = inline_save_term(
                &p,
                user,
                terms.as_ref(),
                writes.as_ref(),
                id,
                &taxonomy,
                &fields,
            )?;
            saved = Some(term);
            Ok(Value::Null)
        })
        .map_err(|refused| text_error(&p, refused))?;
        let Some(saved) = saved else {
            // Unreachable with a real `WriteScope`, which always runs the write: a bracket that answered without
            // running it is a port's failure (500). R7B-7: no fallback for a result that is neither a term nor a
            // `WP_Error`, as the typed contract cannot produce one.
            return Err(internal(&p));
        };

        answer(
            &p,
            user,
            &args.screen,
            AnswerArgs {
                id: saved.term_id,
                taxonomy,
                list: args.list,
                write: "inline",
                location: String::new(),
            },
        )
    }
}

/// `$term_id` as the capability's argument.
fn id_arg(id: u64) -> Value {
    Value::Int(i64::try_from(id).unwrap_or(i64::MAX))
}

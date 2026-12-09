//! `terms` POST: the add form (`create_item()`), over `wp_admin_insert_term()`.
//!
//! Patterns: Transaction Script ([`insert_term`], over `Taxonomies`, `Identity` and `TermWrites`); Template Method
//! (the write bracket, [`write`]); Strategy (the answer per screen, [`answer`]).

use indexmap::IndexMap;
use speedyspec_admin::text::WRITE_FAILED_MESSAGE;
use speedyspec_admin_content::errors::{internal, require, text_error};
use speedyspec_admin_content::{ContentPorts, ContentPortsFactory, wp_slash};
use speedyspec_admin_contracts::{AdminCall, AdminError, AdminReply, PlainRouteHandler};
use speedyspec_admin_shell::errors::error;
use speedyspec_operation_contracts::Value;
use speedyspec_wp_taxonomy_contracts::{TermIds, TermWrites};

use crate::answers::{AnswerArgs, answer};
use crate::args::{TERM_FIELDS, TermRoute, fields, parse_args, slashed};
use crate::errors::{term_forbidden, write_error};
use crate::permissions::check_create;
use crate::taxonomy::taxonomy_facts;
use crate::write::write;

/// `wp_admin_insert_term( $taxonomy, $fields )`: the taxonomy read again (`invalid_taxonomy`, 400), its
/// `edit_terms` checked again (`term_forbidden`, 403), then `wp_insert_term( $args['name'] ?? '', $taxonomy, $args )`
/// with `$args = wp_slash( $fields )`. A `WP_Error` is answered with its code, message and status
/// ([`write_error`]); its message is made text by the route, once.
pub fn insert_term(
    p: &ContentPorts,
    user: Option<u64>,
    writes: &dyn TermWrites,
    taxonomy: &str,
    fields: &IndexMap<String, String>,
) -> Result<TermIds, AdminError> {
    let Some(tax) = taxonomy_facts(p, taxonomy)? else {
        return Err(error(
            "invalid_taxonomy",
            p.helpers.translate("Invalid taxonomy."),
            400,
        ));
    };
    if !p.identity.can(user, &tax.caps.edit_terms, &[]) {
        return Err(term_forbidden(
            p,
            "Sorry, you are not allowed to create terms in this taxonomy.",
        ));
    }
    let name = fields.get("name").map(|n| wp_slash(n)).unwrap_or_default();
    writes
        .insert(&name, taxonomy, slashed(fields))
        .map_err(|e| write_error(p, e))
}

/// `create_item()`'s error answer: a `WP_Error` without a code is `error`, one without a message "An error has
/// occurred. Please reload the page and try again.", then `_wp_admin_rest_text_error()` (the one text pass).
fn create_error(p: &ContentPorts, refused: AdminError) -> AdminError {
    let refused = match refused {
        AdminError::Handler {
            code,
            message,
            status,
        } => AdminError::Handler {
            code: if code.is_empty() {
                "error".to_owned()
            } else {
                code
            },
            message: if message.is_empty() {
                p.helpers.translate(WRITE_FAILED_MESSAGE)
            } else {
                message
            },
            status,
        },
        other => other,
    };
    text_error(p, refused)
}

/// `terms` POST: the arguments (400), `create_item_permissions_check()` (401, 400, 403), the term ports (501 area
/// `terms`, nothing written), then the write and the answer for the request's screen.
pub(crate) struct CreateTerm {
    pub(crate) ports: ContentPortsFactory,
}

impl PlainRouteHandler for CreateTerm {
    fn handle(&self, call: &AdminCall) -> Result<AdminReply, AdminError> {
        let p = (self.ports)();
        let user = call.user;
        let args = match parse_args(&p, call, TermRoute::Create) {
            Ok(args) => args,
            Err(reply) => return Ok(reply),
        };
        check_create(&p, user, &args.taxonomy)?;

        // Every area the write and its answer call, before anything changes.
        require(&p.terms, "terms")?;
        let writes = require(&p.term_writes, "terms")?;

        let taxonomy = match &args.taxonomy {
            Value::String(name) => name.clone(),
            _ => String::new(),
        };
        let fields = fields(&args.fields, &TERM_FIELDS);
        let mut added = None;
        write(&p, &mut || {
            let ids = insert_term(&p, user, writes.as_ref(), &taxonomy, &fields)?;
            added = Some(ids);
            Ok(Value::Null)
        })
        .map_err(|refused| create_error(&p, refused))?;
        let Some(added) = added else {
            // Unreachable with a real `WriteScope`, which always runs the write: a bracket that answered without
            // running it is a port's failure (500). R7B-7: the reference's `'error'` fallback for a result that is
            // neither a term nor a `WP_Error` is not ported, as the typed contract cannot produce one.
            return Err(internal(&p));
        };

        answer(
            &p,
            user,
            &args.screen,
            AnswerArgs {
                id: added.term_id,
                taxonomy,
                list: args.list,
                write: "add",
                location: String::new(),
            },
        )
    }
}

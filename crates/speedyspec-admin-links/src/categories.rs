//! `POST links/categories`: the Categories box's Add New Category (`add_categories()`), over
//! `wp_admin_add_link_categories()`.
//!
//! Patterns: Transaction Script ([`add_link_categories`], over `Taxonomies`, `Identity` and `TermWrites`); Template
//! Method (the write bracket, [`write`]).

use speedyspec_admin_content::errors::{internal, require, text_error};
use speedyspec_admin_content::{ArgSpec, ArgType, ContentPorts, ContentPortsFactory, parse_args};
use speedyspec_admin_contracts::{AdminCall, AdminError, AdminReply, PlainRouteHandler};
use speedyspec_admin_shell::errors::error;
use speedyspec_operation_contracts::Value;
use speedyspec_php_serialize::{PhpKey, PhpValue};
use speedyspec_wp_taxonomy_contracts::TermWriteError;

use crate::permissions::check_links;
use crate::write::{link_write_failed, write};

/// The taxonomy of the link categories.
const LINK_CATEGORY: &str = "link_category";

/// `term_forbidden`, 403: the link categories' `manage_terms` refused, or `link_category` not registered.
fn term_forbidden(p: &ContentPorts) -> AdminError {
    error(
        "term_forbidden",
        p.helpers
            .translate("Sorry, you are not allowed to manage terms in this taxonomy."),
        403,
    )
}

/// `get_taxonomy( 'link_category' )->cap->manage_terms`: `None` when the taxonomy is not registered. With the
/// registry unbound, 501 area `terms`; a registry that fails, as a throw inside the write.
fn manage_terms_cap(p: &ContentPorts) -> Result<Option<String>, AdminError> {
    let registry = require(&p.taxonomies, "terms")?;
    let object = match registry.taxonomy(LINK_CATEGORY.as_bytes()) {
        Ok(Some(object)) => object,
        Ok(None) => return Ok(None),
        Err(_) => return Err(link_write_failed(p)),
    };
    let caps: &[(PhpKey, PhpValue)] = match &object.state.cap {
        PhpValue::Object { properties, .. } | PhpValue::Array(properties) => properties,
        _ => &[],
    };
    let cap = caps.iter().find_map(|(key, value)| match (key, value) {
        (PhpKey::Str(key), PhpValue::Str(cap)) if key == b"manage_terms" => {
            Some(String::from_utf8_lossy(cap).into_owned())
        }
        _ => None,
    });
    // `register_taxonomy()` always sets `manage_terms`.
    Ok(Some(cap.unwrap_or_else(|| "manage_terms".to_owned())))
}

/// `wp_admin_add_link_categories( $names )`: `link_category`'s `manage_terms` (403 `term_forbidden`), then each
/// comma-separated name trimmed and, unless `sanitize_title()` makes it empty, `wp_insert_term( $name,
/// 'link_category' )` as typed. A refusal (a duplicate) is skipped; each category added is `{id, name}`, the name
/// through `esc_html()`. A write the term port cannot finish is `link_write_failed` (500).
pub fn add_link_categories(
    p: &ContentPorts,
    user: Option<u64>,
    names: &str,
) -> Result<Value, AdminError> {
    let Some(cap) = manage_terms_cap(p)? else {
        return Err(term_forbidden(p));
    };
    if !p.identity.can(user, &cap, &[]) {
        return Err(term_forbidden(p));
    }
    let writes = require(&p.term_writes, "terms")?;

    let mut added = Vec::new();
    for name in names.split(',') {
        // PHP's trim(): spaces, tabs, new lines, carriage returns, NUL and vertical tabs.
        let name = name.trim_matches([' ', '\t', '\n', '\r', '\0', '\x0B']);
        if p.helpers.sanitize_title(name).is_empty() {
            continue;
        }
        let ids = match writes.insert(name, LINK_CATEGORY, PhpValue::Array(Vec::new())) {
            Ok(ids) => ids,
            Err(TermWriteError::Refused(_)) => continue,
            Err(TermWriteError::Failed(_)) => return Err(link_write_failed(p)),
        };
        added.push(Value::map([
            (
                "id",
                Value::Int(i64::try_from(ids.term_id).unwrap_or(i64::MAX)),
            ),
            ("name", Value::from(p.helpers.esc_html(name))),
        ]));
    }
    Ok(Value::List(added))
}

/// `POST links/categories`: the arguments (`names`, required; 400), `permissions_check()` (401, 403), the terms area
/// (501 `terms`: the registry, then the term writes), then the inserts, answering `{categories}`.
pub(crate) struct AddCategories {
    pub(crate) ports: ContentPortsFactory,
}

impl PlainRouteHandler for AddCategories {
    fn handle(&self, call: &AdminCall) -> Result<AdminReply, AdminError> {
        let p = (self.ports)();
        let specs = [ArgSpec::new("names", ArgType::String).required()];
        let args = match parse_args(&p, call, &specs) {
            Ok(args) => args,
            Err(reply) => return Ok(reply),
        };
        check_links(&p, call)?;
        require(&p.taxonomies, "terms")?;
        require(&p.term_writes, "terms")?;

        let names = args.str("names").unwrap_or("").to_owned();
        let mut added = None;
        write(&p, &mut || {
            added = Some(add_link_categories(&p, call.user, &names)?);
            Ok(Value::Null)
        })
        .map_err(|refused| text_error(&p, refused))?;
        let Some(added) = added else {
            // Unreachable with a real `WriteScope`, which always runs the write.
            return Err(internal(&p));
        };

        Ok(AdminReply::ok(Value::map([("categories", added)])))
    }
}

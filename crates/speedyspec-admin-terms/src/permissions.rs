//! The term routes' permission checks, step for step as the controller makes them: signed in (401), a registered
//! taxonomy (400 `invalid_taxonomy`) shown in the admin (403 `term_forbidden`), then the route's capability (403
//! `term_forbidden`). Capabilities, the meta capabilities `edit_term` and `delete_term` included, go through
//! `Identity::can` (R7B-8). With the registry unbound, 501 area `terms` follows the 401 (R7B-5).

use speedyspec_admin_content::ContentPorts;
use speedyspec_admin_content::errors::not_logged_in;
use speedyspec_admin_contracts::AdminError;
use speedyspec_admin_shell::errors::error;
use speedyspec_operation_contracts::Value;

use crate::errors::term_forbidden;
use crate::taxonomy::{TaxonomyFacts, taxonomy_facts};

/// The controller's `check_taxonomy()`: signed in, then a non-empty string naming a registered taxonomy, then one
/// with `show_ui`.
pub fn check_taxonomy(
    p: &ContentPorts,
    user: Option<u64>,
    taxonomy: &Value,
) -> Result<TaxonomyFacts, AdminError> {
    if user.is_none() {
        return Err(not_logged_in(p));
    }
    let facts = match taxonomy {
        Value::String(name) if !name.is_empty() => taxonomy_facts(p, name)?,
        _ => None,
    };
    let Some(facts) = facts else {
        return Err(error(
            "invalid_taxonomy",
            p.helpers.translate("Invalid taxonomy."),
            400,
        ));
    };
    if !facts.show_ui {
        return Err(term_forbidden(
            p,
            "Sorry, you are not allowed to edit terms in this taxonomy.",
        ));
    }
    Ok(facts)
}

/// The controller's `check()`: [`check_taxonomy`], then `can` with the taxonomy, refused with `message`.
pub fn check(
    p: &ContentPorts,
    user: Option<u64>,
    taxonomy: &Value,
    can: &dyn Fn(&TaxonomyFacts) -> bool,
    message: &str,
) -> Result<TaxonomyFacts, AdminError> {
    let facts = check_taxonomy(p, user, taxonomy)?;
    if !can(&facts) {
        return Err(term_forbidden(p, message));
    }
    Ok(facts)
}

/// The controller's `check_manage_terms()`: the taxonomy's `manage_terms`, which `edit-tags.php` checks before any
/// of its cases.
pub fn check_manage_terms(
    p: &ContentPorts,
    user: Option<u64>,
    taxonomy: &Value,
) -> Result<TaxonomyFacts, AdminError> {
    check(
        p,
        user,
        taxonomy,
        &|tax| p.identity.can(user, &tax.caps.manage_terms, &[]),
        "Sorry, you are not allowed to manage terms in this taxonomy.",
    )
}

/// `terms` POST (`create_item_permissions_check()`): the taxonomy's `edit_terms`.
pub fn check_create(
    p: &ContentPorts,
    user: Option<u64>,
    taxonomy: &Value,
) -> Result<TaxonomyFacts, AdminError> {
    check(
        p,
        user,
        taxonomy,
        &|tax| p.identity.can(user, &tax.caps.edit_terms, &[]),
        "Sorry, you are not allowed to create terms in this taxonomy.",
    )
}

/// `terms/{id}/inline` POST (`inline_item_permissions_check()`): `edit_term` of the term.
pub fn check_inline(
    p: &ContentPorts,
    user: Option<u64>,
    taxonomy: &Value,
    id: u64,
) -> Result<TaxonomyFacts, AdminError> {
    check(
        p,
        user,
        taxonomy,
        &|_| p.identity.can(user, "edit_term", &[id_arg(id)]),
        "Sorry, you are not allowed to edit this item.",
    )
}

/// `terms/{id}` POST (`update_item_permissions_check()`): [`check_manage_terms`], then [`check_inline`], each
/// checking the taxonomy again.
pub fn check_update(
    p: &ContentPorts,
    user: Option<u64>,
    taxonomy: &Value,
    id: u64,
) -> Result<TaxonomyFacts, AdminError> {
    check_manage_terms(p, user, taxonomy)?;
    check_inline(p, user, taxonomy, id)
}

/// `terms/{id}` DELETE (`delete_item_permissions_check()`): from the term edit screen (`screen` `term`),
/// [`check_manage_terms`] first; then `delete_term` of the term.
pub fn check_delete(
    p: &ContentPorts,
    user: Option<u64>,
    taxonomy: &Value,
    id: u64,
    screen: &str,
) -> Result<TaxonomyFacts, AdminError> {
    if screen == "term" {
        check_manage_terms(p, user, taxonomy)?;
    }
    check(
        p,
        user,
        taxonomy,
        &|_| p.identity.can(user, "delete_term", &[id_arg(id)]),
        "Sorry, you are not allowed to delete this item.",
    )
}

/// `terms/bulk` POST (`bulk_items_permissions_check()`): [`check_manage_terms`].
pub fn check_bulk(
    p: &ContentPorts,
    user: Option<u64>,
    taxonomy: &Value,
) -> Result<TaxonomyFacts, AdminError> {
    check_manage_terms(p, user, taxonomy)
}

/// `terms/search` GET (`get_items_permissions_check()`): signed in; the taxonomy's capability is the search's own.
pub fn check_search(p: &ContentPorts, user: Option<u64>) -> Result<(), AdminError> {
    if user.is_none() {
        return Err(not_logged_in(p));
    }
    Ok(())
}

/// `(int) $request['id']` as the capability's argument.
pub(crate) fn id_arg(id: u64) -> Value {
    Value::Int(i64::try_from(id).unwrap_or(i64::MAX))
}

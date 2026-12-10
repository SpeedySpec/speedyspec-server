//! What the term routes read of a registered taxonomy (`get_taxonomy()`'s `WP_Taxonomy`), from the registry behind
//! the `Taxonomies` port.

use speedyspec_admin_content::ContentPorts;
use speedyspec_admin_content::errors::{port_failed, require};
use speedyspec_admin_contracts::AdminError;
use speedyspec_php_serialize::PhpValue;
use speedyspec_php_serialize::semantics::{get, is_empty};

/// `$tax->cap`: the capabilities of the taxonomy's terms.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TermCaps {
    pub manage_terms: String,
    pub edit_terms: String,
    pub delete_terms: String,
    pub assign_terms: String,
}

/// The `WP_Taxonomy` properties the term routes read.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TaxonomyFacts {
    pub name: String,
    pub show_ui: bool,
    pub hierarchical: bool,
    pub caps: TermCaps,
    /// `$tax->labels->not_found`.
    pub not_found: String,
}

/// `get_taxonomy( $name )`: `None` when it is not registered. With the registry unbound, 501 area `terms` (R7B-5);
/// a registry that fails, as a port's failure (`port_failed`).
pub fn taxonomy_facts(p: &ContentPorts, name: &str) -> Result<Option<TaxonomyFacts>, AdminError> {
    let registry = require(&p.taxonomies, "terms")?;
    let object = match registry.taxonomy(name.as_bytes()) {
        Ok(Some(object)) => object,
        Ok(None) => return Ok(None),
        Err(_) => return port_failed(p),
    };
    let state = &object.state;
    let caps = properties(&state.cap);
    let cap = |key: &str| text(get(caps, key)).unwrap_or_else(|| key.to_owned());
    Ok(Some(TaxonomyFacts {
        name: String::from_utf8_lossy(object.name.as_bytes()).into_owned(),
        show_ui: !is_empty(&state.show_ui),
        hierarchical: !is_empty(&state.hierarchical),
        caps: TermCaps {
            manage_terms: cap("manage_terms"),
            edit_terms: cap("edit_terms"),
            delete_terms: cap("delete_terms"),
            assign_terms: cap("assign_terms"),
        },
        not_found: text(get(properties(&state.labels), "not_found")).unwrap_or_default(),
    }))
}

/// An object's (or array's) properties.
fn properties(value: &PhpValue) -> &[(speedyspec_php_serialize::PhpKey, PhpValue)] {
    match value {
        PhpValue::Object { properties, .. } | PhpValue::Array(properties) => properties,
        _ => &[],
    }
}

/// A string property.
fn text(value: Option<&PhpValue>) -> Option<String> {
    match value {
        Some(PhpValue::Str(bytes)) => Some(String::from_utf8_lossy(bytes).into_owned()),
        _ => None,
    }
}

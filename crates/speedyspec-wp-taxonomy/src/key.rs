//! `register_taxonomy()`'s name check (taxonomy.php L537-L540, WordPress 7.2-RC2).

use speedyspec_php_serialize::PhpValue;
use speedyspec_php_serialize::semantics::{is_empty, to_php_string};
use speedyspec_wp_taxonomy_contracts::{TaxonomyError, TermError};

/// The version `register_taxonomy()`'s `_doing_it_wrong()` names for a bad name.
pub const NAME_LENGTH_VERSION: &str = "4.2.0";

/// `empty( $taxonomy ) || strlen( $taxonomy ) > 32`: [`TermError::TaxonomyLengthInvalid`] for an empty name or one
/// over 32 bytes, `None` for a name WordPress registers.
///
/// `strlen()` is PHP's, without strict types: a scalar counts as its string form (`123` is 3 bytes, `true` 1), and
/// an array or an object is the `TypeError` PHP raises, as [`TaxonomyError::Type`] (an object with `__toString()` is
/// the caller's to convert first).
pub fn check_name(name: &PhpValue) -> Result<Option<TermError>, TaxonomyError> {
    if is_empty(name) {
        return Ok(Some(TermError::TaxonomyLengthInvalid));
    }
    let given = match name {
        PhpValue::Array(_) => Some("array".to_string()),
        PhpValue::Object { class, .. }
        | PhpValue::Custom { class, .. }
        | PhpValue::Enum { class, .. } => Some(class.clone()),
        _ => None,
    };
    if let Some(given) = given {
        return Err(TaxonomyError::Type(format!(
            "strlen(): Argument #1 ($string) must be of type string, {given} given"
        )));
    }
    Ok((to_php_string(name).len() > 32).then_some(TermError::TaxonomyLengthInvalid))
}

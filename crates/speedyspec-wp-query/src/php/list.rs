//! `wp_parse_list( $input_list )` (functions.php L5136, 7.2-RC2), as `wp_parse_id_list()` and `get_pages()` read a
//! list given as an array, an int or a comma- and space-separated string.

use speedyspec_php_serialize::{PhpKey, PhpValue};
use speedyspec_wp_query_contracts::{ObjectStrings, QueryError};

use super::cast::is_scalar;
use super::patterns::ID_LIST;
use super::string_arg;

/// `wp_parse_list( $input_list )` (functions.php L5136): an int as the list of its text; any other non-array split
/// on runs of white space and commas (`preg_split( '/[\s,]+/', …, PREG_SPLIT_NO_EMPTY )`, its subject read as a
/// `string` parameter: null is `''`, a `Stringable` its text, any other object PHP's `TypeError`); an array's scalar
/// entries, keys kept.
pub(crate) fn wp_parse_list(
    strings: &dyn ObjectStrings,
    value: &PhpValue,
) -> Result<Vec<(PhpKey, PhpValue)>, QueryError> {
    match value {
        PhpValue::Int(i) => Ok(vec![(
            PhpKey::Int(0),
            PhpValue::Str(i.to_string().into_bytes()),
        )]),
        PhpValue::Array(items) => Ok(items
            .iter()
            .filter(|(_, v)| is_scalar(v))
            .cloned()
            .collect()),
        other => {
            let subject = string_arg(strings, "preg_split", 2, "subject", other)?;
            let PhpValue::Array(pieces) = ID_LIST.split(&subject)? else {
                return Ok(Vec::new());
            };
            Ok(pieces
                .into_iter()
                .filter(|(_, piece)| !matches!(piece, PhpValue::Str(s) if s.is_empty()))
                .enumerate()
                .map(|(i, (_, piece))| (PhpKey::Int(i as i64), piece))
                .collect())
        }
    }
}

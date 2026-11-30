//! `query_vars_hash` (class-wp-query.php L1179): `md5( serialize( $this->query_vars ) )`.

use md5::{Digest, Md5};
use speedyspec_php_serialize::PhpValue;
use speedyspec_wp_query_contracts::{ObjectValues, QueryError};

/// `md5( serialize( $query_vars ) )` as `parse_query()` stores it in the private `query_vars_hash` (L1179): the
/// MD5 of `objects`' `serialize()` (PHP's own for a value holding objects) as 32 lowercase hexadecimal characters,
/// a PHP string. A `__serialize()` or `__sleep()` that throws is [`QueryError::Thrown`].
pub fn query_vars_hash(
    objects: &dyn ObjectValues,
    query_vars: &PhpValue,
) -> Result<PhpValue, QueryError> {
    let serialized = objects.serialize(query_vars)?;
    let hex: String = Md5::digest(&serialized)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    Ok(PhpValue::Str(hex.into_bytes()))
}

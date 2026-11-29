//! `WP_Meta_Query::get_cast_for_type()` (class-wp-meta-query.php L319-L335).

use speedyspec_php_serialize::PhpValue;
use speedyspec_wp_query_contracts::{ObjectStrings, QueryError};

use crate::php::{strtoupper, truthy};

/// `get_cast_for_type( $type )` (L319): `CHAR` for an empty or unknown type, `SIGNED` for `NUMERIC`, otherwise the
/// type upper-cased. An array type is `strtoupper()`'s `TypeError`, as in WordPress.
pub(crate) fn cast_for_type(
    strings: &dyn ObjectStrings,
    ty: &PhpValue,
) -> Result<String, QueryError> {
    if !truthy(ty) {
        return Ok("CHAR".into());
    }
    let meta_type = strtoupper(strings, ty)?;
    if !matches_cast(&meta_type) {
        return Ok("CHAR".into());
    }
    if meta_type == b"NUMERIC" {
        return Ok("SIGNED".into());
    }
    Ok(String::from_utf8(meta_type).expect("a type the pattern matches is ASCII"))
}

/// L326's pattern, `/^(?:BINARY|CHAR|DATE|DATETIME|SIGNED|UNSIGNED|TIME|NUMERIC(?:\(\d+(?:,\s?\d+)?\))?|
/// DECIMAL(?:\(\d+(?:,\s?\d+)?\))?)$/`, whose `$` also matches before one final line feed.
fn matches_cast(text: &[u8]) -> bool {
    let body = text.strip_suffix(b"\n").unwrap_or(text);
    match body {
        b"BINARY" | b"CHAR" | b"DATE" | b"DATETIME" | b"SIGNED" | b"UNSIGNED" | b"TIME" => true,
        _ => [b"NUMERIC".as_slice(), b"DECIMAL"]
            .iter()
            .any(|name| body.strip_prefix(*name).is_some_and(precision)),
    }
}

/// `(?:\(\d+(?:,\s?\d+)?\))?`, the whole of `rest`.
fn precision(rest: &[u8]) -> bool {
    if rest.is_empty() {
        return true;
    }
    let Some(inner) = rest.strip_prefix(b"(").and_then(|r| r.strip_suffix(b")")) else {
        return false;
    };
    let digits = |s: &[u8]| !s.is_empty() && s.iter().all(u8::is_ascii_digit);
    match inner.iter().position(|&b| b == b',') {
        None => digits(inner),
        Some(comma) => {
            let scale = &inner[comma + 1..];
            let scale = match scale.first() {
                Some(b' ' | b'\t' | b'\n' | 0x0B | 0x0C | b'\r') => &scale[1..],
                _ => scale,
            };
            digits(&inner[..comma]) && digits(scale)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cast(text: &str) -> String {
        cast_for_type(
            &crate::NoObjectStrings,
            &PhpValue::Str(text.as_bytes().to_vec()),
        )
        .unwrap()
    }

    #[test]
    fn the_pattern_matches_as_pcre_does() {
        assert_eq!(cast("numeric"), "SIGNED");
        assert_eq!(cast("DECIMAL(10, 2)"), "DECIMAL(10, 2)");
        assert_eq!(cast("DECIMAL(10,)"), "CHAR");
        assert_eq!(cast("NUMERIC()"), "CHAR");
        assert_eq!(cast("DATE\n"), "DATE\n");
        assert_eq!(cast("DATE\n\n"), "CHAR");
        assert_eq!(cast(" DATE"), "CHAR");
        assert_eq!(
            cast_for_type(&crate::NoObjectStrings, &PhpValue::Int(0)).unwrap(),
            "CHAR"
        );
        assert!(
            cast_for_type(
                &crate::NoObjectStrings,
                &PhpValue::Array(vec![(
                    speedyspec_php_serialize::PhpKey::Int(0),
                    PhpValue::Null
                )])
            )
            .is_err()
        );
    }
}

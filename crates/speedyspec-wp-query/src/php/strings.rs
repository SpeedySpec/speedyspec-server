//! PHP's string functions and the WordPress helpers built on them, over bytes: `addcslashes()` as wpdb's
//! `esc_like()`, `sanitize_key()`, `trim()` with a character list, `urldecode()`, `stripslashes()` and
//! `str_contains()`.

use speedyspec_php_serialize::{PhpValue, from_hook_value, to_hook_value};
use speedyspec_wp_hooks_contracts::HookApi;
use speedyspec_wp_query_contracts::{ObjectStrings, QueryError};

use super::string_arg;
use crate::hooks::apply_filters;

/// `wpdb::esc_like( $text )`: `addcslashes( $text, '_%\\' )`.
pub(crate) fn esc_like(
    strings: &dyn ObjectStrings,
    value: &PhpValue,
) -> Result<Vec<u8>, QueryError> {
    let bytes = string_arg(strings, "addcslashes", 1, "string", value)?;
    let mut out = Vec::with_capacity(bytes.len() + 4);
    for b in bytes {
        if matches!(b, b'_' | b'%' | b'\\') {
            out.push(b'\\');
        }
        out.push(b);
    }
    Ok(out)
}

/// `sanitize_key( $key )` (formatting.php L2194) of a string key: lower-cased, all but `[a-z0-9_\-]` removed, then
/// the `sanitize_key` filter (skipped when nothing is hooked), whose answer is kept as it is: a caller stores it
/// where WordPress stores it and converts it where WordPress converts it. A local copy until a formatting port
/// exists; it moves there then.
pub(crate) fn sanitize_key(hooks: &dyn HookApi, raw: &[u8]) -> Result<PhpValue, QueryError> {
    sanitize_key_value(hooks, &PhpValue::Str(raw.to_vec()))
}

/// `sanitize_key( $key )` of any value (formatting.php L2194): a scalar's string sanitized as [`sanitize_key`] does
/// it, anything else `''`; the `sanitize_key` filter is given the value as it was.
pub(crate) fn sanitize_key_value(
    hooks: &dyn HookApi,
    key: &PhpValue,
) -> Result<PhpValue, QueryError> {
    let sanitized: Vec<u8> = if super::cast::is_scalar(key) {
        speedyspec_php_serialize::semantics::to_php_string(key)
            .to_ascii_lowercase()
            .into_iter()
            .filter(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'_' | b'-'))
            .collect()
    } else {
        Vec::new()
    };
    let filtered = apply_filters(
        hooks,
        "sanitize_key",
        to_hook_value(&PhpValue::Str(sanitized)),
        vec![to_hook_value(key)],
    )?;
    from_hook_value(&filtered).map_err(|_| {
        QueryError::Hook("the sanitize_key filter answered a value that is not PHP's".into())
    })
}

/// `trim( $string, $characters )` of bytes, for a character list WordPress writes out in full (no `..` range).
pub(crate) fn trim_chars(bytes: &[u8], characters: &[u8]) -> Vec<u8> {
    let strip = |b: &u8| characters.contains(b);
    let start = bytes.iter().position(|b| !strip(b)).unwrap_or(bytes.len());
    let end = bytes
        .iter()
        .rposition(|b| !strip(b))
        .map_or(start, |e| e + 1);
    bytes[start..end].to_vec()
}

/// `urldecode( $string )`: `+` is a space and `%XX` (either case) the byte it names; a `%` not followed by two
/// hexadecimal digits stays as it is.
pub(crate) fn urldecode(bytes: &[u8]) -> Vec<u8> {
    let hex = |b: u8| (b as char).to_digit(16).map(|d| d as u8);
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'+' => out.push(b' '),
            b'%' if i + 2 < bytes.len() => match (hex(bytes[i + 1]), hex(bytes[i + 2])) {
                (Some(h), Some(l)) => {
                    out.push(h << 4 | l);
                    i += 3;
                    continue;
                }
                _ => out.push(b'%'),
            },
            b => out.push(b),
        }
        i += 1;
    }
    out
}

/// `str_replace( $search, $replace, $subject )` of bytes, for a search that is not empty.
pub(crate) fn str_replace(search: &[u8], replacement: &[u8], subject: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(subject.len());
    let mut i = 0;
    while i < subject.len() {
        if subject[i..].starts_with(search) {
            out.extend_from_slice(replacement);
            i += search.len();
        } else {
            out.push(subject[i]);
            i += 1;
        }
    }
    out
}

/// `stripslashes( $string )`: each backslash removed and the byte after it kept, `\0` the NUL byte, a doubled
/// backslash one backslash, and a lone backslash at the end dropped.
// Called once `parse_query()` and `parse_search()` are in Rust; the tests reach it now.
#[allow(dead_code)]
pub(crate) fn stripslashes(bytes: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'\\' {
            match bytes.get(i + 1) {
                Some(b'0') => out.push(0),
                Some(&b) => out.push(b),
                None => {}
            }
            i += 2;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    out
}

/// `str_contains( $haystack, $needle )` with the haystack as PHP reads a `string` parameter: a scalar converted, a
/// `Stringable` object's `__toString()`, and an array or other object the `TypeError`
/// (`str_contains(): Argument #1 ($haystack) must be of type string, array given`).
pub(crate) fn str_contains_checked(
    strings: &dyn ObjectStrings,
    haystack: &PhpValue,
    needle: &[u8],
) -> Result<bool, QueryError> {
    let haystack = string_arg(strings, "str_contains", 1, "haystack", haystack)?;
    Ok(needle.is_empty() || haystack.windows(needle.len()).any(|w| w == needle))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::walk::NoObjectStrings;

    #[test]
    fn string_functions_follow_php() {
        assert_eq!(urldecode(b"a+b%2C%2cc%zz%4"), b"a b,,c%zz%4");
        assert_eq!(urldecode(b"%E9"), vec![0xE9]);
        assert_eq!(stripslashes(b"a\\'b\\\\c\\0d\\"), b"a'b\\c\0d");
        assert_eq!(trim_chars(b"//a/b//", b"/"), b"a/b");
        assert!(
            str_contains_checked(
                &NoObjectStrings,
                &PhpValue::Str(b"rss2".to_vec()),
                b"comments-"
            )
            .is_ok_and(|c| !c)
        );
        match str_contains_checked(&NoObjectStrings, &PhpValue::Array(Vec::new()), b"x") {
            Err(QueryError::Type(m)) => assert_eq!(
                m,
                "str_contains(): Argument #1 ($haystack) must be of type string, array given"
            ),
            other => panic!("{other:?}"),
        }
    }
}

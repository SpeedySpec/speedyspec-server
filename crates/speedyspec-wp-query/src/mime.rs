//! post.php's two MIME type helpers (7.2-RC2): `wp_match_mime_types()` (L3900-L3940) and
//! `wp_post_mime_type_where()` (L3953-L4001), the second the clause `WP_Query` adds for `post_mime_type`.
//!
//! Both are pure: bytes in, bytes or a PHP array out. `wp_match_mime_types()` orders its patterns with `asort()`, so
//! the order of its answer is PHP's own: the patterns are sorted by this crate's port of `zend_sort()` and `<=>`
//! ([`php_sort`]), and each is matched with PCRE2 (the static PHP's own), as `preg_match()` matches it. Byte mode, no
//! `u` modifier, C locale, as WordPress writes the patterns.

use pcre2::bytes::RegexBuilder;
use speedyspec_php_serialize::semantics::{is_empty, to_array, to_array_key, to_php_string};
use speedyspec_php_serialize::{PhpKey, PhpValue};
use speedyspec_wp_query_contracts::QueryError;

use crate::php::sort::php_sort;
use crate::php::type_error;
use crate::walk::NoObjectStrings;

/// `trim()`'s default characters.
fn trim(bytes: &[u8]) -> Vec<u8> {
    let strip = |b: &u8| b" \t\n\r\0\x0B".contains(b);
    let start = bytes.iter().position(|b| !strip(b)).unwrap_or(bytes.len());
    let end = bytes
        .iter()
        .rposition(|b| !strip(b))
        .map_or(start, |e| e + 1);
    bytes[start..end].to_vec()
}

/// `array_map( 'trim', explode( ',', $string ) )`, as a list.
fn trimmed_list(bytes: &[u8]) -> Vec<(PhpKey, PhpValue)> {
    bytes
        .split(|&b| b == b',')
        .enumerate()
        .map(|(i, piece)| (PhpKey::Int(i as i64), PhpValue::Str(trim(piece))))
        .collect()
}

/// A value as `explode()` or `preg_match()` reads a `string` parameter: a scalar converted, an array PHP's
/// `TypeError`.
fn string_param(
    function: &str,
    position: u8,
    name: &str,
    value: &PhpValue,
) -> Result<Vec<u8>, QueryError> {
    match value {
        PhpValue::Array(_) => Err(type_error(function, position, name, "string", value)),
        other => Ok(to_php_string(other)),
    }
}

/// `preg_quote( $str )` with no delimiter: PHP 8's special characters, NUL as `\000`.
fn preg_quote(bytes: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(bytes.len() * 2);
    for &b in bytes {
        match b {
            b'.' | b'\\' | b'+' | b'*' | b'?' | b'[' | b'^' | b']' | b'$' | b'(' | b')' | b'{'
            | b'}' | b'=' | b'!' | b'<' | b'>' | b'|' | b':' | b'-' | b'#' => {
                out.push(b'\\');
                out.push(b);
            }
            0 => out.extend_from_slice(b"\\000"),
            _ => out.push(b),
        }
    }
    out
}

/// Replaces every non-overlapping `needle` in `haystack` with `with` (`str_replace()` of one string).
fn replace(haystack: &[u8], needle: &[u8], with: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(haystack.len());
    let mut i = 0;
    while i < haystack.len() {
        if haystack[i..].starts_with(needle) {
            out.extend_from_slice(with);
            i += needle.len();
        } else {
            out.push(haystack[i]);
            i += 1;
        }
    }
    out
}

/// `preg_match( "#$pattern#", $subject )`: a pattern PCRE2 refuses matches nothing, as `preg_match()` answers false.
fn preg_match(pattern: &[u8], subject: &[u8]) -> bool {
    let Ok(body) = std::str::from_utf8(pattern) else {
        return false;
    };
    RegexBuilder::new()
        .build(body)
        .ok()
        .and_then(|re| re.is_match(subject).ok())
        .unwrap_or(false)
}

/// `wp_match_mime_types( $wildcard_mime_types, $real_mime_types )`: for each wildcard type (a key as PHP makes an
/// array key of it), the real types it matches, in the order of the patterns `asort()` leaves.
pub fn match_mime_types(wildcard: &PhpValue, real: &PhpValue) -> Result<PhpValue, QueryError> {
    let wildcards = match wildcard {
        PhpValue::Str(s) => trimmed_list(s),
        other => to_array(other.clone()),
    };
    let reals = match real {
        PhpValue::Str(s) => trimmed_list(s),
        other => to_array(other.clone()),
    };

    const WILD: &[u8] = b"[-._a-z0-9]*";
    let mut patternses: Vec<(PhpKey, PhpValue)> = Vec::new();
    let mut push = |key: &PhpKey, pattern: Vec<u8>| {
        let n = patternses.len() as i64;
        patternses.push((
            PhpKey::Int(n),
            PhpValue::Array(vec![(key.clone(), PhpValue::Str(pattern))]),
        ));
    };
    for (_, type_value) in &wildcards {
        let key = to_array_key(type_value)
            .ok_or_else(|| QueryError::Type("Illegal offset type".into()))?;
        let text = string_param("explode", 2, "string", type_value)?;
        for (_, mime) in trimmed_list(&text) {
            let mime = to_php_string(&mime);
            let regex = replace(
                &preg_quote(&replace(&mime, b"*", b"__wildcard__")),
                b"__wildcard__",
                WILD,
            );
            push(&key, [b"^".as_slice(), &regex, b"$"].concat());
            if !mime.contains(&b'/') {
                push(&key, [b"^".as_slice(), &regex, b"/"].concat());
                push(&key, regex);
            }
        }
    }

    let sorted = php_sort(&NoObjectStrings, &PhpValue::Array(patternses))?;
    let mut matches: Vec<(PhpKey, Vec<PhpValue>)> = Vec::new();
    if let PhpValue::Array(sorted) = sorted {
        for (_, patterns) in sorted {
            let PhpValue::Array(patterns) = patterns else {
                continue;
            };
            for (key, pattern) in patterns {
                let pattern = to_php_string(&pattern);
                for (_, real) in &reals {
                    let subject = string_param("preg_match", 2, "subject", real)?;
                    if !preg_match(&pattern, &subject) {
                        continue;
                    }
                    match matches.iter_mut().find(|(k, _)| *k == key) {
                        Some((_, found)) if found.contains(real) => {}
                        Some((_, found)) => found.push(real.clone()),
                        None => matches.push((key.clone(), vec![real.clone()])),
                    }
                }
            }
        }
    }
    Ok(PhpValue::Array(
        matches
            .into_iter()
            .map(|(key, found)| {
                let list = found
                    .into_iter()
                    .enumerate()
                    .map(|(i, v)| (PhpKey::Int(i as i64), v))
                    .collect();
                (key, PhpValue::Array(list))
            })
            .collect(),
    ))
}

/// Keeps the bytes `keep` accepts (`preg_replace( '/[^…]/', '', $s )` of an ASCII class).
fn only(bytes: &[u8], keep: impl Fn(u8) -> bool) -> Vec<u8> {
    bytes.iter().copied().filter(|&b| keep(b)).collect()
}

/// `[-*.a-zA-Z0-9]`.
fn group_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || matches!(b, b'-' | b'*' | b'.')
}

/// `wp_post_mime_type_where( $post_mime_types, $table_alias )`: `' AND (… OR …) '`, or `''` when no type is given or
/// one of them is a wildcard of everything.
pub fn post_mime_type_where(types: &PhpValue, table_alias: &[u8]) -> Vec<u8> {
    let types = match types {
        PhpValue::Str(s) => trimmed_list(s)
            .into_iter()
            .filter(|(_, v)| !matches!(v, PhpValue::Str(s) if s.is_empty()))
            .collect(),
        other => to_array(other.clone()),
    };
    let alias = !is_empty(&PhpValue::Str(table_alias.to_vec()));
    let mut clauses: Vec<Vec<u8>> = Vec::new();
    for (_, mime_type) in &types {
        // preg_replace( '/\s/', '', $mime_type ): PCRE2's \s in the C locale.
        let mime_type = only(&to_php_string(mime_type), |b| {
            !matches!(b, b' ' | b'\t'..=b'\r')
        });
        let mut pattern = match mime_type.iter().position(|&b| b == b'/') {
            Some(slash) => {
                let group = only(&mime_type[..slash], group_byte);
                let mut subgroup = only(&mime_type[slash + 1..], |b| group_byte(b) || b == b'+');
                if is_empty(&PhpValue::Str(subgroup.clone())) {
                    subgroup = b"*".to_vec();
                }
                [group.as_slice(), b"/", &subgroup].concat()
            }
            None => {
                let mut pattern = only(&mime_type, group_byte);
                if !pattern.contains(&b'*') {
                    pattern.extend_from_slice(b"/*");
                }
                pattern
            }
        };
        // preg_replace( '/\*+/', '%', $mime_pattern ).
        let mut collapsed = Vec::with_capacity(pattern.len());
        let mut in_run = false;
        for b in pattern.drain(..) {
            if b != b'*' {
                collapsed.push(b);
            } else if !in_run {
                collapsed.push(b'%');
            }
            in_run = b == b'*';
        }
        let pattern = collapsed;
        if matches!(mime_type.as_slice(), b"" | b"%" | b"%/%") {
            return Vec::new();
        }
        let column: Vec<u8> = if alias {
            [table_alias, b".post_mime_type"].concat()
        } else {
            b"post_mime_type".to_vec()
        };
        let op: &[u8] = if pattern.contains(&b'%') {
            b" LIKE '"
        } else {
            b" = '"
        };
        clauses.push([column.as_slice(), op, &pattern, b"'"].concat());
    }
    if clauses.is_empty() {
        return Vec::new();
    }
    [
        b" AND (".as_slice(),
        &clauses.join(b" OR ".as_slice()),
        b") ",
    ]
    .concat()
}

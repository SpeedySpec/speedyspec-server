//! formatting.php's and functions.php's slash helpers, and PHP's multibyte length and prefix, as the writes use them.

use speedyspec_php_serialize::PhpValue;

/// PHP's `addslashes()`: a backslash before `'`, `"`, `\` and NUL (NUL becomes `\0`).
pub fn addslashes(bytes: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(bytes.len());
    for &b in bytes {
        match b {
            b'\'' | b'"' | b'\\' => {
                out.push(b'\\');
                out.push(b);
            }
            0 => out.extend_from_slice(b"\\0"),
            _ => out.push(b),
        }
    }
    out
}

/// PHP's `stripslashes()`: a backslash is removed and the byte after it kept, `\0` becomes NUL, and a trailing
/// backslash is dropped.
pub fn stripslashes(bytes: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'\\' {
            i += 1;
            if let Some(&next) = bytes.get(i) {
                out.push(if next == b'0' { 0 } else { next });
            }
        } else {
            out.push(bytes[i]);
        }
        i += 1;
    }
    out
}

/// `wp_slash( $value )` (formatting.php): an array's values slashed in turn, a string `addslashes()`ed, anything else
/// (an object included) as it is.
pub fn wp_slash(value: &PhpValue) -> PhpValue {
    match value {
        PhpValue::Array(items) => PhpValue::Array(
            items
                .iter()
                .map(|(k, v)| (k.clone(), wp_slash(v)))
                .collect(),
        ),
        PhpValue::Str(bytes) => PhpValue::Str(addslashes(bytes)),
        other => other.clone(),
    }
}

/// `wp_unslash( $value )`, `stripslashes_deep()` through `map_deep()` (formatting.php): strings in arrays and in
/// objects' properties lose their slashes; nothing else changes.
pub fn wp_unslash(value: &PhpValue) -> PhpValue {
    match value {
        PhpValue::Array(items) => PhpValue::Array(
            items
                .iter()
                .map(|(k, v)| (k.clone(), wp_unslash(v)))
                .collect(),
        ),
        PhpValue::Object { class, properties } => PhpValue::Object {
            class: class.clone(),
            properties: properties
                .iter()
                .map(|(k, v)| (k.clone(), wp_unslash(v)))
                .collect(),
        },
        PhpValue::Str(bytes) => PhpValue::Str(stripslashes(bytes)),
        other => other.clone(),
    }
}

/// `add_magic_quotes( $input_array )` (functions.php): over `(array) $input_array`, nested arrays recursed and strings
/// `addslashes()`ed; other values, objects included, are kept.
pub fn add_magic_quotes(value: &PhpValue) -> PhpValue {
    let items = match value {
        PhpValue::Array(items) => items.clone(),
        PhpValue::Object { properties, .. } => properties.clone(),
        PhpValue::Null => Vec::new(),
        other => vec![(speedyspec_php_serialize::PhpKey::Int(0), other.clone())],
    };
    PhpValue::Array(
        items
            .into_iter()
            .map(|(k, v)| {
                let v = match &v {
                    PhpValue::Array(_) => add_magic_quotes(&v),
                    PhpValue::Str(bytes) => PhpValue::Str(addslashes(bytes)),
                    _ => v,
                };
                (k, v)
            })
            .collect(),
    )
}

/// The length of a UTF-8 sequence starting with `lead` that `bytes` holds in full, or `None` for an invalid one.
fn sequence(bytes: &[u8]) -> Option<usize> {
    let len = match bytes[0] {
        0x00..=0x7f => return Some(1),
        0xc2..=0xdf => 2,
        0xe0..=0xef => 3,
        0xf0..=0xf4 => 4,
        _ => return None,
    };
    let chunk = bytes.get(..len)?;
    std::str::from_utf8(chunk).ok().map(|_| len)
}

/// PHP's `mb_strlen()` in UTF-8: each valid character counts one, and each byte of an invalid sequence one.
pub fn mb_len(bytes: &[u8]) -> usize {
    let (mut i, mut count) = (0, 0);
    while i < bytes.len() {
        i += sequence(&bytes[i..]).unwrap_or(1);
        count += 1;
    }
    count
}

/// PHP's `mb_substr( $bytes, 0, $chars )` in UTF-8, counted as [`mb_len`] counts.
pub fn mb_prefix(bytes: &[u8], chars: usize) -> &[u8] {
    let (mut i, mut count) = (0, 0);
    while i < bytes.len() && count < chars {
        i += sequence(&bytes[i..]).unwrap_or(1);
        count += 1;
    }
    &bytes[..i]
}

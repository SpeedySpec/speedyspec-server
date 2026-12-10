//! A query string's keys and values as PHP's `$_GET` reads them (`main/php_variables.c`): percent-decoding, and
//! `php_register_variable_ex`'s naming of a key.
//!
//! The route tests include this file, so the front and its tests read a query the same way.

/// `%XX` and `+` decoded, as PHP decodes a query key or value.
pub(crate) fn percent_decode(value: &str) -> Vec<u8> {
    let hex = |b: u8| (b as char).to_digit(16);
    let bytes = value.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        let escaped = bytes
            .get(i + 1..i + 3)
            .and_then(|pair| Some(hex(pair[0])? * 16 + hex(pair[1])?));
        match (bytes[i], escaped) {
            (b'+', _) => out.push(b' '),
            (b'%', Some(byte)) => {
                out.push(byte as u8);
                i += 2;
            }
            (b, _) => out.push(b),
        }
        i += 1;
    }
    out
}

/// The `$_GET` name PHP gives a decoded key, and whether the value becomes an array, as `php_register_variable_ex`
/// does it:
///
/// - the key is a C string: it ends at its first NUL;
/// - leading spaces are dropped;
/// - ` ` and `.` become `_`;
/// - a first `[` with a `]` anywhere after it makes an array, named by what precedes the `[`;
/// - a first `[` with no `]` after it becomes `_`, and so do ` `, `.` and `[` in the rest of the key.
///
/// PHP 8.5's `parse_str` agrees on each case (see the route tests).
pub(crate) fn php_key(decoded: &[u8]) -> (Vec<u8>, bool) {
    let key = decoded
        .iter()
        .position(|&b| b == 0)
        .map_or(decoded, |nul| &decoded[..nul]);
    let start = key.iter().position(|&b| b != b' ').unwrap_or(key.len());
    let key = &key[start..];
    let mut name = Vec::with_capacity(key.len());
    for (i, &b) in key.iter().enumerate() {
        match b {
            b' ' | b'.' => name.push(b'_'),
            b'[' => {
                let rest = &key[i + 1..];
                if rest.contains(&b']') {
                    return (name, true);
                }
                name.push(b'_');
                name.extend(rest.iter().map(|&c| {
                    if matches!(c, b' ' | b'.' | b'[') {
                        b'_'
                    } else {
                        c
                    }
                }));
                return (name, false);
            }
            _ => name.push(b),
        }
    }
    (name, false)
}

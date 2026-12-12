//! WordPress's `get_file_data()` header scan and `_cleanup_header_comment()`, in Rust.
//!
//! Pure functions over bytes: the plugins and themes ports pass the head of a file and the header names and get the
//! values back. Matching is byte-wise and ASCII-only, like PHP's non-`/u` PCRE.

use regex::bytes::Regex;
use std::io::Read;
use std::path::Path;

/// How much of a file `get_file_data()` reads: `8 * KB_IN_BYTES`.
pub const HEAD_BYTES: usize = 8 * 1024;

/// The first 8 KiB of a file, as `get_file_data()` pulls it in; empty on any error (PHP's `false` becomes `''`).
pub fn read_head(path: &Path) -> Vec<u8> {
    let Ok(file) = std::fs::File::open(path) else {
        return Vec::new();
    };
    let mut head = Vec::new();
    if file.take(HEAD_BYTES as u64).read_to_end(&mut head).is_err() {
        return Vec::new();
    }
    head
}

/// PHP `trim()`'s default character set: space, `\t`, `\n`, `\r`, NUL and vertical tab (not form feed).
fn php_trim(bytes: &[u8]) -> &[u8] {
    let is_trim = |b: &u8| matches!(b, b' ' | b'\t' | b'\n' | b'\r' | 0 | 0x0B);
    let start = bytes
        .iter()
        .position(|b| !is_trim(b))
        .unwrap_or(bytes.len());
    let end = bytes
        .iter()
        .rposition(|b| !is_trim(b))
        .map_or(start, |i| i + 1);
    &bytes[start..end]
}

/// `_cleanup_header_comment()` over bytes: drops everything from the first `*/` or `?>` (and the whitespace before
/// it), then trims. Byte-exact, so a value that is not UTF-8 comes back as PHP returns it.
pub fn cleanup_header_comment_bytes(value: &[u8]) -> Vec<u8> {
    let re = Regex::new(r"(?-u)\s*(?:\*/|\?>).*").expect("valid regex");
    php_trim(&re.replace_all(value, &b""[..])).to_vec()
}

/// `_cleanup_header_comment()`: drops everything from the first `*/` or `?>` (and the whitespace before it), then
/// trims.
pub fn cleanup_header_comment(value: &str) -> String {
    String::from_utf8_lossy(&cleanup_header_comment_bytes(value.as_bytes())).into_owned()
}

/// `preg_quote()` for a pattern compiled with `(?-u)`: ASCII letters, digits and `_` stay, every other byte becomes
/// `\xHH` (a byte under `(?-u)`; `\x{HH}` would be a code point), so a name that is not UTF-8 matches its own bytes.
fn quote_bytes(name: &[u8]) -> String {
    name.iter()
        .map(|&b| {
            if b.is_ascii_alphanumeric() || b == b'_' {
                (b as char).to_string()
            } else {
                format!(r"\x{b:02X}")
            }
        })
        .collect()
}

/// `get_file_data()`'s scan of the head of a file over bytes: the value of each header name in `names`, in order.
/// Each name is matched with RC2's `/^(?:[ \t]*<\?(?:php)?)?[ \t\/*#@]*NAME:(.*)$/mi` after `\r` becomes `\n`; the
/// first match wins, and an absent or falsy (`""` or exactly `"0"`) capture gives an empty value. Byte-exact.
pub fn scan_bytes(head: &[u8], names: &[&[u8]]) -> Vec<Vec<u8>> {
    let data: Vec<u8> = head
        .iter()
        .take(HEAD_BYTES)
        .map(|&b| if b == b'\r' { b'\n' } else { b })
        .collect();
    names
        .iter()
        .map(|name| {
            let pattern = format!(
                r"(?m-u)(?i)^(?:[ \t]*<\?(?:php)?)?[ \t/*#@]*{}:(.*)$",
                quote_bytes(name)
            );
            Regex::new(&pattern)
                .ok()
                .and_then(|re| re.captures(&data).map(|c| c[1].to_vec()))
                .filter(|m| !m.is_empty() && m.as_slice() != b"0")
                .map(|m| cleanup_header_comment_bytes(&m))
                .unwrap_or_default()
        })
        .collect()
}

/// `get_file_data()`'s scan of the head of a file. `headers` is (field, header name) in output order, with any
/// `extra_{context}_headers` already merged by the caller. Each header is matched with RC2's
/// `/^(?:[ \t]*<\?(?:php)?)?[ \t\/*#@]*NAME:(.*)$/mi` after `\r` becomes `\n`; the first match wins, and an absent or
/// falsy (`""` or exactly `"0"`, so `Version:0` but not `Version: 0`) capture gives `""`. Values that are not UTF-8 are returned lossily.
pub fn scan(head: &[u8], headers: &[(String, String)]) -> Vec<(String, String)> {
    let names: Vec<&[u8]> = headers.iter().map(|(_, name)| name.as_bytes()).collect();
    headers
        .iter()
        .zip(scan_bytes(head, &names))
        .map(|((field, _), value)| (field.clone(), String::from_utf8_lossy(&value).into_owned()))
        .collect()
}

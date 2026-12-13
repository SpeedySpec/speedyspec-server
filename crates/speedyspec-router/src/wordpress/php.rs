//! PHP's string functions that WordPress's routing relies on, byte for byte.

/// PHP's `urlencode`: alphanumerics and `-_.` kept, space as `+`, every other byte as `%XX` in upper case.
pub fn php_urlencode(value: &str) -> String {
    // The encoding is ASCII.
    String::from_utf8_lossy(&php_urlencode_bytes(value.as_bytes())).into_owned()
}

/// PHP's `urlencode`, over bytes (a URL-decoded capture need not be UTF-8).
pub fn php_urlencode_bytes(value: &[u8]) -> Vec<u8> {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    let mut out = Vec::with_capacity(value.len());
    for &b in value {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' => out.push(b),
            b' ' => out.push(b'+'),
            _ => {
                out.extend_from_slice(&[b'%', HEX[usize::from(b >> 4)], HEX[usize::from(b & 0xF)]])
            }
        }
    }
    out
}

/// PHP's `urldecode`: `+` as space, `%XX` decoded, a malformed escape kept as written. Invalid UTF-8 that results
/// is replaced; [`php_urldecode_bytes`] keeps the bytes, as rule matching needs.
pub fn php_urldecode(value: &str) -> String {
    String::from_utf8_lossy(&php_urldecode_bytes(value)).into_owned()
}

/// PHP's `urldecode`, as bytes.
pub fn php_urldecode_bytes(value: &str) -> Vec<u8> {
    percent_decode(value, true)
}

/// PHP's `rawurldecode`: `%XX` decoded, `+` kept, a malformed escape kept as written; invalid UTF-8 that results is
/// replaced.
pub fn php_rawurldecode(value: &str) -> String {
    String::from_utf8_lossy(&percent_decode(value, false)).into_owned()
}

fn percent_decode(value: &str, plus_is_space: bool) -> Vec<u8> {
    let bytes = value.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'+' if plus_is_space => out.push(b' '),
            b'%' if i + 2 < bytes.len()
                && (bytes[i + 1] as char).is_ascii_hexdigit()
                && (bytes[i + 2] as char).is_ascii_hexdigit() =>
            {
                let hex = |b: u8| (b as char).to_digit(16).unwrap_or(0) as u8;
                out.push(hex(bytes[i + 1]) * 16 + hex(bytes[i + 2]));
                i += 2;
            }
            b => out.push(b),
        }
        i += 1;
    }
    out
}

/// PHP's `addslashes`: a backslash before `'`, `"` and `\`, and NUL as `\0`.
pub fn php_addslashes(value: &str) -> String {
    // Only ASCII bytes are escaped, so UTF-8 stays UTF-8.
    String::from_utf8_lossy(&php_addslashes_bytes(value.as_bytes())).into_owned()
}

/// PHP's `addslashes`, over bytes.
pub fn php_addslashes_bytes(value: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(value.len());
    for &b in value {
        match b {
            b'\'' | b'"' | b'\\' => out.extend_from_slice(&[b'\\', b]),
            0 => out.extend_from_slice(b"\\0"),
            b => out.push(b),
        }
    }
    out
}

/// `preg_replace( '!^.+\?!', '', $query )`: greedy, and `.` stops at a newline, so everything through the last `?`
/// of the first line goes, unless that `?` is the first byte.
pub fn query_after_question_mark(query: &[u8]) -> &[u8] {
    let line_end = query
        .iter()
        .position(|&b| b == b'\n')
        .unwrap_or(query.len());
    match query[..line_end].iter().rposition(|&b| b == b'?') {
        Some(i) if i > 0 => &query[i + 1..],
        _ => query,
    }
}

/// `WP_MatchesMapRegex::apply()`, byte for byte: each `$matches[N]` (`N` not starting with `0`) replaced by the
/// URL-encoded capture `capture( N )`, or by nothing when there is none. Captures are looked up by index, as a PHP
/// array may have any integer key.
pub fn matches_map_bytes<'a>(
    subject: &[u8],
    capture: impl Fn(usize) -> Option<&'a [u8]>,
) -> Vec<u8> {
    const OPEN: &[u8] = b"$matches[";
    let mut out = Vec::with_capacity(subject.len());
    let mut i = 0;
    while i < subject.len() {
        if subject[i..].starts_with(OPEN) {
            let start = i + OPEN.len();
            let digits = subject[start..]
                .iter()
                .take_while(|b| b.is_ascii_digit())
                .count();
            let close = start + digits;
            if digits > 0 && subject[start] != b'0' && subject.get(close) == Some(&b']') {
                // PHP's (int) saturates; no capture array is that long.
                let index = std::str::from_utf8(&subject[start..close])
                    .ok()
                    .and_then(|d| d.parse::<usize>().ok())
                    .unwrap_or(usize::MAX);
                if let Some(value) = capture(index) {
                    out.extend_from_slice(&php_urlencode_bytes(value));
                }
                i = close + 1;
                continue;
            }
        }
        out.push(subject[i]);
        i += 1;
    }
    out
}

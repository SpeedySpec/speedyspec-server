//! A worker's CGI answer head (`Status: 204 No Content\r\nName: value\r\n…\r\n\r\n`): found, read and written back
//! with the front's header policy applied.

use speedyspec_front_wire::{ADMIT_HEADER, MEMBER_LINK_HEADER};

/// Where the head ends in `bytes`: its length (without the blank line) and where the body starts; `None` until the
/// blank line has arrived.
pub(crate) fn head_end(bytes: &[u8]) -> Option<(usize, usize)> {
    let mut line_start = 0;
    for (i, &b) in bytes.iter().enumerate() {
        if b != b'\n' {
            continue;
        }
        let line = &bytes[line_start..i];
        if line.is_empty() || line == b"\r" {
            return Some((line_start, i + 1));
        }
        line_start = i + 1;
    }
    None
}

/// The head's `Name: value` lines, in order. A line without `:` is dropped.
pub(crate) fn headers(head: &[u8]) -> Vec<(String, String)> {
    String::from_utf8_lossy(head)
        .split('\n')
        .filter_map(|line| {
            let (name, value) = line.trim_end_matches('\r').split_once(':')?;
            Some((name.trim().to_owned(), value.trim().to_owned()))
        })
        .filter(|(name, _)| !name.is_empty())
        .collect()
}

/// The answer's status: its `Status` header's code, or 200.
pub(crate) fn status(headers: &[(String, String)]) -> u16 {
    headers
        .iter()
        .find(|(name, _)| name.eq_ignore_ascii_case("Status"))
        .and_then(|(_, value)| value.get(..3)?.parse().ok())
        .unwrap_or(200)
}

/// `headers` as a head, blank line included.
pub(crate) fn write_head(headers: &[(String, String)]) -> Vec<u8> {
    let mut out = Vec::new();
    for (name, value) in headers {
        out.extend_from_slice(name.as_bytes());
        out.extend_from_slice(b": ");
        out.extend_from_slice(value.as_bytes());
        out.extend_from_slice(b"\r\n");
    }
    out.extend_from_slice(b"\r\n");
    out
}

/// Whether `name` is one of the front's own headers, which no client ever gets.
pub(crate) fn is_internal(name: &str) -> bool {
    name.eq_ignore_ascii_case(ADMIT_HEADER) || name.eq_ignore_ascii_case(MEMBER_LINK_HEADER)
}

/// Whether `name` is part of a CORS decision: an `Access-Control-*` header or `Vary`.
pub(crate) fn is_cors(name: &str) -> bool {
    const PREFIX: &str = "access-control-";
    name.eq_ignore_ascii_case("Vary")
        || (name.len() > PREFIX.len() && name[..PREFIX.len()].eq_ignore_ascii_case(PREFIX))
}

/// Whether `name` sets a cookie: `Set-Cookie`, or the obsolete `Set-Cookie2` (any case).
pub(crate) fn is_set_cookie(name: &str) -> bool {
    name.eq_ignore_ascii_case("Set-Cookie") || name.eq_ignore_ascii_case("Set-Cookie2")
}

/// The values of header `name` (any case).
pub(crate) fn values<'a>(headers: &'a [(String, String)], name: &str) -> Vec<&'a str> {
    headers
        .iter()
        .filter(|(n, _)| n.eq_ignore_ascii_case(name))
        .map(|(_, v)| v.as_str())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_head_ends_at_the_first_blank_line_in_either_line_ending() {
        assert_eq!(head_end(b"A: 1\r\nB: 2\r\n\r\nbody"), Some((12, 14)));
        assert_eq!(head_end(b"A: 1\n\nbody"), Some((5, 6)));
        assert_eq!(head_end(b"\r\nbody"), Some((0, 2)));
        assert_eq!(head_end(b"A: 1\r\nB: 2\r\n"), None);
    }

    #[test]
    fn headers_status_and_policy_names() {
        let head = headers(
            b"Status: 204 No Content\r\nX-SS-Admit: {\"a\":1}\r\nvary: Origin\r\nbroken\r\n",
        );
        assert_eq!(status(&head), 204);
        assert_eq!(values(&head, "x-ss-admit"), ["{\"a\":1}"]);
        assert_eq!(head.len(), 3);
        assert!(is_cors("Access-Control-Allow-Origin") && is_cors("VARY"));
        assert!(!is_cors("Access-Control-") && !is_cors("X-Vary"));
        assert!(is_internal("x-ss-member-link") && !is_internal("X-SS-Admin-Base"));
        assert!(
            is_set_cookie("set-cookie")
                && is_set_cookie("SET-COOKIE")
                && is_set_cookie("set-cookie2")
        );
        assert!(!is_set_cookie("X-Set-Cookie") && !is_set_cookie("Cookie"));
        assert_eq!(status(&headers(b"Content-Type: text/html")), 200);
        assert_eq!(
            write_head(&[("A".into(), "1".into())]),
            b"A: 1\r\n\r\n".to_vec()
        );
    }
}

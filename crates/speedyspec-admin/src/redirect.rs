//! Where a redirect leads in the detached admin: `wp_admin_redirect_target()` and the functions it stands on, as
//! WordPress's detached admin has them (`_wp_admin_safe_admin_path()`, `_wp_admin_remove_dot_segments()`,
//! `_wp_admin_redirect_url()`).
//!
//! PHP strings are bytes, so the algorithms work on bytes (`*_bytes`, [`redirect_target_bytes`]) and give exactly the
//! bytes WordPress gives, UTF-8 or not. The `&str` functions read a string's UTF-8 bytes: every byte the algorithms
//! split at is ASCII, so a `&str` in gives a `&str` out.

use speedyspec_admin_contracts::RedirectTarget;

/// The WordPress functions a redirect target needs, over text.
pub trait RedirectHelpers {
    /// `admin_url()`.
    fn admin_url(&self) -> String;

    /// `wp_validate_redirect( $url, '' )`: `url` when its host is allowed, otherwise `""`.
    fn validate_redirect(&self, url: &str) -> String;
}

/// The WordPress functions a redirect target needs, over PHP's byte strings (implemented over PHP by the admin's PHP
/// adapter).
pub trait ByteRedirectHelpers {
    /// `admin_url()`.
    fn admin_url(&self) -> Vec<u8>;

    /// `wp_validate_redirect( $url, '' )`: `url` when its host is allowed, otherwise empty.
    fn validate_redirect(&self, url: &[u8]) -> Vec<u8>;
}

/// A [`RedirectTarget`] in bytes: exactly one is `Some`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ByteRedirectTarget {
    pub redirect: Option<Vec<u8>>,
    pub location: Option<Vec<u8>>,
}

/// Text helpers as byte helpers. What they are given is always UTF-8 (built from UTF-8 input split at ASCII bytes).
struct TextHelpers<'a>(&'a dyn RedirectHelpers);

impl ByteRedirectHelpers for TextHelpers<'_> {
    fn admin_url(&self) -> Vec<u8> {
        self.0.admin_url().into_bytes()
    }

    fn validate_redirect(&self, url: &[u8]) -> Vec<u8> {
        self.0
            .validate_redirect(&String::from_utf8_lossy(url))
            .into_bytes()
    }
}

/// Bytes that came from UTF-8 split at ASCII bytes, as a `String`.
fn text(bytes: Vec<u8>) -> String {
    String::from_utf8(bytes).unwrap_or_else(|e| String::from_utf8_lossy(e.as_bytes()).into_owned())
}

/// `wp_admin_redirect_target( $url, $fallback )`, over text; see [`redirect_target_bytes`].
pub fn redirect_target(url: &str, fallback: &str, helpers: &dyn RedirectHelpers) -> RedirectTarget {
    let target = redirect_target_bytes(url.as_bytes(), fallback.as_bytes(), &TextHelpers(helpers));
    RedirectTarget {
        redirect: target.redirect.map(text),
        location: target.location.map(text),
    }
}

/// `wp_admin_redirect_target( $url, $fallback )`.
///
/// `url` is made absolute (relative to `admin_url()`), its dot segments resolved, and checked with
/// `wp_validate_redirect()`; one that is not allowed gives `fallback`, and a fallback that is not allowed either gives
/// `admin_url()`. A target under `admin_url()` (whatever its scheme) whose rest is a safe admin path
/// ([`safe_admin_path_bytes`]) is a `redirect` to that path; any other target is a `location`.
pub fn redirect_target_bytes(
    url: &[u8],
    fallback: &[u8],
    helpers: &dyn ByteRedirectHelpers,
) -> ByteRedirectTarget {
    let admin = helpers.admin_url();
    let mut target = Vec::new();

    for candidate in [url, fallback] {
        target = absolute_redirect_url_bytes(candidate, &admin)
            .map(|absolute| helpers.validate_redirect(&absolute))
            .unwrap_or_default();
        if !target.is_empty() {
            break;
        }
    }

    if target.is_empty() {
        target = admin.clone();
    }

    let relative_to = without_scheme(&admin);
    let bare = without_scheme(&target);
    let path = bare
        .strip_prefix(relative_to)
        .and_then(safe_admin_path_bytes);

    match path {
        Some(path) => ByteRedirectTarget {
            redirect: Some(path),
            location: None,
        },
        None => ByteRedirectTarget {
            redirect: None,
            location: Some(target),
        },
    }
}

/// The index of the first byte of `haystack` that is one of `set` (`strcspn()`), or its length.
fn cspn(haystack: &[u8], set: &[u8]) -> usize {
    haystack
        .iter()
        .position(|b| set.contains(b))
        .unwrap_or(haystack.len())
}

fn contains(haystack: &[u8], needle: &[u8]) -> bool {
    haystack.windows(needle.len()).any(|w| w == needle)
}

/// `preg_replace( '#^[a-z][a-z0-9+.-]*:#i', '', $value )`.
fn without_scheme(value: &[u8]) -> &[u8] {
    scheme_len(value).map_or(value, |len| &value[len + 1..])
}

/// The length of the scheme `value` starts with, when it starts with `[a-z][a-z0-9+.-]*:` (any case).
fn scheme_len(value: &[u8]) -> Option<usize> {
    if !value.first()?.is_ascii_alphabetic() {
        return None;
    }
    let len = value
        .iter()
        .position(|&b| !(b.is_ascii_alphanumeric() || matches!(b, b'+' | b'.' | b'-')))?;
    (value[len] == b':').then_some(len)
}

/// Whether `value` has a control character (`[\x00-\x1F\x7F]`).
fn has_control(value: &[u8]) -> bool {
    value.iter().any(|&b| b < 0x20 || b == 0x7f)
}

/// `_wp_admin_safe_admin_path( $path )`, over text; see [`safe_admin_path_bytes`].
pub fn safe_admin_path(path: &str) -> Option<String> {
    safe_admin_path_bytes(path.as_bytes()).map(text)
}

/// `_wp_admin_safe_admin_path( $path )`: the path relative to the admin with its dot segments resolved, or `None` when
/// it could leave the admin (a scheme, a leading slash, an empty segment, a backslash, a control character, or a
/// `..` above the admin). The query and fragment are kept as they are.
pub fn safe_admin_path_bytes(path: &[u8]) -> Option<Vec<u8>> {
    if has_control(path) {
        return None;
    }

    let (part, rest) = path.split_at(cspn(path, b"?#"));

    let first_segment = &part[..cspn(part, b"/")];
    if part.starts_with(b"/")
        || contains(part, b"//")
        || part.contains(&b'\\')
        || first_segment.contains(&b':')
    {
        return None;
    }

    let mut out = remove_dot_segments_bytes(part, true)?;
    out.extend_from_slice(rest);
    Some(out)
}

/// `_wp_admin_dot_segment( $segment )`: `.` and `%2e` (any case) read as `.`, so `.`, `%2e` give `"."` and `..`,
/// `.%2e`, `%2e.`, `%2e%2e` give `".."`.
fn dot_segment(segment: &[u8]) -> Option<&'static str> {
    // `str_ireplace( '%2e', '.', $segment )`, left to right.
    let mut decoded = Vec::with_capacity(segment.len());
    let mut i = 0;
    while i < segment.len() {
        if segment[i..].len() >= 3 && segment[i..i + 3].eq_ignore_ascii_case(b"%2e") {
            decoded.push(b'.');
            i += 3;
        } else {
            decoded.push(segment[i]);
            i += 1;
        }
    }
    match decoded.as_slice() {
        b"." => Some("."),
        b".." => Some(".."),
        _ => None,
    }
}

/// `_wp_admin_remove_dot_segments( $path, $strict )`, over text; see [`remove_dot_segments_bytes`].
pub fn remove_dot_segments(path: &str, strict: bool) -> Option<String> {
    remove_dot_segments_bytes(path.as_bytes(), strict).map(text)
}

/// `_wp_admin_remove_dot_segments( $path, $strict )`: resolves `.` and `..` segments as RFC 3986 removes them, with
/// the percent-encoded dot segments browsers read as such. A leading slash is kept. A `..` above the start gives `None`
/// when `strict`, and otherwise stays at the start.
pub fn remove_dot_segments_bytes(path: &[u8], strict: bool) -> Option<Vec<u8>> {
    let root: &[u8] = if path.starts_with(b"/") { b"/" } else { b"" };
    let segments: Vec<&[u8]> = path[root.len()..].split(|&b| b == b'/').collect();
    let mut kept: Vec<&[u8]> = Vec::new();

    for segment in &segments {
        match dot_segment(segment) {
            Some(".") => {}
            Some(_) => {
                if kept.is_empty() {
                    if strict {
                        return None;
                    }
                } else {
                    kept.pop();
                }
            }
            None => kept.push(segment),
        }
    }

    // As `a/b/..`: the path ends with a slash.
    if segments
        .last()
        .is_some_and(|last| dot_segment(last).is_some())
    {
        kept.push(b"");
    }

    let mut out = root.to_vec();
    out.extend_from_slice(&kept.join(&b'/'));
    Some(out)
}

/// What PHP's `parse_url()` reads from a URL's authority: its host and port, or `None` where `parse_url()` fails (no
/// host, a port that is not a number up to 65535 or is longer than five bytes).
struct Authority<'a> {
    host: &'a [u8],
    port: Option<u16>,
}

/// `parse_url()`'s reading of `authority` (the bytes after `//` up to the first `/`, `?` or `#`).
fn parse_authority(authority: &[u8]) -> Option<Authority<'_>> {
    let host_and_port = match authority.iter().rposition(|&b| b == b'@') {
        Some(at) => &authority[at + 1..],
        None => authority,
    };
    let bracketed = host_and_port.starts_with(b"[") && host_and_port.ends_with(b"]");
    let colon = if bracketed {
        None
    } else {
        host_and_port.iter().rposition(|&b| b == b':')
    };
    let (host, port) = match colon {
        Some(colon) => {
            let digits = &host_and_port[colon + 1..];
            if digits.len() > 5 {
                return None;
            }
            let port = if digits.is_empty() {
                None
            } else {
                Some(strtol_port(digits)?)
            };
            (&host_and_port[..colon], port)
        }
        None => (host_and_port, None),
    };
    if host.is_empty() {
        return None;
    }
    Some(Authority { host, port })
}

/// `strtol( $digits, &end, 10 )` as `parse_url()` checks a port: leading whitespace and a sign allowed, at least one
/// digit, a value from 0 to 65535; anything after the digits is ignored.
fn strtol_port(digits: &[u8]) -> Option<u16> {
    let start = digits
        .iter()
        .position(|b| !matches!(b, b' ' | b'\t' | b'\n' | 0x0b | 0x0c | b'\r'))
        .unwrap_or(digits.len());
    let text = &digits[start..];
    let (negative, text) = match text.first() {
        Some(b'-') => (true, &text[1..]),
        Some(b'+') => (false, &text[1..]),
        _ => (false, text),
    };
    let end = text
        .iter()
        .position(|b| !b.is_ascii_digit())
        .unwrap_or(text.len());
    if end == 0 {
        return None;
    }
    let value = text[..end]
        .iter()
        .fold(0i64, |n, &d| n * 10 + i64::from(d - b'0'));
    let value = if negative { -value } else { value };
    u16::try_from(value).ok()
}

/// The scheme, host and port `wp_parse_url()` reads from `base`, an absolute `scheme://host[:port]/…` URL; empty
/// (with no port) for anything else.
fn base_parts(base: &[u8]) -> (&[u8], &[u8], Option<u16>) {
    let parsed = scheme_len(base).and_then(|len| {
        let rest = base[len + 1..].strip_prefix(b"//")?;
        let authority = parse_authority(&rest[..cspn(rest, b"/?#")])?;
        Some((&base[..len], authority.host, authority.port))
    });
    parsed.unwrap_or((b"", b"", None))
}

/// `_wp_admin_redirect_url( $url, $base )`, over text; see [`absolute_redirect_url_bytes`].
pub fn absolute_redirect_url(url: &str, base: &str) -> Option<String> {
    absolute_redirect_url_bytes(url.as_bytes(), base.as_bytes()).map(text)
}

/// `_wp_admin_redirect_url( $url, $base )`: `url` made absolute (protocol-relative, root-relative and relative URLs
/// against `base`, an absolute URL ending with a slash) with its dot segments resolved, or `None` when it is empty, has
/// a backslash or a control character, or names no `http(s)` host.
pub fn absolute_redirect_url_bytes(url: &[u8], base: &[u8]) -> Option<Vec<u8>> {
    // `trim()`: " \t\n\r\0\x0B".
    let trimmed = |b: &u8| matches!(b, b' ' | b'\t' | b'\n' | b'\r' | 0 | 0x0b);
    let start = url.iter().position(|b| !trimmed(b)).unwrap_or(url.len());
    let end = url
        .iter()
        .rposition(|b| !trimmed(b))
        .map_or(start, |i| i + 1);
    let url = &url[start..end];

    if url.is_empty() || url.contains(&b'\\') || has_control(url) {
        return None;
    }

    let (scheme, host, port) = base_parts(base);

    let url: Vec<u8> = if url.starts_with(b"//") {
        [scheme, b":", url].concat()
    } else if url.starts_with(b"/") {
        let port = match port {
            Some(port) if port != 0 => format!(":{port}").into_bytes(),
            _ => Vec::new(),
        };
        [scheme, b"://", host, &port, url].concat()
    } else if scheme_len(url).is_none() {
        [base, url].concat()
    } else {
        url.to_vec()
    };

    // `#^(https?://[^/?\#]+)([^?\#]*)(.*)$#is`, and a host `wp_parse_url()` reads.
    let after_scheme = if url.len() >= 8 && url[..8].eq_ignore_ascii_case(b"https://") {
        8
    } else if url.len() >= 7 && url[..7].eq_ignore_ascii_case(b"http://") {
        7
    } else {
        return None;
    };
    let authority_end = cspn(&url[after_scheme..], b"/?#");
    if authority_end == 0 {
        return None;
    }
    parse_authority(&url[after_scheme..after_scheme + authority_end])?;

    let origin_end = after_scheme + authority_end;
    let path_end = origin_end + cspn(&url[origin_end..], b"?#");
    let path = remove_dot_segments_bytes(&url[origin_end..path_end], false)?;

    Some([&url[..origin_end], &path, &url[path_end..]].concat())
}

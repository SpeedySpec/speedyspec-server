//! Where a redirect leads in the detached admin: `wp_admin_redirect_target()` and the functions it stands on, as
//! WordPress's detached admin has them (`_wp_admin_safe_admin_path()`, `_wp_admin_remove_dot_segments()`,
//! `_wp_admin_redirect_url()`).
//!
//! Strings are read byte by byte as PHP reads them: every character these functions look at is ASCII.

use speedyspec_admin_contracts::RedirectTarget;

/// The WordPress functions a redirect target needs, implemented over PHP by the admin's PHP adapter.
pub trait RedirectHelpers {
    /// `admin_url()`.
    fn admin_url(&self) -> String;

    /// `wp_validate_redirect( $url, '' )`: `url` when its host is allowed, otherwise `""`.
    fn validate_redirect(&self, url: &str) -> String;
}

/// `wp_admin_redirect_target( $url, $fallback )`.
///
/// `url` is made absolute (relative to `admin_url()`), its dot segments resolved, and checked with
/// `wp_validate_redirect()`; one that is not allowed gives `fallback`, and a fallback that is not allowed either gives
/// `admin_url()`. A target under `admin_url()` (whatever its scheme) whose rest is a [`safe_admin_path`] is a
/// `redirect` to that path; any other target is a `location`.
pub fn redirect_target(url: &str, fallback: &str, helpers: &dyn RedirectHelpers) -> RedirectTarget {
    let admin = helpers.admin_url();
    let mut target = String::new();

    for candidate in [url, fallback] {
        target = absolute_redirect_url(candidate, &admin)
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
    let path = bare.strip_prefix(relative_to).and_then(safe_admin_path);

    match path {
        Some(path) => RedirectTarget {
            redirect: Some(path),
            location: None,
        },
        None => RedirectTarget {
            redirect: None,
            location: Some(target),
        },
    }
}

/// `preg_replace( '#^[a-z][a-z0-9+.-]*:#i', '', $value )`.
fn without_scheme(value: &str) -> &str {
    scheme_len(value).map_or(value, |len| &value[len + 1..])
}

/// The length of the scheme `value` starts with, when it starts with `[a-z][a-z0-9+.-]*:` (any case).
fn scheme_len(value: &str) -> Option<usize> {
    let bytes = value.as_bytes();
    if !bytes.first()?.is_ascii_alphabetic() {
        return None;
    }
    let len = bytes
        .iter()
        .position(|&b| !(b.is_ascii_alphanumeric() || matches!(b, b'+' | b'.' | b'-')))?;
    (bytes[len] == b':').then_some(len)
}

/// Whether `value` has a control character (`[\x00-\x1F\x7F]`).
fn has_control(value: &str) -> bool {
    value.bytes().any(|b| b < 0x20 || b == 0x7f)
}

/// `_wp_admin_safe_admin_path( $path )`: the path relative to the admin with its dot segments resolved, or `None` when
/// it could leave the admin (a scheme, a leading slash, an empty segment, a backslash, a control character, or a
/// `..` above the admin). The query and fragment are kept as they are.
pub fn safe_admin_path(path: &str) -> Option<String> {
    if has_control(path) {
        return None;
    }

    let split = path.find(['?', '#']).unwrap_or(path.len());
    let (part, rest) = path.split_at(split);

    let first_segment = part.split('/').next().unwrap_or("");
    if part.starts_with('/')
        || part.contains("//")
        || part.contains('\\')
        || first_segment.contains(':')
    {
        return None;
    }

    remove_dot_segments(part, true).map(|part| part + rest)
}

/// `_wp_admin_dot_segment( $segment )`: `.` and `%2e` (any case) read as `.`, so `.`, `%2e` give `"."` and `..`,
/// `.%2e`, `%2e.`, `%2e%2e` give `".."`.
fn dot_segment(segment: &str) -> Option<&'static str> {
    // `str_ireplace( '%2e', '.', $segment )`; lowercasing first changes no `.`-only result.
    match segment.to_ascii_lowercase().replace("%2e", ".").as_str() {
        "." => Some("."),
        ".." => Some(".."),
        _ => None,
    }
}

/// `_wp_admin_remove_dot_segments( $path, $strict )`: resolves `.` and `..` segments as RFC 3986 removes them, with
/// the percent-encoded dot segments browsers read as such. A leading slash is kept. A `..` above the start gives `None`
/// when `strict`, and otherwise stays at the start.
pub fn remove_dot_segments(path: &str, strict: bool) -> Option<String> {
    let root = if path.starts_with('/') { "/" } else { "" };
    let segments: Vec<&str> = path[root.len()..].split('/').collect();
    let mut kept: Vec<&str> = Vec::new();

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
        kept.push("");
    }

    Some(format!("{root}{}", kept.join("/")))
}

/// What PHP's `parse_url()` reads from an `http(s)`-style URL's authority: its host and port, or `None` where
/// `parse_url()` fails (no host, a port that is not a number up to 65535 or is longer than five characters).
struct Authority<'a> {
    host: &'a str,
    port: Option<u16>,
}

/// `parse_url()`'s reading of `authority` (the text after `//` up to the first `/`, `?` or `#`).
fn parse_authority(authority: &str) -> Option<Authority<'_>> {
    let host_and_port = authority.rsplit_once('@').map_or(authority, |(_, h)| h);
    let bracketed = host_and_port.starts_with('[') && host_and_port.ends_with(']');
    let colon = if bracketed {
        None
    } else {
        host_and_port.rfind(':')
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
fn strtol_port(digits: &str) -> Option<u16> {
    let text = digits.trim_start_matches([' ', '\t', '\n', '\x0b', '\x0c', '\r']);
    let (negative, text) = match text.as_bytes().first() {
        Some(b'-') => (true, &text[1..]),
        Some(b'+') => (false, &text[1..]),
        _ => (false, text),
    };
    let end = text
        .bytes()
        .position(|b| !b.is_ascii_digit())
        .unwrap_or(text.len());
    if end == 0 {
        return None;
    }
    let value: i64 = text[..end].parse().ok()?;
    let value = if negative { -value } else { value };
    u16::try_from(value).ok()
}

/// The scheme, host and port `wp_parse_url()` reads from `base`, an absolute `scheme://host[:port]/…` URL; empty
/// (with no port) for anything else.
fn base_parts(base: &str) -> (&str, &str, Option<u16>) {
    let parsed = scheme_len(base).and_then(|len| {
        let rest = base[len + 1..].strip_prefix("//")?;
        let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
        let authority = parse_authority(&rest[..end])?;
        Some((&base[..len], authority.host, authority.port))
    });
    parsed.unwrap_or(("", "", None))
}

/// `_wp_admin_redirect_url( $url, $base )`: `url` made absolute (protocol-relative, root-relative and relative URLs
/// against `base`, an absolute URL ending with a slash) with its dot segments resolved, or `None` when it is empty, has
/// a backslash or a control character, or names no `http(s)` host.
pub fn absolute_redirect_url(url: &str, base: &str) -> Option<String> {
    let url = url.trim_matches([' ', '\t', '\n', '\r', '\0', '\x0b']);

    if url.is_empty() || url.contains('\\') || has_control(url) {
        return None;
    }

    let (scheme, host, port) = base_parts(base);

    let url = if url.starts_with("//") {
        format!("{scheme}:{url}")
    } else if url.starts_with('/') {
        let port = match port {
            Some(port) if port != 0 => format!(":{port}"),
            _ => String::new(),
        };
        format!("{scheme}://{host}{port}{url}")
    } else if scheme_len(url).is_none() {
        format!("{base}{url}")
    } else {
        url.to_owned()
    };

    // `#^(https?://[^/?\#]+)([^?\#]*)(.*)$#is`, and a host `wp_parse_url()` reads.
    let lower = url.get(..8).unwrap_or(&url).to_ascii_lowercase();
    let after_scheme = if lower.starts_with("https://") {
        8
    } else if lower.starts_with("http://") {
        7
    } else {
        return None;
    };
    let rest = &url[after_scheme..];
    let authority_end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    if authority_end == 0 {
        return None;
    }
    parse_authority(&rest[..authority_end])?;

    let origin_end = after_scheme + authority_end;
    let path_end = url[origin_end..]
        .find(['?', '#'])
        .map_or(url.len(), |i| origin_end + i);
    let path = remove_dot_segments(&url[origin_end..path_end], false)?;

    Some(format!("{}{path}{}", &url[..origin_end], &url[path_end..]))
}

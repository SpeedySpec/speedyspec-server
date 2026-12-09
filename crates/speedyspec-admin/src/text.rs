//! The text the detached admin's routes answer with: markup cut to the inline subset the admin site shows
//! (`_wp_admin_inline_markup()`), markup made text (`_wp_admin_list_table_text()`), a referer made a URL
//! (`_wp_admin_rest_referer()`), a classic function's error made a route's (`_wp_admin_rest_text_error()`) and a
//! write that failed below its route ([`write_failed`], `_wp_admin_rest_write()`'s `catch ( Throwable )`).
//!
//! The algorithms are Rust; the WordPress functions they stand on (`wp_kses()`, `wp_strip_all_tags()`,
//! `html_entity_decode()`, `admin_url()`, `wp_validate_redirect()`) are the [`TextHelpers`] port, which the admin's
//! PHP adapter implements.
//!
//! Pattern: Ports and Adapters ([`TextHelpers`] is the port).

use std::sync::LazyLock;

use regex::Regex;
use speedyspec_admin_contracts::AdminError;

/// The WordPress functions the text helpers stand on.
pub trait TextHelpers {
    /// `wp_kses( $html, $inline )`, `$inline` being `a` with `href`, `code`, `strong` and `em`.
    fn kses_inline(&self, html: &str) -> String;
    /// `wp_strip_all_tags( $s )`.
    fn strip_all_tags(&self, s: &str) -> String;
    /// `html_entity_decode( $s, ENT_QUOTES | ENT_HTML5, 'UTF-8' )`.
    fn entity_decode(&self, s: &str) -> String;
    /// `admin_url( $path )`.
    fn admin_url(&self, path: &str) -> String;
    /// `wp_validate_redirect( $url, $fallback )`.
    fn validate_redirect(&self, url: &str, fallback: &str) -> String;
}

/// `_wp_admin_inline_markup( $html )`: the markup cut to links with their `href`, `code`, `strong` and `em`, the text
/// of everything else kept. `None` (PHP's `null`) is `""`.
pub fn inline_markup(h: &dyn TextHelpers, html: Option<&str>) -> String {
    match html {
        Some(html) => h.kses_inline(html),
        None => String::new(),
    }
}

/// `_wp_admin_list_table_text( $html )`: the markup's text, its tags stripped, then its entities decoded.
pub fn list_table_text(h: &dyn TextHelpers, html: &str) -> String {
    h.entity_decode(&h.strip_all_tags(html))
}

/// `scheme://authority` at the start of a URL, the rest after it.
static ORIGIN: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)^([a-z][a-z0-9+.-]*://[^/?#]+).*$").expect("the origin pattern compiles")
});

/// A URL with a scheme, or protocol-relative (`//host`).
static ABSOLUTE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)^([a-z][a-z0-9+.-]*:)?//").expect("the absolute pattern compiles")
});

/// `_wp_admin_rest_referer( $referer, $fallback )`: the referer a route returns to, made a URL as `wp_get_referer()`
/// gives the classic screen one. A path of the site (`/wp-admin/users.php`) is made a URL of the admin's origin, a
/// path relative to the admin a URL of the admin; then `wp_validate_redirect()` decides. Empty, or refused (another
/// host), it is `fallback`.
pub fn rest_referer(h: &dyn TextHelpers, referer: &str, fallback: &str) -> String {
    if referer.is_empty() {
        return fallback.to_owned();
    }
    let referer = if referer.starts_with('/') && !referer.starts_with("//") {
        // preg_replace(): without a match, the whole `admin_url()` is the "origin", as in PHP.
        let origin = ORIGIN.replace(&h.admin_url(""), "$1").into_owned();
        format!("{origin}{referer}")
    } else if !ABSOLUTE.is_match(referer) {
        h.admin_url(referer)
    } else {
        referer.to_owned()
    };
    h.validate_redirect(&referer, fallback)
}

/// `_wp_admin_rest_text_error( $error )`: a classic function's error as a route answers it, its message made text
/// ([`list_table_text`]) and its status, 400 when it has none.
pub fn rest_text_error(
    h: &dyn TextHelpers,
    code: &str,
    message: &str,
    status: Option<u16>,
) -> AdminError {
    AdminError::Handler {
        code: code.to_owned(),
        message: list_table_text(h, message),
        status: status.unwrap_or(400),
    }
}

/// The message of [`write_failed`], untranslated: pass it through `__()` (`ShellHelpers::translate`).
pub const WRITE_FAILED_MESSAGE: &str =
    "An error has occurred. Please reload the page and try again.";

/// `{prefix}_write_failed`, 500: what `_wp_admin_rest_write()` answers when the write throws. Inside
/// `WriteScope::run`, an area handler answers every port infrastructure error with it (any `UserError`, a privacy
/// `PortError`, a `ContainerError`), as the reference's `catch ( Throwable )` does; `message` is
/// [`WRITE_FAILED_MESSAGE`] translated.
pub fn write_failed(prefix: &str, message: &str) -> AdminError {
    AdminError::Handler {
        code: format!("{prefix}_write_failed"),
        message: message.to_owned(),
        status: 500,
    }
}

/// PHP's `urlencode( $text )`: letters, digits, `-`, `_` and `.` kept, a space as `+`, every other byte as `%XX`
/// (upper-case hex).
pub fn urlencode(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for byte in text.bytes() {
        match byte {
            b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'-' | b'_' | b'.' => out.push(byte as char),
            b' ' => out.push('+'),
            _ => out.push_str(&format!("%{byte:02X}")),
        }
    }
    out
}

/// PHP's `rawurlencode( $text )` (RFC 3986): letters, digits, `-`, `_`, `.` and `~` kept, every other byte as `%XX`
/// (upper-case hex), a space included.
pub fn rawurlencode(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for byte in text.bytes() {
        match byte {
            b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(byte as char)
            }
            _ => out.push_str(&format!("%{byte:02X}")),
        }
    }
    out
}

/// PHP's `sprintf()` for `%s`, `%d`, `%n$s`, `%n$d` and `%%`, its arguments given as text (an integer already
/// formatted).
pub fn sprintf(format: &str, args: &[&str]) -> String {
    let mut out = String::with_capacity(format.len());
    let mut next = 0;
    let mut chars = format.chars().peekable();
    while let Some(c) = chars.next() {
        if c != '%' {
            out.push(c);
            continue;
        }
        if chars.peek() == Some(&'%') {
            chars.next();
            out.push('%');
            continue;
        }
        let mut digits = String::new();
        while let Some(d) = chars.peek().filter(|d| d.is_ascii_digit()) {
            digits.push(*d);
            chars.next();
        }
        let index = if !digits.is_empty() && chars.peek() == Some(&'$') {
            chars.next();
            digits.parse::<usize>().unwrap_or(1).saturating_sub(1)
        } else {
            let i = next;
            next += 1;
            i
        };
        if matches!(chars.peek(), Some('s' | 'd')) {
            chars.next();
        }
        out.push_str(args.get(index).copied().unwrap_or_default());
    }
    out
}

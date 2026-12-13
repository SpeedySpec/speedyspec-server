//! WordPress's `add_query_arg()` (`wp-includes/functions.php`), in Rust.
//!
//! `add_query_arg()` does not append: it parses the address's query (`wp_parse_str()`), url-encodes the values it
//! found again (`urlencode_deep()`), sets the new argument (in place when the key is there), and builds the query
//! back (`build_query()`). Then it drops the `=` of every empty value (`preg_replace( '#=(&|$)#', '$1', … )`), so an
//! address ending in `&s=` comes back as `&s&…`. The admin's error locations follow it to the byte.

use crate::value::urlencode_bytes;

/// `add_query_arg( $key, $value, $url )`.
///
/// What WordPress does, in its order:
///
/// 1. The fragment (from the first `#`) is set aside, and an `http://` or `https://` prefix (any case).
/// 2. The query is what follows the first `?`. Without a `?`, an address with a prefix or with no `=` is all base;
///    one with an `=` (and no prefix) is all query.
/// 3. The query is read as `parse_str()` reads it: split on `&`, empty pieces skipped, each name and value
///    url-decoded (`+` as a space), the name's leading spaces dropped and its other spaces and dots made `_`, a
///    repeated name keeping its first place and its last value.
/// 4. Each value found is url-encoded again (`urlencode()`); the names are not.
/// 5. `key` is set to `value` as given (neither is encoded), in place when the query has it, else last.
/// 6. The pairs are joined `name=value` with `&`, `?` trimmed from both ends, and the `=` before a `&` or the end
///    dropped.
/// 7. The address is put back together, a trailing `?` trimmed, and `?#` made `#`.
///
/// A name with `[` makes an array in PHP. The admin's addresses have none, so such a name is kept as one name.
///
/// @param url
///     The address.
/// @param key
///     The argument's name.
/// @param value
///     The argument's value, already encoded as the caller wants it.
/// @return
///     The address with the argument.
pub(crate) fn add_query_arg(url: &str, key: &str, value: &str) -> String {
    let (uri, fragment) = match url.find('#') {
        Some(at) => (&url[..at], &url[at..]),
        None => (url, ""),
    };
    let (protocol, uri) = split_protocol(uri);
    let (base, query) = match uri.split_once('?') {
        Some((base, query)) => (format!("{base}?"), query),
        None if !protocol.is_empty() || !uri.contains('=') => (format!("{uri}?"), ""),
        None => (String::new(), uri),
    };
    let mut pairs: Vec<(String, String)> = parse_str(query)
        .into_iter()
        .map(|(name, found)| {
            (
                String::from_utf8_lossy(&name).into_owned(),
                urlencode_bytes(&found),
            )
        })
        .collect();
    match pairs.iter_mut().find(|(name, _)| name == key) {
        Some((_, found)) => *found = value.to_owned(),
        None => pairs.push((key.to_owned(), value.to_owned())),
    }
    let built = pairs
        .iter()
        .map(|(name, found)| format!("{name}={found}"))
        .collect::<Vec<_>>()
        .join("&");
    let built = drop_empty_equals(built.trim_matches('?'));
    let whole = format!("{protocol}{base}{built}{fragment}");
    whole.trim_end_matches('?').replace("?#", "#")
}

/// The `http://` or `https://` prefix (matched without regard to case) and the rest.
fn split_protocol(uri: &str) -> (&str, &str) {
    for prefix in ["http://", "https://"] {
        if uri
            .get(..prefix.len())
            .is_some_and(|head| head.eq_ignore_ascii_case(prefix))
        {
            return uri.split_at(prefix.len());
        }
    }
    ("", uri)
}

/// `parse_str()` over a flat query: the names and values, url-decoded, in first-seen order with the last value.
fn parse_str(query: &str) -> Vec<(Vec<u8>, Vec<u8>)> {
    let mut pairs: Vec<(Vec<u8>, Vec<u8>)> = Vec::new();
    for token in query.split('&').filter(|token| !token.is_empty()) {
        let (name, value) = match token.split_once('=') {
            Some((name, value)) => (name, urldecode(value)),
            None => (token, Vec::new()),
        };
        let name = variable_name(&urldecode(name));
        if name.is_empty() {
            continue;
        }
        match pairs.iter_mut().find(|(seen, _)| *seen == name) {
            Some((_, found)) => *found = value,
            None => pairs.push((name, value)),
        }
    }
    pairs
}

/// `php_register_variable_ex()`'s name: leading spaces dropped, then every space and `.` made `_`.
fn variable_name(name: &[u8]) -> Vec<u8> {
    let start = name.iter().position(|&b| b != b' ').unwrap_or(name.len());
    name[start..]
        .iter()
        .map(|&b| if b == b' ' || b == b'.' { b'_' } else { b })
        .collect()
}

/// PHP's `urldecode()`: `+` as a space, `%XX` as its byte, anything else kept.
fn urldecode(text: &str) -> Vec<u8> {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut at = 0;
    while at < bytes.len() {
        let pair = bytes
            .get(at + 1..at + 3)
            .and_then(|pair| Some(hex(pair[0])? * 16 + hex(pair[1])?));
        match (bytes[at], pair) {
            (b'+', _) => out.push(b' '),
            (b'%', Some(byte)) => {
                out.push(byte);
                at += 2;
            }
            (byte, _) => out.push(byte),
        }
        at += 1;
    }
    out
}

/// A hexadecimal digit's value.
fn hex(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

/// `preg_replace( '#=(&|$)#', '$1', $query )`.
fn drop_empty_equals(query: &str) -> String {
    let mut out = String::with_capacity(query.len());
    let mut chars = query.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '=' && matches!(chars.peek(), None | Some('&')) {
            continue;
        }
        out.push(c);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn appends_to_an_address_without_a_query() {
        assert_eq!(add_query_arg("a.php", "k", "v"), "a.php?k=v");
        assert_eq!(add_query_arg("", "s", "36"), "?s=36");
        assert_eq!(
            add_query_arg("https://site.test/wp-admin/", "k", "v"),
            "https://site.test/wp-admin/?k=v"
        );
    }

    #[test]
    fn keeps_the_fragment_last() {
        assert_eq!(add_query_arg("a.php?x=1#f", "k", "v"), "a.php?x=1&k=v#f");
        assert_eq!(add_query_arg("a.php#f", "k", "v"), "a.php?k=v#f");
    }

    #[test]
    fn drops_the_equals_of_an_empty_value() {
        assert_eq!(
            add_query_arg(
                "https://site.test/wp-admin/plugins.php?error=true&plugin=a%2Fa.php&plugin_status=all&paged=1&s=",
                "_error_nonce",
                "0123456789"
            ),
            "https://site.test/wp-admin/plugins.php?error=true&plugin=a%2Fa.php&plugin_status=all&paged=1&s&_error_nonce=0123456789"
        );
        assert_eq!(add_query_arg("a.php?x=1", "k", ""), "a.php?x=1&k");
    }

    #[test]
    fn encodes_found_values_again_but_not_the_new_one() {
        assert_eq!(
            add_query_arg("a.php?q=a+b%7E", "k", "a/b"),
            "a.php?q=a+b%7E&k=a/b"
        );
        assert_eq!(add_query_arg("a.php?p=x/y", "k", "v"), "a.php?p=x%2Fy&k=v");
    }

    #[test]
    fn sets_a_present_key_in_place() {
        assert_eq!(add_query_arg("a.php?k=1&x=2", "k", "3"), "a.php?k=3&x=2");
        assert_eq!(
            add_query_arg("a.php?k=1&x=2&k=4", "y", "5"),
            "a.php?k=4&x=2&y=5"
        );
    }

    #[test]
    fn reads_names_as_parse_str_does() {
        assert_eq!(
            add_query_arg("a.php?a.b=1& c d=2", "k", "v"),
            "a.php?a_b=1&c_d=2&k=v"
        );
        assert_eq!(add_query_arg("a.php?&&x=1&", "k", "v"), "a.php?x=1&k=v");
    }

    #[test]
    fn a_bare_query_is_all_query() {
        assert_eq!(add_query_arg("x=1", "k", "v"), "x=1&k=v");
        assert_eq!(
            add_query_arg("HTTP://site.test/a=b", "k", "v"),
            "HTTP://site.test/a=b?k=v"
        );
    }
}

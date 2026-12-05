//! `WP_Admin_Page_Registry`'s path matching: `match_path()` (the file equal and every registered query pair, as
//! `parse_str()` reads it, in the request; the most pairs win, the first registered on a tie), and what `get_page()`
//! checks around it.

/// `parse_str()` for what the registry compares: each key (decoded, `.` and space in it as `_`) with its decoded
/// value, or `None` for an array key (`a[]=1`), which is never a string. A later key replaces an earlier one, in
/// the earlier one's place.
pub fn parse_query(query: &str) -> Vec<(String, Option<String>)> {
    let mut pairs: Vec<(String, Option<String>)> = Vec::new();
    for segment in query.split('&').filter(|s| !s.is_empty()) {
        let (key, value) = segment.split_once('=').unwrap_or((segment, ""));
        let key = url_decode(key);
        let key = key.trim_start_matches(' ');
        let (base, array) = match key.find('[') {
            Some(i) if key[i..].contains(']') => (&key[..i], true),
            _ => (key, false),
        };
        if base.is_empty() {
            continue;
        }
        let base: String = base
            .chars()
            .map(|c| if c == '.' || c == ' ' { '_' } else { c })
            .collect();
        let value = (!array).then(|| url_decode(value));
        match pairs.iter_mut().find(|(k, _)| *k == base) {
            // `a[]=1&a[]=2` stays an array; a later plain value replaces the earlier one.
            Some((_, existing)) => {
                if !(array && existing.is_none()) {
                    *existing = value;
                }
            }
            None => pairs.push((base, value)),
        }
    }
    pairs
}

/// `urldecode()`: `+` is a space and `%XX` a byte; the result is read as UTF-8, lossily.
fn url_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'+' => out.push(b' '),
            b'%' if i + 2 < bytes.len() => {
                let hex = |b: u8| (b as char).to_digit(16);
                match (hex(bytes[i + 1]), hex(bytes[i + 2])) {
                    (Some(high), Some(low)) => {
                        out.push((high * 16 + low) as u8);
                        i += 3;
                        continue;
                    }
                    _ => out.push(b'%'),
                }
            }
            b => out.push(b),
        }
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// The path's file and query (`explode( '?', $path, 2 )`).
fn split(path: &str) -> (&str, &str) {
    path.split_once('?').unwrap_or((path, ""))
}

/// The number of query pairs of a path (`count_query_pairs()`).
pub(crate) fn count_pairs(path: &str) -> usize {
    parse_query(split(path).1).len()
}

/// Whether a path has a `page` query argument (`has_plugin_page_query()`).
fn has_page_query(path: &str) -> bool {
    parse_query(split(path).1).iter().any(|(k, _)| k == "page")
}

/// Whether `candidate`, a registered path, matches the requested path; with how many pairs.
fn matches(candidate: &str, path: &str) -> Option<usize> {
    let (file, query) = split(path);
    let (registered_file, registered_query) = split(candidate);
    if registered_file != file {
        return None;
    }
    let request = parse_query(query);
    let pairs = parse_query(registered_query);
    let all = pairs.iter().all(|(key, value)| {
        let found = request.iter().find(|(k, _)| k == key);
        matches!((found, value), (Some((_, Some(have))), Some(want)) if have == want)
    });
    all.then_some(pairs.len())
}

/// `match_path()`: the registered path that matches `path` best, of `registered` in registration order.
pub(crate) fn match_path<'a>(
    registered: impl IntoIterator<Item = &'a str>,
    path: &str,
) -> Option<&'a str> {
    let mut best: Option<(&str, usize)> = None;
    for candidate in registered {
        if let Some(count) = matches(candidate, path)
            && best.is_none_or(|(_, best_count)| count > best_count)
        {
            best = Some((candidate, count));
        }
    }
    best.map(|(path, _)| path)
}

/// Whether a request has a `page` argument the winning registration does not (`has_plugin_page_query()`).
pub(crate) fn plugin_page_unmatched(path: &str, registered: &str) -> bool {
    has_page_query(path) && !has_page_query(registered)
}

/// `has_legacy_query()`: one of the page's legacy query arguments is in the request, with its value when one is
/// required.
pub(crate) fn has_legacy_query(legacy: &[(String, Option<String>)], path: &str) -> bool {
    let request = parse_query(split(path).1);
    legacy.iter().any(|(key, want)| {
        request.iter().any(|(k, have)| {
            k == key
                && match want {
                    None => true,
                    Some(want) => have.as_deref() == Some(want.as_str()),
                }
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_as_parse_str() {
        assert_eq!(
            parse_query("a=1&b.c=x+y&d[]=2&e=%41&a=3"),
            vec![
                ("a".into(), Some("3".into())),
                ("b_c".into(), Some("x y".into())),
                ("d".into(), None),
                ("e".into(), Some("A".into())),
            ]
        );
    }

    #[test]
    fn best_match_has_most_pairs_in_any_order_or_encoding() {
        let registered = [
            "edit.php",
            "edit.php?post_type=page",
            "upload.php",
            "a.php?y=2&x=b%20c",
        ];
        assert_eq!(
            match_path(registered, "edit.php?post_type=page&paged=2"),
            Some("edit.php?post_type=page")
        );
        assert_eq!(
            match_path(registered, "edit.php?post_type=post"),
            Some("edit.php")
        );
        assert_eq!(
            match_path(registered, "a.php?x=b+c&z=1&y=2"),
            Some("a.php?y=2&x=b%20c")
        );
        assert_eq!(match_path(registered, "index.php"), None);
    }
}

//! Which registered page, and which page's help, a requested path names: `WP_Admin_Page_Registry::get_page()` and
//! `get_help()`, with their `match_path()` (the file equal and every registered query pair in the request; the most
//! pairs win, the first registered on a tie).

use speedyspec_admin_contracts::{AdminContext, AdminPage, AdminPath, HelpTab, PageRegistry};

/// The most query segments a request may have for every combination of them to be tried as an unregistered path or
/// a help path (`2^12` paths at most). The registry lists neither, so a path is found by asking for it.
const MAX_SEGMENTS: usize = 12;

/// `parse_str()` for what the registry compares: each key (decoded, `.` and space in it as `_`) with its decoded
/// value, or `None` for an array key (`a[]=1`), which is never a string. A later key replaces an earlier one, in
/// the earlier one's place.
pub(crate) fn parse_query(query: &str) -> Vec<(String, Option<String>)> {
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
fn count_pairs(path: &str) -> usize {
    parse_query(split(path).1).len()
}

/// Whether a path has a `page` query argument (`has_plugin_page_query()`).
pub(crate) fn has_page_query(path: &str) -> bool {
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
fn match_path<'a>(registered: impl IntoIterator<Item = &'a str>, path: &str) -> Option<&'a str> {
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

/// The paths a registration matching `path` could have been made at: the file, alone and with each combination of
/// the request's query segments in their order, most segments first. Empty past [`MAX_SEGMENTS`] segments but for
/// the file and the whole path.
fn candidates(path: &str) -> Vec<String> {
    let (file, query) = split(path);
    let segments: Vec<&str> = query.split('&').filter(|s| !s.is_empty()).collect();
    if segments.len() > MAX_SEGMENTS {
        return vec![path.to_owned(), file.to_owned()];
    }
    let mut subsets: Vec<Vec<&str>> = (0..1u32 << segments.len())
        .map(|mask| {
            segments
                .iter()
                .enumerate()
                .filter(|(i, _)| mask & (1 << i) != 0)
                .map(|(_, s)| *s)
                .collect()
        })
        .collect();
    subsets.sort_by_key(|subset| std::cmp::Reverse(subset.len()));
    subsets
        .into_iter()
        .map(|subset| {
            if subset.is_empty() {
                file.to_owned()
            } else {
                format!("{file}?{}", subset.join("&"))
            }
        })
        .collect()
}

/// The largest number of pairs of an unregistered path ([`PageRegistry::was_unregistered`]) that matches `path`.
fn unregistered_pairs(pages: &dyn PageRegistry, path: &str) -> Option<usize> {
    candidates(path)
        .iter()
        .filter_map(|candidate| {
            let id = AdminPath::new(candidate).ok()?;
            pages
                .was_unregistered(&id)
                .then(|| matches(candidate, path))
                .flatten()
        })
        .max()
}

/// `WP_Admin_Page_Registry::get_page( $path )`: the page registered for `path`, unless an unregistered path matches
/// it more specifically, it names a plugin page the winning registration does not, or it has one of the page's
/// legacy query arguments.
pub(crate) fn find_page(pages: &dyn PageRegistry, path: &str) -> Option<AdminPage> {
    let registered = pages.pages();
    let best = match_path(registered.iter().map(|p| p.path.as_str()), path)?;
    if unregistered_pairs(pages, path).is_some_and(|count| count > count_pairs(best)) {
        return None;
    }
    if has_page_query(path) && !has_page_query(best) {
        return None;
    }
    let page = registered.iter().find(|p| p.path.as_str() == best)?.clone();
    if has_legacy_query(&page.legacy_queries, path) {
        return None;
    }
    Some(page)
}

/// `has_legacy_query()`: one of the page's legacy query arguments is in the request, with its value when one is
/// required.
fn has_legacy_query(legacy: &[(String, Option<String>)], path: &str) -> bool {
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

/// `WP_Admin_Page_Registry::get_help( $path, $context )`: the tabs (by priority, then registration) and sidebar
/// registered for the path that matches `path` best; none when no path with help matches.
pub(crate) fn find_help(
    pages: &dyn PageRegistry,
    path: &str,
    context: AdminContext,
) -> (Vec<HelpTab>, Option<String>) {
    let mut best: Option<(usize, Vec<HelpTab>, Option<String>)> = None;
    for candidate in candidates(path) {
        let Ok(id) = AdminPath::new(&candidate) else {
            continue;
        };
        let tabs = pages.help_tabs(&id, context);
        let sidebar = pages.help_sidebar(&id, context);
        if tabs.is_empty() && sidebar.is_none() {
            continue;
        }
        let Some(count) = matches(&candidate, path) else {
            continue;
        };
        if best
            .as_ref()
            .is_none_or(|(best_count, _, _)| count > *best_count)
        {
            best = Some((count, tabs, sidebar));
        }
    }
    best.map(|(_, tabs, sidebar)| (tabs, sidebar))
        .unwrap_or_default()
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
    fn best_match_has_most_pairs() {
        let registered = ["edit.php", "edit.php?post_type=page", "upload.php"];
        assert_eq!(
            match_path(registered, "edit.php?post_type=page&paged=2"),
            Some("edit.php?post_type=page")
        );
        assert_eq!(
            match_path(registered, "edit.php?post_type=post"),
            Some("edit.php")
        );
        assert_eq!(match_path(registered, "index.php"), None);
    }

    #[test]
    fn candidates_most_segments_first() {
        assert_eq!(
            candidates("a.php?x=1&y=2"),
            vec!["a.php?x=1&y=2", "a.php?x=1", "a.php?y=2", "a.php"]
        );
    }
}

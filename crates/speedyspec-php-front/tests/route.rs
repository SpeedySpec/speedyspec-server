//! Member routing: every path of Review Focus 2 is either the canonical member route or the hub's, never another
//! member's.

use speedyspec_php_front::{DEFAULT_REST_PREFIX, FrontRoute, RewrittenRequest, route};

/// The front's own reading of a query (percent-decoding, PHP's key naming), shared so the tests read it the same way.
#[path = "../src/php_query.rs"]
mod php_query;

use php_query::{percent_decode, php_key};

/// A request's params: `REQUEST_METHOD`, `REQUEST_URI` and the `QUERY_STRING` a web server derives from it.
fn request(method: &str, uri: &str) -> Vec<(String, String)> {
    let query = uri.split_once('?').map_or("", |(_, q)| q);
    vec![
        ("REQUEST_METHOD".into(), method.into()),
        ("REQUEST_URI".into(), uri.into()),
        ("QUERY_STRING".into(), query.into()),
    ]
}

fn get(uri: &str) -> FrontRoute {
    route(&request("GET", uri), DEFAULT_REST_PREFIX)
}

/// A member route whose `QUERY_STRING` is `REQUEST_URI`'s query.
fn member(site: u64, blog: Option<u64>, request_uri: &str, member_root: &str) -> FrontRoute {
    FrontRoute::Member {
        site,
        blog,
        rewritten: RewrittenRequest {
            request_uri: request_uri.into(),
            path_info: None,
            query_string: request_uri.split_once('?').map_or("", |(_, q)| q).into(),
            member_root: member_root.into(),
        },
    }
}

const NS: &str = "/wp-json/ss-admin-api/v1/";

/// Review Focus 2 and the brief's rows: `(REQUEST_URI, expected)` for a `GET` with the default prefix and no mount.
fn table() -> Vec<(String, FrontRoute)> {
    let hub = |uri: &str| (uri.to_owned(), FrontRoute::Hub);
    let root12 = format!("{NS}sites/12/");
    vec![
        // Review Focus 2.
        hub("/wp-json/ss-admin-api/v1/sites/12/../13/router"),
        hub("/wp-json/ss-admin-api/v1/sites/12/../13/"),
        hub("/wp-json/ss-admin-api/v1/sites/012/router"),
        hub("/wp-json/ss-admin-api/v1/sites/+12/router"),
        hub("/wp-json/ss-admin-api/v1/SITES/12/router"),
        hub("/wp-json/ss-admin-api/v1/Sites/12/router"),
        hub("/wp-json/ss-admin-api/v1/sites/12"),
        hub("/wp-json/ss-admin-api/v1/sites//12/router"),
        hub("/wp-json/ss-admin-api/v1/sites/12%2F"),
        hub("/wp-json/ss-admin-api/v1/sites/12%2f"),
        hub("/wp-json/ss-admin-api/v1/sites/12%2Frouter"),
        hub("/index.php/wp-json/ss-admin-api/v1/sites/12/router"),
        (
            "/wp-json/ss-admin-api/v1/sites/1/sites/2/sites/3/router".into(),
            member(
                1,
                Some(2),
                "/wp-json/ss-admin-api/v1/sites/3/router",
                "/wp-json/ss-admin-api/v1/sites/1/sites/2/",
            ),
        ),
        (
            "/?rest_route=/ss-admin-api/v1/sites/12/router".into(),
            member(
                12,
                None,
                "/?rest_route=/ss-admin-api/v1/router",
                "/?rest_route=/ss-admin-api/v1/sites/12/",
            ),
        ),
        (
            "/index.php?rest_route=%2Fss-admin-api%2Fv1%2Fsites%2F12%2Frouter&x=1".into(),
            member(
                12,
                None,
                "/index.php?rest_route=/ss-admin-api/v1/router&x=1",
                "/index.php?rest_route=/ss-admin-api/v1/sites/12/",
            ),
        ),
        (
            "/index.php?rest_route=%2fss-admin-api/v1%2fsites/12%2Frouter".into(),
            member(
                12,
                None,
                "/index.php?rest_route=/ss-admin-api/v1/router",
                "/index.php?rest_route=/ss-admin-api/v1/sites/12/",
            ),
        ),
        // The brief's rows.
        hub("/wp-json/ss-admin-api/v1/sites"),
        hub("/wp-json/ss-admin-api/v1/sites/"),
        hub("/wp-json/ss-admin-api/v1/sites?per_page=5"),
        (
            "/wp-json/ss-admin-api/v1/sites/12/sites".into(),
            member(12, None, "/wp-json/ss-admin-api/v1/sites", &root12),
        ),
        (
            "/wp-json/ss-admin-api/v1/sites/12/sites/3/router".into(),
            member(
                12,
                Some(3),
                "/wp-json/ss-admin-api/v1/router",
                "/wp-json/ss-admin-api/v1/sites/12/sites/3/",
            ),
        ),
        // Canonical member paths.
        (
            "/wp-json/ss-admin-api/v1/sites/12/router".into(),
            member(12, None, "/wp-json/ss-admin-api/v1/router", &root12),
        ),
        (
            "/wp-json/ss-admin-api/v1/sites/12/".into(),
            member(12, None, "/wp-json/ss-admin-api/v1/", &root12),
        ),
        (
            "/wp-json/ss-admin-api/v1/sites/12/settings/general?_fields=title&a%20b=c%2F".into(),
            member(
                12,
                None,
                "/wp-json/ss-admin-api/v1/settings/general?_fields=title&a%20b=c%2F",
                &root12,
            ),
        ),
        (
            "/wp-json/ss-admin-api/v1/sites/12/posts/a%20b".into(),
            member(12, None, "/wp-json/ss-admin-api/v1/posts/a%20b", &root12),
        ),
        (
            "/wp-json/ss-admin-api/v1/sites/12/sites?per_page=5".into(),
            member(
                12,
                None,
                "/wp-json/ss-admin-api/v1/sites?per_page=5",
                &root12,
            ),
        ),
        // Ids: 1–20 digits, no leading zero, within u64 (P11).
        (
            "/wp-json/ss-admin-api/v1/sites/1/router".into(),
            member(
                1,
                None,
                "/wp-json/ss-admin-api/v1/router",
                "/wp-json/ss-admin-api/v1/sites/1/",
            ),
        ),
        (
            "/wp-json/ss-admin-api/v1/sites/18446744073709551615/sites/18446744073709551615/x"
                .into(),
            member(
                u64::MAX,
                Some(u64::MAX),
                "/wp-json/ss-admin-api/v1/x",
                "/wp-json/ss-admin-api/v1/sites/18446744073709551615/sites/18446744073709551615/",
            ),
        ),
        hub("/wp-json/ss-admin-api/v1/sites/18446744073709551616/router"),
        hub("/wp-json/ss-admin-api/v1/sites/99999999999999999999/router"),
        hub("/wp-json/ss-admin-api/v1/sites/000000000000000000001/router"),
        hub("/wp-json/ss-admin-api/v1/sites/0/router"),
        hub("/wp-json/ss-admin-api/v1/sites/-12/router"),
        hub("/wp-json/ss-admin-api/v1/sites/1e3/router"),
        hub("/wp-json/ss-admin-api/v1/sites/12 /router"),
        hub("/wp-json/ss-admin-api/v1/sites/%31%32/router"),
        hub("/wp-json/ss-admin-api/v1/sites/１２/router"),
        // Blog parts: a `sites/` after the site must be a whole, canonical blog part.
        hub("/wp-json/ss-admin-api/v1/sites/12/sites/03/router"),
        hub("/wp-json/ss-admin-api/v1/sites/12/sites/3"),
        hub("/wp-json/ss-admin-api/v1/sites/12/sites/"),
        hub("/wp-json/ss-admin-api/v1/sites/12/sites//router"),
        hub("/wp-json/ss-admin-api/v1/sites/12/SITES/3/router"),
        hub("/wp-json/ss-admin-api/v1/sites/12/Sites/3/router"),
        hub("/wp-json/ss-admin-api/v1/sites/12/SITES/router"),
        // Dot segments, empty segments and encodings anywhere in the path.
        hub("/wp-json/ss-admin-api/v1/sites/12/./router"),
        hub("/wp-json/ss-admin-api/v1/sites/12/router/../x"),
        hub("/wp-json/ss-admin-api/v1/sites/12//router"),
        hub("/wp-json/./ss-admin-api/v1/sites/12/router"),
        hub("/wp-json//ss-admin-api/v1/sites/12/router"),
        hub("//wp-json/ss-admin-api/v1/sites/12/router"),
        hub("/wp-json/ss-admin-api/v1/sites/12/%2E%2E/13/router"),
        hub("/wp-json/ss-admin-api/v1/sites/12/a%2fb"),
        hub("/wp-json/ss-admin-api/v1/sites/12\\router"),
        hub("/wp-json/ss-admin-api/v1/sites/12/a%5Cb"),
        hub("/wp-json%2Fss-admin-api/v1/sites/12/router"),
        // Case variants of the prefix and namespace.
        hub("/WP-JSON/ss-admin-api/v1/sites/12/router"),
        hub("/wp-json/SS-ADMIN-API/v1/sites/12/router"),
        hub("/wp-json/ss-admin-api/V1/sites/12/router"),
        hub("/wp-json/ss-admin-api/v2/sites/12/router"),
        hub("/wp-json/wp/v2/sites/12/router"),
        // A member path whose query also names a route: WordPress would let the query win.
        hub("/wp-json/ss-admin-api/v1/sites/12/router?rest_route=/ss-admin-api/v1/sites/13/router"),
        hub("/wp-json/ss-admin-api/v1/sites/12/router?rest_route=/wp/v2/posts"),
        hub("/wp-json/ss-admin-api/v1/sites/12/router?rest.route=/x"),
        // `rest_route` in the query.
        (
            "/?a=1&rest_route=/ss-admin-api/v1/sites/12/sites/3/settings/general&b=2".into(),
            member(
                12,
                Some(3),
                "/?a=1&rest_route=/ss-admin-api/v1/settings/general&b=2",
                "/?rest_route=/ss-admin-api/v1/sites/12/sites/3/",
            ),
        ),
        (
            "/?rest.route=/ss-admin-api/v1/sites/12/router".into(),
            member(
                12,
                None,
                "/?rest_route=/ss-admin-api/v1/router",
                "/?rest_route=/ss-admin-api/v1/sites/12/",
            ),
        ),
        // More than one `rest_route` pair: PHP's last would win, but which spelling is which is not the front's to
        // guess.
        hub("/?rest_route=/ss-admin-api/v1/sites/13/x&rest_route=/ss-admin-api/v1/sites/12/router"),
        (
            "/?rest_route=/ss-admin-api/v1/sites/12/posts%3Fx%3D1%26y".into(),
            member(
                12,
                None,
                "/?rest_route=/ss-admin-api/v1/posts%3Fx%3D1%26y",
                "/?rest_route=/ss-admin-api/v1/sites/12/",
            ),
        ),
        (
            "/wp-json/wp/v2/posts?rest_route=/ss-admin-api/v1/sites/12/router".into(),
            member(
                12,
                None,
                "/wp-json/wp/v2/posts?rest_route=/ss-admin-api/v1/router",
                "/wp-json/wp/v2/posts?rest_route=/ss-admin-api/v1/sites/12/",
            ),
        ),
        (
            "/?rest_route=/ss-admin-api/v1/sites/12/".into(),
            member(
                12,
                None,
                "/?rest_route=/ss-admin-api/v1/",
                "/?rest_route=/ss-admin-api/v1/sites/12/",
            ),
        ),
        hub("/?rest_route=/ss-admin-api/v1/sites/12"),
        hub("/?rest_route=/ss-admin-api/v1/sites/012/router"),
        hub("/?rest_route=/ss-admin-api/v1/sites/%31%32/router"),
        hub("/?rest_route=/ss-admin-api/v1/sites/+12/router"),
        hub("/?rest_route=/ss-admin-api/v1/sites/%2B12/router"),
        hub("/?rest_route=/ss-admin-api/v1/sites/12/../13/router"),
        hub("/?rest_route=/ss-admin-api/v1/sites/12/%2E%2E/13/router"),
        hub("/?rest_route=/ss-admin-api/v1/sites/12//router"),
        hub("/?rest_route=/ss-admin-api/v1/sites//12/router"),
        hub("/?rest_route=/ss-admin-api/v1/SITES/12/router"),
        hub("/?rest_route=/SS-ADMIN-API/v1/sites/12/router"),
        hub("/?rest_route=ss-admin-api/v1/sites/12/router"),
        hub("/?rest_route=//ss-admin-api/v1/sites/12/router"),
        hub("/?rest_route=/ss-admin-api/v1/sites/12%5Crouter"),
        hub("/?rest_route=%2Fss-admin-api%2Fv1%2Fsites%2F%31%32%2Frouter"),
        hub("/?rest_route=/ss-admin-api/v1/sit%65s/12/router"),
        hub("/?rest_route=/ss-admin-api/v1/sites/12/sites/03/router"),
        hub("/?rest_route[]=/ss-admin-api/v1/sites/12/router"),
        hub("/?rest_route=/ss-admin-api/v1/sites/12/router&rest_route[]=x"),
        hub("/?rest_route[x]=1&rest_route=/ss-admin-api/v1/sites/12/router"),
        hub("/?rest_route=/ss-admin-api/v1/sites"),
        hub("/?rest_route=/ss-admin-api/v1/router"),
        hub("/?route=/ss-admin-api/v1/sites/12/router"),
        // Keys as PHP names them (`php_register_variable_ex`), on a member path: any that PHP reads as `rest_route`
        // makes the path ambiguous.
        hub("/wp-json/ss-admin-api/v1/sites/12/x?rest_route%00junk=/ss-admin-api/v1/sites/13/y"),
        hub("/wp-json/ss-admin-api/v1/sites/12/x?rest_route%00=/ss-admin-api/v1/sites/13/y"),
        hub("/wp-json/ss-admin-api/v1/sites/12/x?rest[route=/ss-admin-api/v1/sites/13/y"),
        hub("/wp-json/ss-admin-api/v1/sites/12/x?rest%5Broute=/ss-admin-api/v1/sites/13/y"),
        hub("/wp-json/ss-admin-api/v1/sites/12/x?rest%20route=/ss-admin-api/v1/sites/13/y"),
        hub("/wp-json/ss-admin-api/v1/sites/12/x?rest+route=/ss-admin-api/v1/sites/13/y"),
        hub("/wp-json/ss-admin-api/v1/sites/12/x?%20rest_route=/ss-admin-api/v1/sites/13/y"),
        hub("/wp-json/ss-admin-api/v1/sites/12/x?rest.route=/ss-admin-api/v1/sites/13/y"),
        hub("/wp-json/ss-admin-api/v1/sites/12/x?rest_route[]=/ss-admin-api/v1/sites/13/y"),
        hub("/wp-json/ss-admin-api/v1/sites/12/x?rest_route[a]b=/ss-admin-api/v1/sites/13/y"),
        hub("/wp-json/ss-admin-api/v1/sites/12/x?rest_route[[]=/ss-admin-api/v1/sites/13/y"),
        // ... and keys PHP names otherwise leave the member path alone.
        (
            // `[` then `]`: `$_GET['rest']['route']`.
            "/wp-json/ss-admin-api/v1/sites/12/x?rest[route]=y".into(),
            member(
                12,
                None,
                "/wp-json/ss-admin-api/v1/x?rest[route]=y",
                &root12,
            ),
        ),
        (
            // An unmatched `[` at the end: `$_GET['rest_route_']`.
            "/wp-json/ss-admin-api/v1/sites/12/x?rest_route[=y".into(),
            member(
                12,
                None,
                "/wp-json/ss-admin-api/v1/x?rest_route[=y",
                &root12,
            ),
        ),
        (
            // A NUL before `_route`: `$_GET['rest']`.
            "/wp-json/ss-admin-api/v1/sites/12/x?rest%00_route=y".into(),
            member(
                12,
                None,
                "/wp-json/ss-admin-api/v1/x?rest%00_route=y",
                &root12,
            ),
        ),
        // The same keys naming a member's route in the query.
        (
            "/?rest_route%00junk=/ss-admin-api/v1/sites/12/router".into(),
            member(
                12,
                None,
                "/?rest_route=/ss-admin-api/v1/router",
                "/?rest_route=/ss-admin-api/v1/sites/12/",
            ),
        ),
        (
            "/?rest[route=/ss-admin-api/v1/sites/12/router".into(),
            member(
                12,
                None,
                "/?rest_route=/ss-admin-api/v1/router",
                "/?rest_route=/ss-admin-api/v1/sites/12/",
            ),
        ),
        (
            "/?%20%20rest%20route=/ss-admin-api/v1/sites/12/router".into(),
            member(
                12,
                None,
                "/?rest_route=/ss-admin-api/v1/router",
                "/?rest_route=/ss-admin-api/v1/sites/12/",
            ),
        ),
        hub("/?rest_route[=/ss-admin-api/v1/sites/12/router"),
        hub("/?rest[route]=/ss-admin-api/v1/sites/12/router"),
        hub("/?rest_route%5B%5D=/ss-admin-api/v1/sites/12/router"),
        // A second pair PHP reads as `rest_route`, after a member's: PHP's last would win, unrewritten.
        hub("/?rest_route=/ss-admin-api/v1/sites/12/y&rest[route=/ss-admin-api/v1/sites/13/z"),
        hub("/?rest_route=/ss-admin-api/v1/sites/12/y&rest_route%00=/ss-admin-api/v1/sites/13/z"),
        hub("/?rest_route=/ss-admin-api/v1/sites/12/y&rest.route=/ss-admin-api/v1/sites/13/z"),
        hub("/?rest_route=/ss-admin-api/v1/sites/12/y&%20rest_route=/ss-admin-api/v1/sites/13/z"),
        hub("/?rest_route=/ss-admin-api/v1/sites/12/y&rest_route[]=/ss-admin-api/v1/sites/13/z"),
        hub("/"),
        hub(""),
    ]
}

#[test]
fn every_row_of_the_table_is_the_hub_or_its_canonical_member() {
    for (uri, expected) in table() {
        assert_eq!(get(&uri), expected, "{uri}");
    }
}

/// The id after the first `sites/` that follows the namespace in a client-visible route: the member it names.
fn named_site(route: &str) -> Option<&str> {
    let after = route.split_once("ss-admin-api/v1/sites/")?.1;
    after.split_once('/').map(|(id, _)| id)
}

/// For each member route: the client-visible route names the same site (and blog) as the result, `member_root`
/// ends with that member part, and putting `member_root` back in front of the rewritten rest gives the client's
/// route again: the rewrite only removed the member part.
fn assert_rewrite_keeps_the_site(client_route: &str, routed: &FrontRoute) {
    let FrontRoute::Member {
        site,
        blog,
        rewritten,
    } = routed
    else {
        return;
    };
    let site = site.to_string();
    let part = match blog {
        Some(blog) => format!("sites/{site}/sites/{blog}/"),
        None => format!("sites/{site}/"),
    };
    assert!(
        rewritten.member_root.ends_with(&part),
        "{client_route}: {rewritten:?}"
    );
    assert_eq!(
        named_site(&rewritten.member_root),
        Some(site.as_str()),
        "{client_route}: {rewritten:?}"
    );
    let base = &rewritten.member_root[..rewritten.member_root.len() - part.len()];
    let rest = if base.contains('?') {
        // A query route: the rewritten `rest_route` value, decoded, follows the namespace.
        let value = rewritten
            .query_string
            .split('&')
            .filter_map(|pair| pair.strip_prefix("rest_route="))
            .next_back()
            .expect("a rest_route pair");
        decode(
            value
                .strip_prefix("/ss-admin-api/v1/")
                .expect("the namespace"),
        )
    } else {
        let path = rewritten.request_uri.split('?').next().unwrap();
        path.strip_prefix(base)
            .expect("the rewritten path keeps the base")
            .to_owned()
    };
    let rebuilt = format!("{base}{part}{rest}");
    let client = if base.contains('?') {
        // The client's decoded `rest_route` (its last pair), after the path and `?rest_route=`.
        let query = client_route.split_once('?').unwrap().1;
        let value = query
            .split('&')
            .filter_map(|pair| {
                let (key, value) = pair.split_once('=')?;
                (php_key(&percent_decode(key)) == (b"rest_route".to_vec(), false)).then_some(value)
            })
            .next_back()
            .unwrap();
        format!(
            "{}?rest_route={}",
            client_route.split('?').next().unwrap(),
            decode(value)
        )
    } else {
        client_route.split('?').next().unwrap().to_owned()
    };
    assert_eq!(named_site(&client), Some(site.as_str()), "{client_route}");
    assert_eq!(rebuilt, client, "{client_route}: {rewritten:?}");
}

/// A query value decoded as PHP decodes it (the test inputs decode to UTF-8).
fn decode(value: &str) -> String {
    String::from_utf8(percent_decode(value)).unwrap()
}

#[test]
fn no_row_rewrites_to_a_different_site() {
    for (uri, _) in table() {
        assert_rewrite_keeps_the_site(&uri, &get(&uri));
    }
}

/// Whether `segment` is a canonical id: what alone may name a member.
fn canonical(segment: &str) -> bool {
    !segment.is_empty()
        && !segment.starts_with('0')
        && segment.bytes().all(|b| b.is_ascii_digit())
        && segment.parse::<u64>().is_ok()
}

/// Whether `segments` (after the namespace) are a canonical member route made of plain segments:
/// `sites/{site}/{rest}` or `sites/{site}/sites/{blog}/{rest}`, the rest alphanumeric segments, the last may be empty.
fn canonical_member(segments: &[&str]) -> bool {
    let plain = |s: &&str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_alphanumeric());
    let n = segments.len();
    if n < 3 || segments[0] != "sites" || !canonical(segments[1]) {
        return false;
    }
    if !segments[2..n - 1].iter().all(plain)
        || !(segments[n - 1].is_empty() || plain(&segments[n - 1]))
    {
        return false;
    }
    // A blog part, in any case (WordPress matches routes ignoring case), must be exactly `sites/{blog}/`.
    if segments[2].eq_ignore_ascii_case("sites") && n >= 4 {
        return segments[2] == "sites" && n >= 5 && canonical(segments[3]);
    }
    true
}

/// Every path of up to four segments from an alphabet of good and bad ones, after the namespace, with and without a
/// trailing slash, as a path and as `rest_route` (raw and with `%2F`): a member result always names the site the
/// client wrote, canonically, in the first segment after `sites/`, and keeps it in `member_root`.
#[test]
fn exhaustively_a_member_is_the_one_the_client_named() {
    const SEGMENTS: [&str; 16] = [
        "sites",
        "SITES",
        "12",
        "13",
        "012",
        "+12",
        "0",
        "3",
        "..",
        ".",
        "",
        "12%2F",
        "%31%32",
        "18446744073709551615",
        "18446744073709551616",
        "router",
    ];
    let mut paths: Vec<String> = SEGMENTS.iter().map(|s| (*s).to_owned()).collect();
    let mut last = paths.clone();
    for _ in 1..4 {
        last = last
            .iter()
            .flat_map(|path| SEGMENTS.iter().map(move |s| format!("{path}/{s}")))
            .collect();
        paths.extend(last.iter().cloned());
    }
    let mut members = 0;
    let mut checked = 0;
    for path in &paths {
        for tail in ["", "/"] {
            let route_text = format!("{path}{tail}");
            let uris = [
                (format!("{NS}{route_text}"), true),
                (format!("/?rest_route=/ss-admin-api/v1/{route_text}"), false),
                (
                    format!(
                        "/?rest_route=%2Fss-admin-api%2Fv1%2F{}",
                        route_text.replace('/', "%2F")
                    ),
                    false,
                ),
            ];
            for (uri, is_path) in uris {
                let routed = get(&uri);
                checked += 1;
                // What the client named: the path as sent, or `rest_route` as PHP decodes it.
                let named = if is_path {
                    route_text.clone()
                } else {
                    decode(&route_text)
                };
                let segments: Vec<&str> = named.split('/').collect();
                if let FrontRoute::Member { site, blog, .. } = &routed {
                    members += 1;
                    assert_eq!(segments[0], "sites", "{uri}");
                    assert!(canonical(segments[1]), "{uri}");
                    assert_eq!(segments[1], site.to_string(), "{uri}");
                    if let Some(blog) = blog {
                        assert_eq!(segments[2], "sites", "{uri}");
                        assert!(canonical(segments[3]), "{uri}");
                        assert_eq!(segments[3], blog.to_string(), "{uri}");
                    }
                    assert!(!segments.iter().any(|s| *s == "." || *s == ".."), "{uri}");
                    assert_rewrite_keeps_the_site(&uri, &routed);
                } else if !route_text.contains('%') && canonical_member(&segments) {
                    panic!("{uri} is a canonical member route, but routed {routed:?}");
                }
            }
        }
    }
    assert!(checked > 100_000, "{checked}");
    assert!(members > 1_000, "{members}");
}

#[test]
fn options_on_a_member_route_is_a_preflight_and_elsewhere_the_hub() {
    let options = |uri: &str| route(&request("OPTIONS", uri), DEFAULT_REST_PREFIX);
    assert_eq!(
        options(&format!("{NS}sites/12/router")),
        FrontRoute::Preflight
    );
    assert_eq!(
        options(&format!("{NS}sites/12/sites/3/router")),
        FrontRoute::Preflight
    );
    assert_eq!(
        options("/?rest_route=/ss-admin-api/v1/sites/12/router"),
        FrontRoute::Preflight
    );
    assert_eq!(
        route(
            &request("options", &format!("{NS}sites/12/router")),
            DEFAULT_REST_PREFIX
        ),
        FrontRoute::Preflight
    );
    assert_eq!(options(&format!("{NS}sites/012/router")), FrontRoute::Hub);
    assert_eq!(options(&format!("{NS}router")), FrontRoute::Hub);
    for method in ["POST", "PUT", "PATCH", "DELETE", "HEAD"] {
        assert!(
            matches!(
                route(
                    &request(method, &format!("{NS}sites/12/router")),
                    DEFAULT_REST_PREFIX
                ),
                FrontRoute::Member { site: 12, .. }
            ),
            "{method}"
        );
    }
}

#[test]
fn the_rest_prefix_is_honored() {
    for prefix in [
        "/wp-admin/v1/wp-json/",
        "wp-admin/v1/wp-json",
        "/wp-admin/v1/wp-json",
    ] {
        let params = request(
            "GET",
            "/wp-admin/v1/wp-json/ss-admin-api/v1/sites/12/sites/3/router",
        );
        assert_eq!(
            route(&params, prefix),
            member(
                12,
                Some(3),
                "/wp-admin/v1/wp-json/ss-admin-api/v1/router",
                "/wp-admin/v1/wp-json/ss-admin-api/v1/sites/12/sites/3/",
            ),
            "{prefix}"
        );
        let default_path = request("GET", "/wp-json/ss-admin-api/v1/sites/12/router");
        assert_eq!(route(&default_path, prefix), FrontRoute::Hub, "{prefix}");
    }
    // An empty prefix is `/`: the namespace at the root.
    assert_eq!(
        route(&request("GET", "/ss-admin-api/v1/sites/12/router"), ""),
        member(
            12,
            None,
            "/ss-admin-api/v1/router",
            "/ss-admin-api/v1/sites/12/"
        )
    );
}

#[test]
fn the_mount_is_honored() {
    for mount in ["/blog", "/blog/"] {
        let with_mount = |uri: &str| {
            let mut params = request("GET", uri);
            params.push(("SPEEDYSPEC_MOUNT".into(), mount.into()));
            route(&params, DEFAULT_REST_PREFIX)
        };
        assert_eq!(
            with_mount("/blog/wp-json/ss-admin-api/v1/sites/12/router?x=1"),
            member(
                12,
                None,
                "/blog/wp-json/ss-admin-api/v1/router?x=1",
                "/blog/wp-json/ss-admin-api/v1/sites/12/",
            ),
            "{mount}"
        );
        assert_eq!(
            with_mount("/wp-json/ss-admin-api/v1/sites/12/router"),
            FrontRoute::Hub,
            "{mount}"
        );
        assert_eq!(
            with_mount("/blogx/wp-json/ss-admin-api/v1/sites/12/router"),
            FrontRoute::Hub,
            "{mount}"
        );
        assert_eq!(
            with_mount("/blog/../wp-json/ss-admin-api/v1/sites/12/router"),
            FrontRoute::Hub,
            "{mount}"
        );
        assert_eq!(
            with_mount("/blog/?rest_route=/ss-admin-api/v1/sites/12/router"),
            member(
                12,
                None,
                "/blog/?rest_route=/ss-admin-api/v1/router",
                "/blog/?rest_route=/ss-admin-api/v1/sites/12/",
            ),
            "{mount}"
        );
    }
}

#[test]
fn path_info_is_rewritten_with_the_path() {
    let mut params = request("GET", "/wp-json/ss-admin-api/v1/sites/12/sites/3/router");
    params.push((
        "PATH_INFO".into(),
        "/wp-json/ss-admin-api/v1/sites/12/sites/3/router".into(),
    ));
    let FrontRoute::Member { rewritten, .. } = route(&params, DEFAULT_REST_PREFIX) else {
        panic!("a member route");
    };
    assert_eq!(
        rewritten.path_info.as_deref(),
        Some("/wp-json/ss-admin-api/v1/router")
    );

    let mut params = request("GET", "/wp-json/ss-admin-api/v1/sites/12/router");
    params.push(("PATH_INFO".into(), String::new()));
    let FrontRoute::Member { rewritten, .. } = route(&params, DEFAULT_REST_PREFIX) else {
        panic!("a member route");
    };
    assert_eq!(rewritten.path_info.as_deref(), Some(""));
}

#[test]
fn the_query_string_param_is_what_a_query_route_reads() {
    // PHP's `$_GET` comes from QUERY_STRING; the rewritten REQUEST_URI carries the rewritten query.
    let params = vec![
        ("REQUEST_METHOD".to_owned(), "GET".to_owned()),
        ("REQUEST_URI".to_owned(), "/index.php".to_owned()),
        (
            "QUERY_STRING".to_owned(),
            "rest_route=/ss-admin-api/v1/sites/12/router".to_owned(),
        ),
    ];
    assert_eq!(
        route(&params, DEFAULT_REST_PREFIX),
        member(
            12,
            None,
            "/index.php?rest_route=/ss-admin-api/v1/router",
            "/index.php?rest_route=/ss-admin-api/v1/sites/12/",
        )
    );
}

#[test]
fn repeated_or_missing_routing_params_are_the_hub() {
    let uri = format!("{NS}sites/12/router");
    for name in [
        "REQUEST_URI",
        "REQUEST_METHOD",
        "QUERY_STRING",
        "SPEEDYSPEC_MOUNT",
        "PATH_INFO",
    ] {
        let mut params = request("GET", &uri);
        params.push((name.into(), format!("{NS}sites/13/router")));
        params.push((name.into(), format!("{NS}sites/13/router")));
        assert_eq!(
            route(&params, DEFAULT_REST_PREFIX),
            FrontRoute::Hub,
            "{name}"
        );
    }
    let no_uri = vec![("REQUEST_METHOD".to_owned(), "GET".to_owned())];
    assert_eq!(route(&no_uri, DEFAULT_REST_PREFIX), FrontRoute::Hub);
}

#[test]
fn a_rest_route_php_may_not_read_is_the_hub() {
    // Past PHP's default max_input_vars (1000), PHP stops reading the query before the `rest_route`.
    let padding = vec!["a=1"; 1000].join("&");
    assert_eq!(
        get(&format!(
            "/?{padding}&rest_route=/ss-admin-api/v1/sites/12/router"
        )),
        FrontRoute::Hub
    );
    let padding = vec!["a=1"; 999].join("&");
    assert!(matches!(
        get(&format!(
            "/?{padding}&rest_route=/ss-admin-api/v1/sites/12/router"
        )),
        FrontRoute::Member { site: 12, .. }
    ));
}

/// `php_key` names each key as PHP itself does: checked against `$PHP`'s `parse_str` when the build environment
/// names a PHP binary (`server-env*.sh` does), skipped otherwise.
#[test]
fn php_key_names_keys_as_php_does() {
    const KEYS: [&str; 34] = [
        "rest_route",
        "rest%00x",
        "rest_route%00x",
        "re%00st_route",
        "rest[route",
        "rest_route[",
        "rest_route[]",
        "rest_route[a]",
        "rest_route[a]b",
        "rest_route[[]",
        "rest_route[[",
        "rest_route[a",
        "rest_route[%20x",
        "rest_route%20[x]",
        "rest[route]",
        "rest[]route",
        "rest[ro.ute",
        "rest[route[",
        "rest.route[",
        "rest_r[o.ute]",
        "%20rest_route",
        "%20%20rest.route",
        "+rest_route",
        "rest.route",
        "rest%20route",
        "rest+route",
        "rest_route%20",
        "rest_route.",
        "rest_route]",
        "rest_route%5B%5D",
        "rest%5Broute",
        "x[rest_route]",
        "_rest_route",
        "rest_ro[ute",
    ];
    let Some(php) = std::env::var_os("PHP").filter(|php| std::path::Path::new(php).is_file())
    else {
        eprintln!("PHP is not set: skipping the comparison with parse_str");
        return;
    };
    let script = r#"foreach (array_slice($argv, 1) as $k) { parse_str($k . '=V', $o); $n = array_key_first($o); echo json_encode([$n, is_array($o[$n])]), "\n"; }"#;
    let output = std::process::Command::new(php)
        .arg("-n")
        .arg("-r")
        .arg(script)
        .args(KEYS)
        .output()
        .expect("PHP runs");
    assert!(output.status.success(), "{output:?}");
    let lines: Vec<String> = String::from_utf8(output.stdout)
        .unwrap()
        .lines()
        .map(str::to_owned)
        .collect();
    assert_eq!(lines.len(), KEYS.len(), "{lines:?}");
    for (key, line) in KEYS.iter().zip(&lines) {
        let (name, array) = php_key(&percent_decode(key));
        let ours = serde_json::json!([String::from_utf8(name).unwrap(), array]).to_string();
        assert_eq!(&ours, line, "{key}");
    }
}

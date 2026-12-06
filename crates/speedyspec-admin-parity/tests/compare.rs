//! The comparison's pieces: ignored pointers (with `*` and escaped segments), masks, route filling, and reading HTTP
//! and CGI answers.

use std::collections::BTreeMap;

use serde_json::json;
use speedyspec_admin_parity::scenario::{
    IGNORED, Mask, Recorded, compare, compare_masked, fill_route, scrubbed,
};
use speedyspec_admin_parity::transport::{parse_cgi, parse_http};

fn answer(body: serde_json::Value) -> Recorded {
    Recorded {
        status: 200,
        body,
        ..Recorded::default()
    }
}

#[test]
fn wildcard_and_escaped_pointers() {
    let expected = answer(json!({"a/b": 1, "list": [{"v": 1, "k": "x"}, {"v": 2, "k": "y"}]}));
    let actual = answer(json!({"a/b": 2, "list": [{"v": 9, "k": "x"}, {"v": 8, "k": "z"}]}));
    let ignore = vec!["/body/a~1b".to_owned(), "/body/list/*/v".to_owned()];
    let mismatches = compare(&expected, &actual, &ignore);
    assert_eq!(mismatches.len(), 1, "{mismatches:?}");
    assert_eq!(mismatches[0].pointer, "/body/list/1/k");
    // An ignored value must still be there.
    let missing = answer(json!({"list": [{"k": "x"}, {"k": "y"}]}));
    let pointers: Vec<String> = compare(&expected, &missing, &ignore)
        .into_iter()
        .map(|m| m.pointer)
        .collect();
    assert_eq!(pointers, ["/body/a~1b", "/body/list/0/v", "/body/list/1/v"]);
}

#[test]
fn masks_apply_to_both_answers() {
    let mut expected = answer(json!(null));
    expected.db_changes = vec!["option admin_email_lifespan = 100".into()];
    let mut actual = expected.clone();
    actual.db_changes = vec!["option admin_email_lifespan = 200".into()];
    let mask = [Mask {
        pattern: "^option admin_email_lifespan = [0-9]+$".into(),
        replace: "option admin_email_lifespan = {time}".into(),
    }];
    assert!(
        compare_masked(&expected, &actual, &[], &mask)
            .unwrap()
            .is_empty()
    );
    // The option's name is still compared.
    actual.db_changes = vec!["option admin_email = 200".into()];
    let mismatches = compare_masked(&expected, &actual, &[], &mask).unwrap();
    assert_eq!(mismatches[0].pointer, "/db_changes/0");
}

#[test]
fn routes_fill_their_groups() {
    let params = BTreeMap::from([("screen".to_owned(), "edit-post".to_owned())]);
    assert_eq!(
        fill_route("/screen-preferences/(?P<screen>[^/]+)", &params).unwrap(),
        "/screen-preferences/edit-post"
    );
    assert_eq!(
        fill_route(
            r"/terms/(?P<id>[\d]+)",
            &BTreeMap::from([("id".into(), "3".into())])
        )
        .unwrap(),
        "/terms/3"
    );
    assert!(fill_route("/x/(?P<id>[\\d]+)", &BTreeMap::new()).is_err());
}

#[test]
fn http_and_cgi_answers() {
    let http = parse_http(
        b"HTTP/1.1 302 Found\r\nLocation: /a\r\nSet-Cookie: x=1\r\nSet-Cookie: y=2\r\n\r\nbody",
    )
    .unwrap();
    assert_eq!(http.status, 302);
    assert_eq!(http.header("location"), Some("/a"));
    assert_eq!(http.headers_named("Set-Cookie").count(), 2);
    assert_eq!(http.body, b"body");
    let cgi = parse_cgi(b"Status: 405 Method Not Allowed\r\nAllow: GET\r\n\r\n{}");
    assert_eq!(cgi.status, 405);
    assert_eq!(cgi.header("Allow"), Some("GET"));
    assert!(cgi.header("Status").is_none());
    assert_eq!(parse_cgi(b"Content-Type: text/plain\r\n\r\nok").status, 200);
}

/// A recording is stored scrubbed: masks applied to every string, ignored values replaced, and it still compares equal
/// to the raw answer it came from.
#[test]
fn recordings_are_stored_scrubbed() {
    let mut raw = answer(
        json!({"password": "s3cret", "location": "https://a.test/?password=s3cret&x=1", "n": 3}),
    );
    raw.db_changes =
        vec!["row usermeta umeta_id=9 meta_value = \"0123456789abcdef0123456789abcdef\"".into()];
    let ignore = vec!["/body/password".to_owned()];
    let masks = [
        Mask {
            pattern: "password=[^&\"]+".into(),
            replace: "password={password}".into(),
        },
        Mask {
            pattern: "[0-9a-f]{32}".into(),
            replace: "{hash}".into(),
        },
    ];
    let stored = scrubbed(&raw, &ignore, &masks).unwrap();
    assert_eq!(stored.body["password"], IGNORED);
    assert_eq!(
        stored.body["location"],
        "https://a.test/?password={password}&x=1"
    );
    assert_eq!(stored.body["n"], 3);
    assert_eq!(
        stored.db_changes,
        ["row usermeta umeta_id=9 meta_value = \"{hash}\""]
    );
    assert!(!serde_json::to_string(&stored).unwrap().contains("s3cret"));
    assert!(
        compare_masked(&stored, &raw, &ignore, &masks)
            .unwrap()
            .is_empty()
    );
}

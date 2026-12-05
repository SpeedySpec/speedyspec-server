//! The comparison's pieces: ignored pointers (with `*` and escaped segments), masks, route filling, and reading HTTP
//! and CGI answers; and replay refusing a signed-in scenario it cannot sign in for.

use std::collections::BTreeMap;

use serde_json::json;
use speedyspec_admin_parity::replay::{Outcome, replay, replay_one};
use speedyspec_admin_parity::scenario::{
    Mask, Recorded, Scenario, ScenarioFile, compare, compare_masked, fill_route,
};
use speedyspec_admin_parity::transport::{HttpTarget, parse_cgi, parse_http};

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

/// An enabled scenario signed in as a user is never replayed signed out: with no session source it is skipped, and
/// `replay_one` refuses it, so it cannot pass by accident.
#[test]
fn signed_in_scenarios_are_not_replayed_signed_out() {
    let scenario: Scenario = serde_json::from_value(json!({
        "name": "session-get-administrator",
        "route": "/session",
        "method": "GET",
        "user": "administrator",
        "expect": {"status": 200, "body": {}}
    }))
    .unwrap();
    assert!(scenario.enabled);
    // Nothing is listening: nothing may be sent.
    let target = HttpTarget::new("http://127.0.0.1:9").unwrap();
    assert!(
        replay_one(&target, &scenario, "x", None)
            .unwrap_err()
            .contains("no session source")
    );
    let files = [ScenarioFile {
        path: "x.json".into(),
        scenario,
    }];
    let report = replay(&target, &files, None);
    assert!(matches!(
        &report.outcomes[0].outcome,
        Outcome::Skipped(why) if why.contains("no session source for administrator")
    ));
}

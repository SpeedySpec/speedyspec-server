//! Watching table rows: the recorder's before and after snapshots of each watched table become sorted
//! `row <table> <key>=<id> …` lines in `db_changes`, with the columns that change on every write masked.

use std::path::Path;

use serde_json::json;
use speedyspec_admin_parity::exchange::{Side, Trace, build_request, observe};
use speedyspec_admin_parity::scenario::{RowWatch, Scenario};
use speedyspec_admin_parity::transport::Response;

fn trace(name: &str) -> Trace {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("tests/traces/{name}.json"));
    serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap()
}

/// A scenario trashing post 5, watching posts, their meta and comments.
fn scenario(rows: serde_json::Value) -> Scenario {
    serde_json::from_value(json!({
        "name": "trash a post",
        "route": "/posts/(?P<id>[\\d]+)/trash",
        "method": "POST",
        "path_params": {"id": "5"},
        "user": "administrator",
        "watch": {"options": ["sticky_posts"], "rows": rows},
        "expect": {"status": 200, "body": null}
    }))
    .unwrap()
}

fn watched() -> serde_json::Value {
    json!([
        {"table": "posts", "key": "ID", "where": "post_type = 'post'"},
        {"table": "postmeta", "key": "meta_id", "where": "post_id = 5"},
        {"table": "comments", "key": "comment_ID"}
    ])
}

fn response() -> Response {
    Response {
        status: 200,
        headers: Vec::new(),
        body: b"{}".to_vec(),
    }
}

#[test]
fn rows_diff_recorded() {
    let scenario = scenario(watched());
    assert_eq!(
        scenario.watch.rows[0],
        RowWatch {
            table: "posts".into(),
            key: "ID".into(),
            filter: Some("post_type = 'post'".into()),
            mask: None,
            columns: None,
        }
    );
    let mut trace = trace("post-trashed");
    trace.db_changes = vec!["option sticky_posts = []".into()];
    let recorded = observe(&scenario, Side::Reference, &response(), &trace);
    assert_eq!(
        recorded.db_changes,
        [
            // The options' changes first, as they happened; then every row line, sorted.
            "option sticky_posts = []",
            r#"row comments comment_ID=7 comment_approved = "post-trashed""#,
            r#"row comments comment_ID=7 comment_date_gmt = "(masked)""#,
            "row postmeta meta_id=3 deleted",
            "row postmeta meta_id=41 inserted",
            r#"row postmeta meta_id=41 meta_key = "_wp_trash_meta_status""#,
            r#"row postmeta meta_id=41 meta_value = "publish""#,
            r#"row postmeta meta_id=41 post_id = "5""#,
            "row postmeta meta_id=42 inserted",
            r#"row postmeta meta_id=42 meta_key = "_wp_trash_meta_time""#,
            r#"row postmeta meta_id=42 meta_value = "1764927012""#,
            r#"row postmeta meta_id=42 post_id = "5""#,
            r#"row posts ID=5 post_modified = "(masked)""#,
            r#"row posts ID=5 post_modified_gmt = "(masked)""#,
            r#"row posts ID=5 post_status = "trash""#,
        ]
    );
}

#[test]
fn rows_ignored_columns() {
    // The default masks hide the timestamps' values, not that they changed.
    let recorded = observe(
        &scenario(watched()),
        Side::Reference,
        &response(),
        &trace("post-trashed"),
    );
    for line in &recorded.db_changes {
        assert!(!line.contains("2026-12-05"), "{line}");
    }
    // A watch's own list replaces the default: here nothing is masked on posts.
    let own = json!([{"table": "posts", "key": "ID", "mask": []}]);
    let recorded = observe(
        &scenario(own),
        Side::Reference,
        &response(),
        &trace("post-trashed"),
    );
    assert!(
        recorded
            .db_changes
            .contains(&r#"row posts ID=5 post_modified = "2026-12-05 09:30:12""#.to_owned()),
        "{:?}",
        recorded.db_changes
    );
    // Only the watched tables are diffed.
    assert!(
        recorded
            .db_changes
            .iter()
            .all(|l| l.starts_with("row posts ")),
        "{:?}",
        recorded.db_changes
    );
}

#[test]
fn rows_sent_to_the_recorder() {
    let request = build_request(&scenario(watched()), Side::Reference, "id-1", None).unwrap();
    let header = request
        .headers
        .iter()
        .find(|(name, _)| name == "X-Parity-Watch-Rows")
        .map(|(_, value)| serde_json::from_str::<serde_json::Value>(value).unwrap());
    assert_eq!(header, Some(watched()));
    // A scenario watching no rows sends no header, and records none.
    let none = scenario(json!([]));
    assert!(
        serde_json::to_value(&none).unwrap()["watch"]
            .get("rows")
            .is_none()
    );
    let request = build_request(&none, Side::Reference, "id-2", None).unwrap();
    assert!(
        !request
            .headers
            .iter()
            .any(|(name, _)| name == "X-Parity-Watch-Rows")
    );
}

#[test]
fn rows_recorded_columns() {
    // A watch's `columns` records only their changes: post 5's status, not its modified dates.
    let own = json!([{"table": "posts", "key": "ID", "columns": ["post_status"]},
                     {"table": "postmeta", "key": "meta_id", "columns": ["meta_key"]}]);
    let recorded = observe(
        &scenario(own),
        Side::Reference,
        &response(),
        &trace("post-trashed"),
    );
    assert_eq!(
        recorded.db_changes,
        [
            "row postmeta meta_id=3 deleted",
            "row postmeta meta_id=41 inserted",
            r#"row postmeta meta_id=41 meta_key = "_wp_trash_meta_status""#,
            "row postmeta meta_id=42 inserted",
            r#"row postmeta meta_id=42 meta_key = "_wp_trash_meta_time""#,
            r#"row posts ID=5 post_status = "trash""#,
        ]
    );
}

#[test]
fn files_sent_multipart() {
    let mut scenario = scenario(json!([]));
    scenario.body = Some(json!({"post_id": "1"}));
    scenario.files = serde_json::from_value(json!([
        {"field": "async-upload", "name": "a.png", "type": "image/png", "base64": "iVBORw=="}
    ]))
    .unwrap();
    let request = build_request(&scenario, Side::Reference, "id-3", None).unwrap();
    let content_type = request
        .headers
        .iter()
        .find(|(name, _)| name == "Content-Type")
        .map(|(_, value)| value.as_str());
    assert_eq!(
        content_type,
        Some("multipart/form-data; boundary=parity-id-3")
    );
    let mut expected =
        b"--parity-id-3\r\nContent-Disposition: form-data; name=\"post_id\"\r\n\r\n1\r\n\
--parity-id-3\r\nContent-Disposition: form-data; name=\"async-upload\"; filename=\"a.png\"\r\n\
Content-Type: image/png\r\n\r\n"
            .to_vec();
    expected.extend_from_slice(&[0x89, b'P', b'N', b'G']);
    expected.extend_from_slice(b"\r\n--parity-id-3--\r\n");
    assert_eq!(request.body, expected);
}

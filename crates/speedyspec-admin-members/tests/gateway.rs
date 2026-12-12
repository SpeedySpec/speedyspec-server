//! The token gateway over a recording remote: what goes out, what comes back, and what never crosses.

mod common;

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use common::{MEMBER_INSTALLATION, db, member, token};
use speedyspec_admin_contracts::AdminReply;
use speedyspec_admin_members::{
    ForwardedCall, RemoteAdminApi, RemoteReply, TokenGateway, remote_url,
};
use speedyspec_admin_members_contracts::*;
use speedyspec_operation_contracts::Value;
use speedyspec_secrets_contracts::{Secret, Zeroizing};

const TOKEN: &str = "sst_abcdefghijklmnopqrstuvwxyz0123456789";
const MEMBER_ROOT: &str = "/wp-json/ss-admin-api/v1/sites/12/";

#[derive(Default)]
struct Secrets {
    held: RefCell<HashMap<String, Vec<u8>>>,
    fail: Option<MembersError>,
}

impl ConnectionSecrets for Secrets {
    fn put(&self, s: &SecretRef, value: &[u8], _: u64) -> Result<(), MembersError> {
        self.held
            .borrow_mut()
            .insert(s.name().to_string(), value.to_vec());
        Ok(())
    }
    fn reveal(&self, s: &SecretRef) -> Result<Option<Secret>, MembersError> {
        if let Some(e) = &self.fail {
            return Err(e.clone());
        }
        Ok(self
            .held
            .borrow()
            .get(&s.name().to_string())
            .map(|v| Secret::new(Zeroizing::new(v.clone()), "0123456789abcdef".into())))
    }
    fn delete(&self, s: &SecretRef, _: u64) -> Result<bool, MembersError> {
        Ok(self
            .held
            .borrow_mut()
            .remove(&s.name().to_string())
            .is_some())
    }
}

/// What the remote saw: the URL, the token, and the call.
#[derive(Debug, Clone)]
struct Seen {
    url: String,
    token: Vec<u8>,
    call: ForwardedCall,
}

struct Remote {
    seen: RefCell<Vec<Seen>>,
    answer: Result<RemoteReply, MembersError>,
}

impl Remote {
    fn answering(status: u16, headers: &[(&str, &str)], body: &str) -> Rc<Remote> {
        Rc::new(Remote {
            seen: RefCell::new(Vec::new()),
            answer: Ok(RemoteReply {
                status,
                headers: headers
                    .iter()
                    .map(|(k, v)| (k.to_string(), v.to_string()))
                    .collect(),
                body: body.as_bytes().to_vec(),
            }),
        })
    }

    fn failing() -> Rc<Remote> {
        Rc::new(Remote {
            seen: RefCell::new(Vec::new()),
            answer: Err(MembersError::Storage(
                "the member's admin API did not answer",
            )),
        })
    }
}

impl RemoteAdminApi for Remote {
    fn call(
        &self,
        conn: &TokenConnection,
        token: &Secret,
        call: &ForwardedCall,
    ) -> Result<RemoteReply, MembersError> {
        self.seen.borrow_mut().push(Seen {
            url: remote_url(conn, call),
            token: token.reveal().to_vec(),
            call: call.clone(),
        });
        self.answer.clone()
    }
}

fn secrets_with_token() -> Rc<Secrets> {
    let secrets = Secrets::default();
    let installation = InstallationId::parse(MEMBER_INSTALLATION).unwrap();
    secrets
        .put(&SecretRef::token(&installation), TOKEN.as_bytes(), 1)
        .unwrap();
    Rc::new(secrets)
}

fn gateway(remote: &Rc<Remote>, secrets: Rc<Secrets>) -> TokenGateway {
    TokenGateway::new(remote.clone(), secrets)
}

fn call(method: &str, path: &str, query: &str, headers: &[(&str, &str)]) -> ForwardedCall {
    ForwardedCall {
        method: method.into(),
        path: path.into(),
        query: query.into(),
        body: b"{\"a\":1}".to_vec(),
        headers: headers
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect(),
    }
}

fn token_member() -> Member {
    member(12, token())
}

fn assert_unreachable(reply: &AdminReply, reason: Option<&str>) {
    assert_eq!(reply.status, 502);
    assert_eq!(
        reply.body.get("code"),
        Some(&Value::from("ss_admin_member_unreachable"))
    );
    let data = reply.body.get("data").expect("data");
    assert_eq!(data.get("status"), Some(&Value::Int(502)));
    assert_eq!(data.get("reason"), reason.map(Value::from).as_ref());
}

fn never_shows_token(reply: &AdminReply) {
    let text = format!("{reply:?}");
    assert!(!text.contains(TOKEN), "the token leaked: {text}");
    assert!(!text.contains("sst_"), "the token leaked: {text}");
}

#[test]
fn the_request_goes_to_the_members_admin_api_with_the_allowed_headers_only() {
    let remote = Remote::answering(200, &[("Content-Type", "application/json")], "{}");
    let reply = gateway(&remote, secrets_with_token()).forward(
        &token_member(),
        call(
            "PUT",
            "settings/general",
            "context=edit&_locale=user",
            &[
                ("content-type", "application/json"),
                ("Accept", "application/json"),
                ("Accept-Language", "fr"),
                ("If-Match", "\"r1\""),
                ("If-None-Match", "\"r0\""),
                ("Cookie", "wordpress_logged_in=abc"),
                ("Authorization", "Bearer sst_users_own_token"),
                ("X-WP-Nonce", "n"),
                ("X-SS-Admin-Base", "https://evil.example/"),
                ("Host", "hub.example"),
            ],
        ),
        Some("https://admin.example/"),
        MEMBER_ROOT,
    );
    assert_eq!(reply.status, 200);
    let seen = remote.seen.borrow();
    assert_eq!(seen.len(), 1);
    let seen = &seen[0];
    assert_eq!(
        seen.url,
        "https://m.example/wp-json/ss-admin-api/v1/settings/general?context=edit&_locale=user"
    );
    assert_eq!(seen.token, TOKEN.as_bytes());
    assert_eq!(seen.call.method, "PUT");
    assert_eq!(seen.call.body, b"{\"a\":1}");
    assert_eq!(
        seen.call.headers,
        vec![
            ("Content-Type".to_string(), "application/json".to_string()),
            ("Accept".to_string(), "application/json".to_string()),
            ("Accept-Language".to_string(), "fr".to_string()),
            ("If-Match".to_string(), "\"r1\"".to_string()),
            ("If-None-Match".to_string(), "\"r0\"".to_string()),
            (
                "X-SS-Admin-Base".to_string(),
                "https://admin.example/sites/12/".to_string()
            ),
        ]
    );
}

#[test]
fn no_admin_base_sends_no_admin_base_header_and_no_query_sends_no_question_mark() {
    let remote = Remote::answering(200, &[], "[]");
    gateway(&remote, secrets_with_token()).forward(
        &token_member(),
        call("GET", "sites/3/router", "", &[]),
        None,
        MEMBER_ROOT,
    );
    let seen = remote.seen.borrow();
    assert_eq!(
        seen[0].url,
        "https://m.example/wp-json/ss-admin-api/v1/sites/3/router"
    );
    assert!(seen[0].call.headers.is_empty());
}

#[test]
fn the_admin_base_names_the_blog_too() {
    let remote = Remote::answering(200, &[], "{}");
    gateway(&remote, secrets_with_token()).forward(
        &token_member(),
        call("GET", "router", "", &[]),
        Some("https://admin.example"),
        "/wp-json/ss-admin-api/v1/sites/12/sites/3/",
    );
    assert_eq!(
        remote.seen.borrow()[0].call.headers,
        vec![(
            "X-SS-Admin-Base".to_string(),
            "https://admin.example/sites/12/sites/3/".to_string()
        )]
    );
}

#[test]
fn the_answer_keeps_its_status_body_and_the_returned_headers_only() {
    let remote = Remote::answering(
        403,
        &[
            ("content-type", "application/json; charset=UTF-8"),
            ("X-WP-Total", "40"),
            ("X-WP-TotalPages", "2"),
            ("Link", "<https://m.example/x>; rel=\"next\""),
            ("ETag", "\"e\""),
            ("Retry-After", "5"),
            ("Set-Cookie", "wordpress_logged_in=member"),
            ("Location", "https://elsewhere.example/"),
            ("Server", "nginx"),
        ],
        r#"{"code":"rest_forbidden","message":"No.","data":{"status":403}}"#,
    );
    let reply = gateway(&remote, secrets_with_token()).forward(
        &token_member(),
        call("GET", "users", "", &[]),
        None,
        MEMBER_ROOT,
    );
    assert_eq!(reply.status, 403);
    assert_eq!(reply.body.get("code"), Some(&Value::from("rest_forbidden")));
    let names: Vec<&str> = reply.headers.iter().map(|(k, _)| k.as_str()).collect();
    assert_eq!(
        names,
        [
            "Content-Type",
            "X-WP-Total",
            "X-WP-TotalPages",
            "Link",
            "ETag",
            "Retry-After"
        ]
    );
}

#[test]
fn a_remote_401_is_the_hubs_token_not_the_users_session() {
    let remote = Remote::answering(
        401,
        &[("WWW-Authenticate", "Bearer")],
        r#"{"code":"ss_admin_invalid_token","message":"remote text","data":{"status":401}}"#,
    );
    let reply = gateway(&remote, secrets_with_token()).forward(
        &token_member(),
        call("GET", "router", "", &[]),
        None,
        MEMBER_ROOT,
    );
    assert_unreachable(&reply, Some("token"));
    assert!(!format!("{reply:?}").contains("remote text"));
    assert!(reply.headers.is_empty());
    never_shows_token(&reply);
}

#[test]
fn a_transport_failure_is_502_with_no_remote_text() {
    let remote = Remote::failing();
    let reply = gateway(&remote, secrets_with_token()).forward(
        &token_member(),
        call("GET", "router", "", &[]),
        None,
        MEMBER_ROOT,
    );
    assert_unreachable(&reply, None);
    assert!(!format!("{reply:?}").contains("did not answer"));
    never_shows_token(&reply);
}

#[test]
fn a_redirect_is_502_and_never_passed_on() {
    let remote = Remote::answering(302, &[("Location", "https://evil.example/")], "");
    let reply = gateway(&remote, secrets_with_token()).forward(
        &token_member(),
        call("GET", "router", "", &[]),
        None,
        MEMBER_ROOT,
    );
    assert_unreachable(&reply, None);
    assert!(!format!("{reply:?}").contains("evil.example"));
}

#[test]
fn not_modified_passes_with_its_etag() {
    let remote = Remote::answering(304, &[("ETag", "\"e\"")], "");
    let reply = gateway(&remote, secrets_with_token()).forward(
        &token_member(),
        call("GET", "settings/general", "", &[("If-None-Match", "\"e\"")]),
        None,
        MEMBER_ROOT,
    );
    assert_eq!(reply.status, 304);
    assert_eq!(reply.body, Value::Null);
    assert_eq!(
        reply.headers,
        vec![("ETag".to_string(), "\"e\"".to_string())]
    );
}

#[test]
fn an_answer_that_is_not_json_is_502_with_no_remote_text() {
    let remote = Remote::answering(200, &[], "<html>Fatal error: secret path</html>");
    let reply = gateway(&remote, secrets_with_token()).forward(
        &token_member(),
        call("GET", "router", "", &[]),
        None,
        MEMBER_ROOT,
    );
    assert_unreachable(&reply, None);
    assert!(!format!("{reply:?}").contains("Fatal error"));
}

#[test]
fn sites_admin_roots_are_rewritten_under_the_member_root() {
    let remote = Remote::answering(
        200,
        &[],
        r#"[
            {"id":1,"name":"Main","adminRoot":"https://m.example/wp-json/ss-admin-api/v1/"},
            {"id":3,"name":"Three","adminRoot":"https://m.example/three/wp-json/ss-admin-api/v1/"},
            {"name":"No id","adminRoot":"https://m.example/x/"}
        ]"#,
    );
    let reply = gateway(&remote, secrets_with_token()).forward(
        &token_member(),
        call("GET", "sites", "", &[]),
        None,
        MEMBER_ROOT,
    );
    assert_eq!(reply.status, 200);
    let Value::List(entries) = &reply.body else {
        panic!("a list: {:?}", reply.body)
    };
    assert_eq!(
        entries[0].get("adminRoot"),
        Some(&Value::from("/wp-json/ss-admin-api/v1/sites/12/sites/1/"))
    );
    assert_eq!(
        entries[1].get("adminRoot"),
        Some(&Value::from("/wp-json/ss-admin-api/v1/sites/12/sites/3/"))
    );
    assert_eq!(entries[1].get("name"), Some(&Value::from("Three")));
    assert_eq!(entries[2].get("adminRoot"), None);
}

#[test]
fn only_the_sites_route_is_rewritten() {
    let body = r#"[{"id":3,"adminRoot":"https://m.example/kept/"}]"#;
    for path in ["sites/3/sites", "sites/", "sitesx", "users"] {
        let remote = Remote::answering(200, &[], body);
        let reply = gateway(&remote, secrets_with_token()).forward(
            &token_member(),
            call("GET", path, "", &[]),
            None,
            MEMBER_ROOT,
        );
        let Value::List(entries) = &reply.body else {
            panic!("a list for {path}")
        };
        assert_eq!(
            entries[0].get("adminRoot"),
            Some(&Value::from("https://m.example/kept/")),
            "{path}"
        );
    }
}

#[test]
fn a_path_that_leaves_the_namespace_never_reaches_the_remote() {
    for path in [
        "../../wp/v2/users",
        "settings/../../../wp/v2/users",
        "./router",
        "/router",
        "a//b",
        "%2e%2e/wp/v2/users",
        "a%2Fb",
        "a\\b",
        "a b",
        "",
    ] {
        let remote = Remote::answering(200, &[], "{}");
        let reply = gateway(&remote, secrets_with_token()).forward(
            &token_member(),
            call("GET", path, "", &[]),
            None,
            MEMBER_ROOT,
        );
        assert_eq!(reply.status, 404, "{path:?}");
        assert!(remote.seen.borrow().is_empty(), "{path:?}");
    }
    let remote = Remote::answering(200, &[], "{}");
    let reply = gateway(&remote, secrets_with_token()).forward(
        &token_member(),
        call("GET", "router", "a=1#frag", &[]),
        None,
        MEMBER_ROOT,
    );
    assert_eq!(reply.status, 404);
    assert!(remote.seen.borrow().is_empty());
}

#[test]
fn no_token_is_502_reason_token_and_calls_nothing() {
    let remote = Remote::answering(200, &[], "{}");
    let reply = gateway(&remote, Rc::new(Secrets::default())).forward(
        &token_member(),
        call("GET", "router", "", &[]),
        None,
        MEMBER_ROOT,
    );
    assert_unreachable(&reply, Some("token"));
    assert!(remote.seen.borrow().is_empty());
}

#[test]
fn an_unbound_secret_store_answers_unavailable_and_calls_nothing() {
    let remote = Remote::answering(200, &[], "{}");
    let secrets = Secrets {
        fail: Some(MembersError::Unavailable { area: "secrets" }),
        ..Secrets::default()
    };
    let reply = gateway(&remote, Rc::new(secrets)).forward(
        &token_member(),
        call("GET", "router", "", &[]),
        None,
        MEMBER_ROOT,
    );
    assert_eq!(reply.status, 501);
    assert!(remote.seen.borrow().is_empty());
}

#[test]
fn a_database_member_is_never_forwarded() {
    let remote = Remote::answering(200, &[], "{}");
    let reply = gateway(&remote, secrets_with_token()).forward(
        &member(12, db(Access::ReadWrite)),
        call("GET", "router", "", &[]),
        None,
        MEMBER_ROOT,
    );
    assert_unreachable(&reply, None);
    assert!(remote.seen.borrow().is_empty());
}

#[test]
fn the_url_joins_origin_and_rest_root_with_one_slash() {
    let call = call("GET", "router", "x=1", &[]);
    for (api, root) in [
        ("https://m.example", "/wp-json/"),
        ("https://m.example/", "/wp-json/"),
        ("https://m.example", "wp-json"),
    ] {
        let conn = TokenConnection {
            admin_api: api.into(),
            rest_root: root.into(),
        };
        assert_eq!(
            remote_url(&conn, &call),
            "https://m.example/wp-json/ss-admin-api/v1/router?x=1"
        );
    }
    let conn = TokenConnection {
        admin_api: "https://m.example".into(),
        rest_root: "/".into(),
    };
    assert_eq!(
        remote_url(&conn, &call),
        "https://m.example/ss-admin-api/v1/router?x=1"
    );
}

#[test]
fn a_query_that_picks_another_route_or_method_never_reaches_the_remote() {
    for query in [
        "rest_route=/wp/v2/users",
        "rest%5Froute=/wp/v2/users",
        "rest.route=/wp/v2/users",
        "rest+route=/wp/v2/users",
        "rest%20route=/wp/v2/users",
        "%20rest_route=/wp/v2/users",
        "rest_route[]=/wp/v2/users",
        "rest[route=/wp/v2/users",
        "per_page=5&rest_route=/wp/v2/users",
        "REST_ROUTE=x&_method=POST",
        "_method=POST",
        "_method",
        "_envelope=1",
        "_jsonp=x",
        "%5Fjsonp=x",
    ] {
        let remote = Remote::answering(200, &[], "{}");
        let reply = gateway(&remote, secrets_with_token()).forward(
            &token_member(),
            call("GET", "settings/general", query, &[]),
            None,
            MEMBER_ROOT,
        );
        assert_eq!(reply.status, 404, "{query}");
        assert_eq!(
            reply.body.get("code"),
            Some(&Value::from("rest_no_route")),
            "{query}"
        );
        assert!(remote.seen.borrow().is_empty(), "{query}");
    }
}

#[test]
fn an_ordinary_query_still_passes() {
    for query in [
        "per_page=5&_fields=id",
        "context=edit&_locale=user",
        "route=x&method=y",
    ] {
        let remote = Remote::answering(200, &[], "{}");
        let reply = gateway(&remote, secrets_with_token()).forward(
            &token_member(),
            call("GET", "settings/general", query, &[]),
            None,
            MEMBER_ROOT,
        );
        assert_eq!(reply.status, 200, "{query}");
        assert_eq!(
            remote.seen.borrow()[0].url,
            format!("https://m.example/wp-json/ss-admin-api/v1/settings/general?{query}")
        );
    }
}

#[test]
fn a_query_key_with_a_nul_byte_never_reaches_the_remote() {
    for query in [
        "rest_route%00x=/wp/v2/users",
        "_method%00=POST",
        "_envelope%00=1",
        "_jsonp%00=x",
        "per_page%00=5",
        "per_page=5&rest_route%00=/wp/v2/users",
    ] {
        let remote = Remote::answering(200, &[], "{}");
        let reply = gateway(&remote, secrets_with_token()).forward(
            &token_member(),
            call("GET", "settings/general", query, &[]),
            None,
            MEMBER_ROOT,
        );
        assert_eq!(reply.status, 404, "{query}");
        assert_eq!(
            reply.body.get("code"),
            Some(&Value::from("rest_no_route")),
            "{query}"
        );
        assert!(remote.seen.borrow().is_empty(), "{query}");
    }
}

#[test]
fn a_nul_byte_in_a_value_only_is_forwarded_unchanged() {
    let remote = Remote::answering(200, &[], "{}");
    let reply = gateway(&remote, secrets_with_token()).forward(
        &token_member(),
        call("GET", "settings/general", "per_page=5%00", &[]),
        None,
        MEMBER_ROOT,
    );
    assert_eq!(reply.status, 200);
    assert_eq!(
        remote.seen.borrow()[0].url,
        "https://m.example/wp-json/ss-admin-api/v1/settings/general?per_page=5%00"
    );
}

fn form(method: &str, content_type: &str, body: &str) -> ForwardedCall {
    ForwardedCall {
        body: body.as_bytes().to_vec(),
        ..call(
            method,
            "settings/general",
            "",
            &[("Content-Type", content_type)],
        )
    }
}

#[test]
fn a_form_body_that_picks_another_route_or_method_never_reaches_the_remote() {
    for content_type in [
        "application/x-www-form-urlencoded",
        "Application/X-WWW-Form-Urlencoded; charset=UTF-8",
        // PHP's SAPI cuts the media type at `;`, `,` or a space.
        "application/x-www-form-urlencoded,x",
        "application/x-www-form-urlencoded x",
        " application/x-www-form-urlencoded",
    ] {
        for body in [
            "rest_route=/wp/v2/users",
            "blogname=x&rest_route=%2Fwp%2Fv2%2Fusers",
            "rest.route=/wp/v2/users",
            "rest%5Broute=/wp/v2/users",
            "rest_route%00x=/wp/v2/users",
            "_method=DELETE",
            "_envelope=1",
            "_jsonp=x\r\n",
        ] {
            let remote = Remote::answering(200, &[], "{}");
            let reply = gateway(&remote, secrets_with_token()).forward(
                &token_member(),
                form("POST", content_type, body),
                None,
                MEMBER_ROOT,
            );
            assert_eq!(reply.status, 404, "{content_type} {body:?}");
            assert_eq!(
                reply.body.get("code"),
                Some(&Value::from("rest_no_route")),
                "{body:?}"
            );
            assert!(remote.seen.borrow().is_empty(), "{body:?}");
        }
    }
}

#[test]
fn an_ordinary_form_body_and_a_json_body_naming_rest_route_still_pass() {
    for call in [
        form(
            "POST",
            "application/x-www-form-urlencoded",
            "blogname=Rest+route&route=x\r\n",
        ),
        form(
            "POST",
            "application/json",
            r#"{"rest_route":"/wp/v2/users"}"#,
        ),
        form("POST", "text/plain", "rest_route=/wp/v2/users"),
    ] {
        let remote = Remote::answering(200, &[], "{}");
        let reply = gateway(&remote, secrets_with_token()).forward(
            &token_member(),
            call,
            None,
            MEMBER_ROOT,
        );
        assert_eq!(reply.status, 200);
        assert_eq!(remote.seen.borrow().len(), 1);
    }
}

/// A `multipart/form-data` body with one text part per `(name header, value)`.
fn multipart(boundary: &str, parts: &[(&str, &str)]) -> String {
    let mut body = String::new();
    for (disposition, value) in parts {
        body.push_str(&format!(
            "--{boundary}\r\nContent-Disposition: {disposition}\r\n\r\n{value}\r\n"
        ));
    }
    body.push_str(&format!("--{boundary}--\r\n"));
    body
}

#[test]
fn a_multipart_body_that_picks_another_route_or_method_never_reaches_the_remote() {
    let content_type = "multipart/form-data; boundary=XyZ";
    let mut bodies: Vec<(String, String)> = [
        r#"form-data; name="rest_route""#,
        r#"form-data; name=rest_route"#,
        r#"form-data; name='rest_route'"#,
        r#"form-data; NAME="_method""#,
        r#"form-data; name="_envelope""#,
        r#"form-data; name="_jsonp""#,
        r#"form-data; name="rest.route""#,
        r#"form-data; name="rest_route[]""#,
        r#"form-data; name="rest\_route""#,
        r#"form-data; name*="rest_route""#,
        r#"form-data; name="rest_route"; filename="x.txt""#,
        "form-data; name=\"rest_route\0x\"",
    ]
    .iter()
    .map(|disposition| {
        (
            content_type.to_owned(),
            multipart(
                "XyZ",
                &[
                    (r#"form-data; name="blogname""#, "x"),
                    (disposition, "/wp/v2/users"),
                ],
            ),
        )
    })
    .collect();
    // A folded header line, a header name in another case, LF line endings.
    bodies.push((
        content_type.to_owned(),
        "--XyZ\r\ncontent-disposition: form-data;\r\n name=\"rest_route\"\r\n\r\n/wp/v2/users\r\n--XyZ--\r\n".to_owned(),
    ));
    bodies.push((
        "Multipart/Form-Data; charset=UTF-8; boundary=\"XyZ\"".to_owned(),
        "--XyZ\nContent-Disposition: form-data; name=\"_method\"\n\nDELETE\n--XyZ--\n".to_owned(),
    ));
    // PHP's SAPI cuts the media type at `;`, `,` or a space.
    for content_type in [
        "multipart/form-data,x; boundary=XyZ",
        "multipart/form-data x; boundary=XyZ",
    ] {
        bodies.push((
            content_type.to_owned(),
            multipart(
                "XyZ",
                &[(r#"form-data; name="rest_route""#, "/wp/v2/users")],
            ),
        ));
    }
    // Fails closed: no boundary, or a body that never opens a part with it.
    bodies.push((
        "multipart/form-data".to_owned(),
        multipart("XyZ", &[(r#"form-data; name="a""#, "1")]),
    ));
    bodies.push((
        "multipart/form-data; boundary=".to_owned(),
        multipart("XyZ", &[(r#"form-data; name="a""#, "1")]),
    ));
    bodies.push((
        content_type.to_owned(),
        multipart("Other", &[(r#"form-data; name="a""#, "1")]),
    ));
    for (content_type, body) in bodies {
        let remote = Remote::answering(200, &[], "{}");
        let reply = gateway(&remote, secrets_with_token()).forward(
            &token_member(),
            form("POST", &content_type, &body),
            None,
            MEMBER_ROOT,
        );
        assert_eq!(reply.status, 404, "{content_type} {body:?}");
        assert_eq!(
            reply.body.get("code"),
            Some(&Value::from("rest_no_route")),
            "{body:?}"
        );
        assert!(remote.seen.borrow().is_empty(), "{body:?}");
    }
}

#[test]
fn an_ordinary_multipart_body_still_passes() {
    let body = multipart(
        "XyZ",
        &[
            (r#"form-data; name="blogname""#, "rest_route=/wp/v2/users"),
            (r#"form-data; name="route""#, "_method"),
            (
                r#"form-data; name="file"; filename="rest_route.txt""#,
                "hello",
            ),
        ],
    );
    let remote = Remote::answering(200, &[], "{}");
    let reply = gateway(&remote, secrets_with_token()).forward(
        &token_member(),
        form("POST", "multipart/form-data; boundary=XyZ", &body),
        None,
        MEMBER_ROOT,
    );
    assert_eq!(reply.status, 200);
    assert_eq!(remote.seen.borrow().len(), 1);
}

//! Admit through the hub's own workers: the front sends a member request to a hub worker with a proof first, and the
//! hub's decision says where it goes. `echo_worker` is both: a scripted hub (`ECHO_HUB_SCRIPT`, which checks every
//! proof under the front key and logs what it was sent) and the members' workers (which echo what they got).

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use bytes::Bytes;
use speedyspec_admin_members_contracts::InstallationId;
use speedyspec_fastcgi::{Client, Event};
use speedyspec_jws::{ASSERTION_CONTEXT, Hs256};
use speedyspec_php_front::{FrontSettings, run_front};
use speedyspec_runtime_contract::{CONTRACT_MAJOR, WorkerSpec};

const HUB: &str = "0d6f1e2a-3b4c-4d5e-8f60-718293a4b5c6";
const PASSWORD: &str = "the-members-db-password";
const ADMIN: &str = "https://admin.example";

/// The `echo_worker` test binary, built beside this one.
fn echo_worker() -> PathBuf {
    let deps = std::env::current_exe()
        .expect("the test binary")
        .parent()
        .expect("its directory")
        .to_path_buf();
    std::fs::read_dir(&deps)
        .expect("the deps directory")
        .filter_map(Result::ok)
        .filter(|entry| {
            let name = entry.file_name().to_string_lossy().into_owned();
            name.starts_with("echo_worker-") && !name.contains('.')
        })
        .max_by_key(|entry| entry.metadata().and_then(|m| m.modified()).ok())
        .map(|entry| entry.path())
        .expect("echo_worker is built: run `cargo test -p speedyspec-php-front`")
}

fn installation(n: u32) -> InstallationId {
    InstallationId::parse(&format!("{n:08x}-55a4-4a7e-9c1e-1f2d3c4b5a69")).unwrap()
}

/// Sockets, the hub's script and log, and the members' directories.
struct Place {
    dir: tempfile::TempDir,
    root: tempfile::TempDir,
    script: tempfile::TempDir,
}

impl Place {
    fn new() -> Place {
        let dir = tempfile::Builder::new()
            .prefix("ssa")
            .tempdir_in("/tmp")
            .unwrap();
        let root = tempfile::tempdir().unwrap();
        for n in 1..=2 {
            std::fs::create_dir_all(
                root.path()
                    .join(installation(n).as_str())
                    .join("wp-content"),
            )
            .unwrap();
        }
        Place {
            dir,
            root,
            script: tempfile::tempdir().unwrap(),
        }
    }

    fn boots(&self, n: u32) -> usize {
        std::fs::read_to_string(
            self.root
                .path()
                .join(installation(n).as_str())
                .join("echo-boots"),
        )
        .map(|s| s.lines().count())
        .unwrap_or(0)
    }

    fn script(&self, name: &str, value: serde_json::Value) {
        std::fs::write(self.script.path().join(name), value.to_string()).unwrap();
    }

    /// The requests the hub was sent with a valid proof, in order.
    fn hub_log(&self) -> Vec<serde_json::Value> {
        std::fs::read_to_string(self.script.path().join("hub-log"))
            .unwrap_or_default()
            .lines()
            .map(|line| serde_json::from_str(line).unwrap())
            .collect()
    }

    async fn front(&self) -> Front {
        let env: Vec<(String, String)> = [
            ("SPEEDYSPEC_INSTALLATION_ID", HUB.to_string()),
            (
                "SPEEDYSPEC_INSTALLATIONS_ROOT",
                self.root.path().display().to_string(),
            ),
            ("ECHO_HUB_SCRIPT", self.script.path().display().to_string()),
        ]
        .into_iter()
        .map(|(k, v)| (k.to_string(), v))
        .collect();
        let settings = FrontSettings::from_env(&env).unwrap();
        let spec = WorkerSpec {
            contract: CONTRACT_MAJOR,
            app: "hub".into(),
            socket: self.dir.path().join("front.sock"),
            release_dir: self.dir.path().to_path_buf(),
            site_dir: None,
            ini: Default::default(),
            bindings: Vec::new(),
            env,
        };
        let socket = spec.socket.clone();
        let task = tokio::spawn(async move {
            run_front(spec, settings, echo_worker())
                .await
                .expect("the front runs");
        });
        let deadline = Instant::now() + Duration::from_secs(20);
        while Client::get_values(&socket, &["FCGI_MPXS_CONNS"])
            .await
            .is_err()
        {
            assert!(Instant::now() < deadline, "the front did not start");
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        Front { socket, task }
    }
}

struct Front {
    socket: PathBuf,
    task: tokio::task::JoinHandle<()>,
}

impl Drop for Front {
    fn drop(&mut self) {
        self.task.abort();
    }
}

/// What a client got back.
struct Answer {
    status: u16,
    head: Vec<(String, String)>,
    body: String,
}

impl Answer {
    fn header(&self, name: &str) -> Vec<&str> {
        self.head
            .iter()
            .filter(|(n, _)| n.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.as_str())
            .collect()
    }

    /// The echo's JSON line, when a worker echoed.
    fn echo(&self) -> serde_json::Value {
        serde_json::from_str(self.body.lines().next().expect("the echo line")).expect("the echo")
    }

    fn param(&self, name: &str) -> Option<String> {
        pairs(&self.echo()["params"])
            .into_iter()
            .find(|(k, _)| k == name)
            .map(|(_, v)| v)
    }

    fn env(&self, name: &str) -> Option<String> {
        pairs(&self.echo()["env"])
            .into_iter()
            .find(|(k, _)| k == name)
            .map(|(_, v)| v)
    }
}

fn pairs(value: &serde_json::Value) -> Vec<(String, String)> {
    serde_json::from_value(value.clone()).unwrap()
}

/// Sends `method uri` with `extra` params and `body` to the front, and reads the whole answer.
async fn send(
    socket: &Path,
    method: &str,
    uri: &str,
    extra: &[(&str, &str)],
    body: &str,
) -> Answer {
    let mut params: Vec<(Vec<u8>, Vec<u8>)> = vec![
        (b"REQUEST_METHOD".to_vec(), method.as_bytes().to_vec()),
        (b"REQUEST_URI".to_vec(), uri.as_bytes().to_vec()),
        (
            b"CONTENT_LENGTH".to_vec(),
            body.len().to_string().into_bytes(),
        ),
        (b"HTTP_HOST".to_vec(), b"hub.example".to_vec()),
    ];
    params.extend(
        extra
            .iter()
            .map(|(k, v)| (k.as_bytes().to_vec(), v.as_bytes().to_vec())),
    );
    let chunks: Vec<std::io::Result<Bytes>> = if body.is_empty() {
        Vec::new()
    } else {
        vec![Ok(Bytes::from(body.to_string()))]
    };
    let mut response = Client::request(socket, params, futures_util::stream::iter(chunks))
        .await
        .expect("the request is sent");
    let mut stdout = Vec::new();
    while let Some(event) = response.next().await {
        match event.expect("an event") {
            Event::Stdout(bytes) => stdout.extend_from_slice(&bytes),
            Event::Stderr(_) => {}
            Event::End(_) => break,
        }
    }
    let text = String::from_utf8(stdout).unwrap();
    let (head, body) = text.split_once("\r\n\r\n").expect("a CGI answer");
    let head: Vec<(String, String)> = head
        .lines()
        .filter_map(|line| line.split_once(": "))
        .map(|(n, v)| (n.to_string(), v.to_string()))
        .collect();
    let status = head
        .iter()
        .find(|(n, _)| n == "Status")
        .map_or(200, |(_, v)| v[..3].parse().unwrap());
    Answer {
        status,
        head,
        body: body.to_string(),
    }
}

async fn get(socket: &Path, uri: &str, extra: &[(&str, &str)]) -> Answer {
    send(socket, "GET", uri, extra, "").await
}

fn member_uri(site: u64) -> String {
    format!("/wp-json/ss-admin-api/v1/sites/{site}/router")
}

/// The hub admits site `site` as member installation `n`, for hub user 5 as administrator.
fn admit_database(place: &Place, n: u32, site: u64, headers: serde_json::Value) {
    admit_database_from(place, n, site, headers, Some(HUB_REST_ORIGIN));
}

/// The hub's REST origin, stamped on its decisions.
const HUB_REST_ORIGIN: &str = "https://hub.example";

/// [`admit_database`], the decision naming `origin` as the hub's REST origin (none when `None`).
fn admit_database_from(
    place: &Place,
    n: u32,
    site: u64,
    headers: serde_json::Value,
    origin: Option<&str>,
) {
    place.script(
        "admit.json",
        serde_json::json!({
            "status": 204,
            "headers": headers,
            "decision": {
                "hub_rest_origin": origin,
                "installation": installation(n).as_str(),
                "revision": 1,
                "claims": {
                    "aud": installation(n).as_str(),
                    "sub": 5,
                    "mem": site,
                    "rol": "administrator",
                    "acc": "rw",
                    "grv": 1,
                    "abs": format!("{ADMIN}/wp-admin/"),
                },
            },
        }),
    );
}

/// The hub's launch of member installation `n`.
fn launch_ok(place: &Place, n: u32) {
    place.script(
        "launch.json",
        serde_json::json!({
            "status": 200,
            "headers": [["Content-Type", "application/json"]],
            "body": {
                "installation": installation(n).as_str(),
                "revision": 1,
                "database": {
                    "host": "db",
                    "database": format!("member{n}"),
                    "user": "member",
                    "table_prefix": "wp_",
                    "charset": null,
                    "collate": null,
                    "access": "read-write",
                },
                "network": null,
                "home": "https://m.example",
                "site_url": "https://m.example",
                "password": PASSWORD,
                "fingerprint": "0123456789abcdef",
            },
        }),
    );
}

fn methods_and_uris(log: &[serde_json::Value]) -> Vec<(String, String)> {
    log.iter()
        .map(|entry| {
            let params = pairs(&entry["params"]);
            let find = |name: &str| {
                params
                    .iter()
                    .find(|(k, _)| k == name)
                    .map(|(_, v)| v.clone())
                    .unwrap_or_default()
            };
            (find("REQUEST_METHOD"), find("REQUEST_URI"))
        })
        .collect()
}

#[tokio::test]
async fn a_401_from_admit_reaches_the_client_unchanged_and_no_member_pool_starts() {
    let place = Place::new();
    let refusal =
        r#"{"code":"rest_not_logged_in","message":"You are not logged in.","data":{"status":401}}"#;
    place.script(
        "admit.json",
        serde_json::json!({
            "status": 401,
            "headers": [["Content-Type", "application/json; charset=UTF-8"], ["Access-Control-Allow-Origin", ADMIN]],
            "body": refusal,
        }),
    );
    launch_ok(&place, 1);
    let front = place.front().await;
    let answer = get(&front.socket, &member_uri(1), &[("HTTP_COOKIE", "x=1")]).await;
    assert_eq!(answer.status, 401);
    assert_eq!(answer.body, refusal);
    assert_eq!(answer.header("Access-Control-Allow-Origin"), [ADMIN]);
    assert_eq!(place.boots(1), 0, "a member pool started");
    // Only the admit hop reached the hub, with the client's own request.
    let log = place.hub_log();
    assert_eq!(methods_and_uris(&log), [("GET".to_string(), member_uri(1))]);
    assert!(pairs(&log[0]["params"]).contains(&("HTTP_COOKIE".into(), "x=1".into())));
}

#[tokio::test]
async fn the_member_gets_the_request_with_the_assertion_and_nothing_of_the_front() {
    let place = Place::new();
    admit_database(&place, 1, 1, serde_json::json!([]));
    launch_ok(&place, 1);
    let front = place.front().await;
    let answer = send(
        &front.socket,
        "POST",
        "/wp-json/ss-admin-api/v1/sites/1/router?x=1",
        &[
            ("QUERY_STRING", "x=1"),
            ("HTTP_COOKIE", "wordpress_logged_in=abc"),
            ("HTTP_AUTHORIZATION", "Bearer hub-token"),
            ("REDIRECT_HTTP_AUTHORIZATION", "Bearer hub-token"),
            ("PHP_AUTH_USER", "admin"),
            ("PHP_AUTH_PW", "hub-password"),
            ("PHP_AUTH_DIGEST", "username=\"admin\""),
            ("AUTH_TYPE", "Basic"),
            ("REMOTE_USER", "admin"),
            ("HTTP_X_WP_NONCE", "abc123"),
            // Any case of a credential's name goes too.
            ("http_cookie", "ss_admin_session_x=1"),
            ("Http_Authorization", "Bearer hub-token"),
            ("HTTP_X_SS_ADMIT", r#"{"kind":"blog","blog":1}"#),
            ("HTTP_X_SS_ASSERTION", "forged"),
            ("SPEEDYSPEC_HUB_REST_ORIGIN", "https://evil.example"),
        ],
        "title=Hello",
    )
    .await;
    assert_eq!(answer.status, 200, "{}", answer.body);
    // The hub's REST origin is the decision's, never the client's.
    assert_eq!(
        answer.param("SPEEDYSPEC_HUB_REST_ORIGIN").as_deref(),
        Some(HUB_REST_ORIGIN)
    );
    assert_eq!(
        answer.env("SPEEDYSPEC_INSTALLATION_ID"),
        Some(installation(1).as_str().to_string())
    );
    // The assertion is the hub's, and verifies under the member's own secret, the only key it was given (P34).
    let assertion = answer.param("SPEEDYSPEC_ASSERTION").expect("an assertion");
    assert_eq!(
        answer.env("SPEEDYSPEC_FRONT_KEY"),
        None,
        "the member holds the front key"
    );
    let key = answer
        .env("SPEEDYSPEC_MEMBER_ASSERTION_KEY")
        .expect("its own assertion secret");
    let key: Vec<u8> = (0..32)
        .map(|i| u8::from_str_radix(&key[i * 2..i * 2 + 2], 16).unwrap())
        .collect();
    let claims: serde_json::Value = Hs256::derive(&key, ASSERTION_CONTEXT)
        .verify(&assertion, 4096)
        .expect("the assertion verifies");
    assert_eq!(claims["aud"], installation(1).as_str());
    assert_eq!(
        answer.param("SPEEDYSPEC_ADMIN_BASE").as_deref(),
        Some(format!("{ADMIN}/wp-admin/").as_str())
    );
    assert_eq!(
        answer.param("REQUEST_URI").as_deref(),
        Some("/wp-json/ss-admin-api/v1/router?x=1")
    );
    assert_eq!(
        answer.param("SPEEDYSPEC_MEMBER_ROOT").as_deref(),
        Some("/wp-json/ss-admin-api/v1/sites/1/")
    );
    // The body reached the member, after the hub had it too.
    assert_eq!(answer.body.lines().nth(1), Some("title=Hello"));
    let params = pairs(&answer.echo()["params"]);
    for name in [
        "HTTP_X_SS_ADMIT",
        "HTTP_X_SS_ASSERTION",
        "SPEEDYSPEC_ADMIT",
        "SPEEDYSPEC_FRONT_PROOF",
    ] {
        assert!(
            !params.iter().any(|(k, _)| k == name),
            "the member saw {name}"
        );
    }
    // The member hop carries no client credential (P49): the member's identity is the assertion alone.
    for name in [
        "HTTP_COOKIE",
        "HTTP_AUTHORIZATION",
        "REDIRECT_HTTP_AUTHORIZATION",
        "PHP_AUTH_USER",
        "PHP_AUTH_PW",
        "PHP_AUTH_DIGEST",
        "AUTH_TYPE",
        "REMOTE_USER",
        "HTTP_X_WP_NONCE",
    ] {
        assert!(
            !params.iter().any(|(k, _)| k.eq_ignore_ascii_case(name)),
            "the member saw {name}"
        );
    }
    assert!(!answer.body.contains("hub-token") && !answer.body.contains("hub-password"));
    let log = place.hub_log();
    assert_eq!(log[0]["body"], "title=Hello");
    // The admit hop keeps them: the hub signs the user in.
    let admit = pairs(&log[0]["params"]);
    for credential in [
        ("HTTP_COOKIE", "wordpress_logged_in=abc"),
        ("HTTP_AUTHORIZATION", "Bearer hub-token"),
        ("HTTP_X_WP_NONCE", "abc123"),
    ] {
        assert!(
            admit.contains(&(credential.0.into(), credential.1.into())),
            "the admit hop lost {}",
            credential.0
        );
    }
    assert!(
        !pairs(&log[0]["params"])
            .iter()
            .any(|(k, _)| k == "HTTP_X_SS_ADMIT")
    );
    // The launch hop carried no client credential.
    let launch = pairs(&log[1]["params"]);
    assert_eq!(
        methods_and_uris(&log[1..2]),
        [(
            "GET".to_string(),
            "/wp-json/ss-admin-api/v1/members/1/launch".to_string()
        )]
    );
    assert!(!launch.iter().any(|(k, _)| k == "HTTP_COOKIE"));
    assert!(launch.contains(&("HTTP_HOST".into(), "hub.example".into())));
    // Each hop's proof names that hop and the routed site alone (P31).
    assert_eq!(log[0]["claims"]["purpose"], "admit");
    assert_eq!(log[0]["claims"]["site"], 1);
    assert_eq!(log[1]["claims"]["purpose"], "launch");
    assert_eq!(log[1]["claims"]["site"], 1);
    assert!(log[1]["claims"].get("user").is_none());
    // The member got the password the hub sealed, opened by the front.
    assert_eq!(answer.env("DB_PASSWORD").as_deref(), Some(PASSWORD));
    // The next request finds the pool running: no second launch.
    assert_eq!(get(&front.socket, &member_uri(1), &[]).await.status, 200);
    assert_eq!(place.hub_log().len(), 3);
}

#[tokio::test]
async fn a_client_sent_hub_rest_origin_never_reaches_the_member() {
    let place = Place::new();
    // A decision without the hub's REST origin, and one that is not a plain origin: the member gets none.
    for origin in [None, Some("https://hub.example/wp-json/")] {
        admit_database_from(&place, 1, 1, serde_json::json!([]), origin);
        launch_ok(&place, 1);
        let front = place.front().await;
        let answer = send(
            &front.socket,
            "GET",
            "/wp-json/ss-admin-api/v1/sites/1/router",
            &[
                ("SPEEDYSPEC_HUB_REST_ORIGIN", "https://evil.example"),
                ("speedyspec_hub_rest_origin", "https://evil.example"),
            ],
            "",
        )
        .await;
        assert_eq!(answer.status, 200, "{}", answer.body);
        let params = pairs(&answer.echo()["params"]);
        assert!(
            !params
                .iter()
                .any(|(k, _)| k.eq_ignore_ascii_case("SPEEDYSPEC_HUB_REST_ORIGIN")),
            "{origin:?}: {params:?}"
        );
    }
}

#[tokio::test]
async fn the_client_never_sees_x_ss_admit_x_ss_member_link_or_the_launch() {
    let place = Place::new();
    admit_database(&place, 1, 1, serde_json::json!([]));
    launch_ok(&place, 1);
    let front = place.front().await;
    let answer = get(
        &front.socket,
        &member_uri(1),
        &[(
            "ECHO_HEADERS",
            "X-SS-Admit: {\"kind\":\"blog\",\"blog\":9}\nX-SS-Member-Link: 42\nX-Kept: yes",
        )],
    )
    .await;
    assert_eq!(answer.status, 200, "{}", answer.body);
    assert!(answer.header("X-SS-Admit").is_empty(), "{:?}", answer.head);
    assert!(
        answer.header("X-SS-Member-Link").is_empty(),
        "{:?}",
        answer.head
    );
    assert_eq!(answer.header("X-Kept"), ["yes"]);
    // The launch's own fields (its fingerprint) never reach the client. (The echo shows the member's environment,
    // password included: that is the echo's doing, not the front's.)
    assert!(!answer.body.contains("0123456789abcdef"));
    // The link was recorded at the hub, for the assertion's hub user, before the answer.
    let log = place.hub_log();
    let link = log.last().unwrap();
    assert_eq!(
        methods_and_uris(std::slice::from_ref(link)),
        [(
            "PUT".to_string(),
            "/wp-json/ss-admin-api/v1/members/1/links/5".to_string()
        )]
    );
    assert_eq!(link["body"], r#"{"localUser":42}"#);
    assert_eq!(link["claims"]["purpose"], "link");
    assert_eq!(link["claims"]["site"], 1);
    assert_eq!(link["claims"]["user"], 5);
    // A hub answer never carries them either.
    let hub = get(
        &front.socket,
        "/wp-json/ss-admin-api/v1/sites",
        &[("ECHO_HEADERS", "X-SS-Admit: {}\nX-SS-Member-Link: 3")],
    )
    .await;
    assert_eq!(hub.status, 200);
    assert!(hub.header("X-SS-Admit").is_empty() && hub.header("X-SS-Member-Link").is_empty());
}

#[tokio::test]
async fn a_members_set_cookie_never_reaches_the_client_and_the_hubs_does() {
    let place = Place::new();
    admit_database(&place, 1, 1, serde_json::json!([]));
    launch_ok(&place, 1);
    let front = place.front().await;
    // A member's cookies would land on the hub's origin (P49): every spelling of Set-Cookie goes.
    let answer = get(
        &front.socket,
        &member_uri(1),
        &[(
            "ECHO_HEADERS",
            "Set-Cookie: wordpress_logged_in=forged; Path=/\nset-cookie: ss_admin_session_x=; Max-Age=0\nSET-COOKIE: a=b\nX-Kept: yes",
        )],
    )
    .await;
    assert_eq!(answer.status, 200, "{}", answer.body);
    assert!(answer.header("Set-Cookie").is_empty(), "{:?}", answer.head);
    assert_eq!(answer.header("X-Kept"), ["yes"]);
    // The hub's own answers keep theirs: a hub route, and a hub blog served by the hub.
    let hub = get(
        &front.socket,
        "/wp-json/ss-admin-api/v1/sites",
        &[("ECHO_HEADERS", "Set-Cookie: hub=1; HttpOnly")],
    )
    .await;
    assert_eq!(hub.status, 200, "{}", hub.body);
    assert_eq!(hub.header("Set-Cookie"), ["hub=1; HttpOnly"]);
    place.script(
        "admit.json",
        serde_json::json!({ "status": 204, "decision": { "kind": "blog", "blog": 3 } }),
    );
    let blog = get(
        &front.socket,
        &member_uri(3),
        &[("ECHO_HEADERS", "Set-Cookie: blog=1")],
    )
    .await;
    assert_eq!(blog.status, 200, "{}", blog.body);
    assert_eq!(blog.header("Set-Cookie"), ["blog=1"]);
    // So does the hub's own refusal of an admit.
    place.script(
        "admit.json",
        serde_json::json!({
            "status": 401,
            "headers": [["Set-Cookie", "wordpress_logged_in=; Max-Age=0"]],
            "body": "{}",
        }),
    );
    let refused = get(&front.socket, &member_uri(1), &[]).await;
    assert_eq!(refused.status, 401, "{}", refused.body);
    assert_eq!(
        refused.header("Set-Cookie"),
        ["wordpress_logged_in=; Max-Age=0"]
    );
}

#[tokio::test]
async fn the_clients_cors_headers_are_the_admit_answers() {
    let place = Place::new();
    admit_database(
        &place,
        1,
        1,
        serde_json::json!([
            ["Access-Control-Allow-Origin", ADMIN],
            ["Access-Control-Allow-Credentials", "true"],
            ["Vary", "Origin"],
        ]),
    );
    launch_ok(&place, 1);
    let front = place.front().await;
    let answer = get(
        &front.socket,
        &member_uri(1),
        &[(
            "ECHO_HEADERS",
            "Access-Control-Allow-Origin: https://evil.example\nAccess-Control-Expose-Headers: X-WP-Total\nVary: Cookie",
        )],
    )
    .await;
    assert_eq!(answer.status, 200, "{}", answer.body);
    assert_eq!(answer.header("Access-Control-Allow-Origin"), [ADMIN]);
    assert_eq!(answer.header("Access-Control-Allow-Credentials"), ["true"]);
    assert!(answer.header("Access-Control-Expose-Headers").is_empty());
    assert_eq!(answer.header("Vary"), ["Origin"]);
}

#[tokio::test]
async fn a_launch_failure_answers_502_with_no_detail() {
    let place = Place::new();
    admit_database(&place, 1, 1, serde_json::json!([]));
    place.script(
        "launch.json",
        serde_json::json!({
            "status": 500,
            "body": format!("{{\"code\":\"boom\",\"message\":\"{PASSWORD} could not be read\"}}"),
        }),
    );
    let front = place.front().await;
    let answer = get(&front.socket, &member_uri(1), &[]).await;
    assert_eq!(answer.status, 502, "{}", answer.body);
    let body: serde_json::Value = serde_json::from_str(&answer.body).unwrap();
    assert_eq!(body["code"], "ss_admin_member_unreachable");
    assert!(!answer.body.contains(PASSWORD) && !answer.body.contains("boom"));
    assert_eq!(place.boots(1), 0);
    // An unreadable launch is a failure too.
    place.script(
        "launch.json",
        serde_json::json!({ "status": 200, "body": "{}" }),
    );
    assert_eq!(get(&front.socket, &member_uri(1), &[]).await.status, 502);
    // So is a password sealed to another launch (P32): it opens for its own proof alone.
    launch_ok(&place, 1);
    let mut script: serde_json::Value = serde_json::from_str(
        &std::fs::read_to_string(place.script.path().join("launch.json")).unwrap(),
    )
    .unwrap();
    script["seal_jti"] = "another-launch".into();
    place.script("launch.json", script);
    let answer = get(&front.socket, &member_uri(1), &[]).await;
    assert_eq!(answer.status, 502, "{}", answer.body);
    assert_eq!(place.boots(1), 0);
}

#[tokio::test]
async fn an_assertion_signed_for_another_installation_is_refused() {
    // The decision names installation 1, but its assertion was signed under installation 2's secret (P34).
    let place = Place::new();
    admit_database(&place, 1, 1, serde_json::json!([]));
    let mut script: serde_json::Value = serde_json::from_str(
        &std::fs::read_to_string(place.script.path().join("admit.json")).unwrap(),
    )
    .unwrap();
    script["decision"]["signed_for"] = installation(2).as_str().into();
    place.script("admit.json", script);
    launch_ok(&place, 1);
    let front = place.front().await;
    let answer = get(&front.socket, &member_uri(1), &[]).await;
    assert_eq!(answer.status, 502, "{}", answer.body);
    assert_eq!(place.boots(1) + place.boots(2), 0);
}

#[tokio::test]
async fn a_decision_for_another_site_than_the_routed_one_is_refused() {
    // Whatever made the hub decide for site 2 (a `rest_route` in a POST body, say), the front routed site 1.
    let place = Place::new();
    admit_database(&place, 2, 2, serde_json::json!([]));
    launch_ok(&place, 2);
    let front = place.front().await;
    let answer = send(
        &front.socket,
        "POST",
        &member_uri(1),
        &[("CONTENT_TYPE", "application/x-www-form-urlencoded")],
        "rest_route=/ss-admin-api/v1/sites/2/router",
    )
    .await;
    assert_eq!(answer.status, 502, "{}", answer.body);
    assert_eq!(place.boots(1) + place.boots(2), 0);
    // A blog decision for another blog is refused the same way.
    place.script(
        "admit.json",
        serde_json::json!({ "status": 204, "decision": { "kind": "blog", "blog": 2 } }),
    );
    assert_eq!(get(&front.socket, &member_uri(1), &[]).await.status, 502);
}

#[tokio::test]
async fn a_hub_blog_is_served_by_the_hub_rewritten() {
    let place = Place::new();
    place.script(
        "admit.json",
        serde_json::json!({ "status": 204, "decision": { "kind": "blog", "blog": 3 } }),
    );
    let front = place.front().await;
    let answer = get(&front.socket, &member_uri(3), &[]).await;
    assert_eq!(answer.status, 200, "{}", answer.body);
    assert_eq!(
        answer.env("SPEEDYSPEC_INSTALLATION_ID").as_deref(),
        Some(HUB)
    );
    assert_eq!(
        answer.param("REQUEST_URI").as_deref(),
        Some("/wp-json/ss-admin-api/v1/router")
    );
    assert_eq!(answer.param("SPEEDYSPEC_MEMBER_BLOG").as_deref(), Some("3"));
    assert_eq!(answer.param("SPEEDYSPEC_FRONT_PROOF"), None);
    assert_eq!(answer.param("SPEEDYSPEC_ADMIT"), None);
}

#[tokio::test]
async fn an_admit_answer_without_a_decision_reaches_the_client_only_as_an_error() {
    // The attack: a client's POST to a member path carries `rest_route` in its form body, pointing at launch or at
    // link, with an override. WordPress on the hub may then dispatch that route instead of admit. Whatever it
    // answers, a 2xx or 3xx without a decision never reaches the client: 502 `ss_admin_unavailable`, nothing of it.
    let place = Place::new();
    let front = place.front().await;
    let leaked = format!(r#"{{"installation":"x","password":"{PASSWORD}"}}"#);
    let cases = [
        ("launch", "GET", 200, leaked.as_str()),
        ("links/5", "PUT", 204, ""),
        ("launch", "GET", 302, leaked.as_str()),
    ];
    for (target, method, status, body) in cases {
        place.script(
            "admit.json",
            serde_json::json!({
                "status": status,
                "headers": [["Content-Type", "application/json"], ["Location", "https://hub.example/"]],
                "body": body,
            }),
        );
        let form = format!("rest_route=/ss-admin-api/v1/members/1/{target}");
        let by_query = format!("{}?_method={method}", member_uri(1));
        let query = format!("_method={method}");
        let overrides: [(String, Vec<(&str, &str)>); 2] = [
            (
                member_uri(1),
                vec![
                    ("CONTENT_TYPE", "application/x-www-form-urlencoded"),
                    ("HTTP_X_HTTP_METHOD_OVERRIDE", method),
                ],
            ),
            (
                by_query,
                vec![
                    ("CONTENT_TYPE", "application/x-www-form-urlencoded"),
                    ("QUERY_STRING", query.as_str()),
                ],
            ),
        ];
        for (uri, extra) in &overrides {
            let answer = send(&front.socket, "POST", uri, extra, &form).await;
            let what = format!("{target} {status} {uri}");
            assert_eq!(answer.status, 502, "{what}: {}", answer.body);
            let error: serde_json::Value = serde_json::from_str(&answer.body).unwrap();
            assert_eq!(error["code"], "ss_admin_unavailable", "{what}");
            assert!(
                !answer.body.contains(PASSWORD),
                "{what}: the password leaked"
            );
            assert!(answer.header("Location").is_empty(), "{what}");
        }
    }
    assert_eq!(place.boots(1), 0);
}

/// The stderr records of `GET uri` with `extra` params, once the answer has ended.
async fn stderr_records(socket: &Path, uri: &str, extra: &[(&str, &str)]) -> Vec<Vec<u8>> {
    let mut params: Vec<(Vec<u8>, Vec<u8>)> = vec![
        (b"REQUEST_METHOD".to_vec(), b"GET".to_vec()),
        (b"REQUEST_URI".to_vec(), uri.as_bytes().to_vec()),
        (b"HTTP_HOST".to_vec(), b"hub.example".to_vec()),
    ];
    params.extend(
        extra
            .iter()
            .map(|(k, v)| (k.as_bytes().to_vec(), v.as_bytes().to_vec())),
    );
    let no_body: Vec<std::io::Result<Bytes>> = Vec::new();
    let mut response = Client::request(socket, params, futures_util::stream::iter(no_body))
        .await
        .expect("the request is sent");
    let mut records = Vec::new();
    let mut ended = false;
    while let Some(event) = response.next().await {
        match event.expect("an event") {
            Event::Stdout(_) => {}
            Event::Stderr(bytes) => records.push(bytes.to_vec()),
            Event::End(_) => {
                ended = true;
                break;
            }
        }
    }
    assert!(ended, "the answer ended");
    records
}

/// A member's after-request report is the front's alone (its pool's recycling): its `next_cron` is the member's, so
/// it never reaches the client, which under speedyspec-server is the hub app's cron scheduler. A hub worker's report
/// goes on, as the worker sent it.
#[tokio::test]
async fn a_members_report_stops_at_the_front_and_the_hubs_goes_on() {
    use speedyspec_runtime_contract::WorkerReport;
    let place = Place::new();
    admit_database(&place, 1, 1, serde_json::json!([]));
    launch_ok(&place, 1);
    let front = place.front().await;
    let report = (
        "ECHO_REPORT",
        "memory=1 requests=1 poisoned=0 next_cron=4242",
    );
    let member = stderr_records(&front.socket, &member_uri(1), &[report]).await;
    assert_eq!(place.boots(1), 1, "the member's worker answered");
    assert!(
        member.iter().all(|r| WorkerReport::decode(r).is_none()),
        "a member's report reached the client"
    );
    let hub = stderr_records(&front.socket, "/wp-json/", &[report]).await;
    let reports: Vec<WorkerReport> = hub.iter().filter_map(|r| WorkerReport::decode(r)).collect();
    assert_eq!(reports.len(), 1, "the hub's report goes on");
    assert_eq!(reports[0].next_cron, Some(4242));
}

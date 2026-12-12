//! Token members through the front: the hub forwards a token member's call itself, in its admit answer, marked
//! `X-SS-Admit: {"kind":"token","site":…}` for the routed site, and the front passes that answer to the client. No
//! member pool starts, and the hub is asked once. The answer is held under the front-wide body budget. `echo_worker` is the scripted hub (see `tests/admit.rs`).

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use bytes::Bytes;
use speedyspec_admin_members_contracts::InstallationId;
use speedyspec_fastcgi::{Client, Event};
use speedyspec_php_front::{FrontSettings, run_front};
use speedyspec_runtime_contract::{CONTRACT_MAJOR, WorkerSpec};

const HUB: &str = "0d6f1e2a-3b4c-4d5e-8f60-718293a4b5c6";
const ADMIN: &str = "https://admin.example";
/// A token decision for the site [`SETTINGS`] names.
const TOKEN_DECISION: &str = r#"{"kind":"token","site":1}"#;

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

fn installation() -> InstallationId {
    InstallationId::parse("00000001-55a4-4a7e-9c1e-1f2d3c4b5a69").unwrap()
}

/// Sockets, the hub's script and log, and the member's directory.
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
        std::fs::create_dir_all(root.path().join(installation().as_str()).join("wp-content"))
            .unwrap();
        Place {
            dir,
            root,
            script: tempfile::tempdir().unwrap(),
        }
    }

    fn boots(&self) -> usize {
        std::fs::read_to_string(
            self.root
                .path()
                .join(installation().as_str())
                .join("echo-boots"),
        )
        .map(|s| s.lines().count())
        .unwrap_or(0)
    }

    /// The hub's admit answer: `status`, `headers`, `body`, and the decision header when `decision` is not null.
    fn admit(&self, status: u16, headers: serde_json::Value, decision: &str, body: &str) {
        let decision: serde_json::Value = if decision.is_empty() {
            serde_json::Value::Null
        } else {
            serde_json::from_str(decision).unwrap()
        };
        let script = serde_json::json!({
            "status": status,
            "headers": headers,
            "decision": decision,
            "body": body,
        });
        std::fs::write(self.script.path().join("admit.json"), script.to_string()).unwrap();
        // Were the hub to launch the member, it could: only the front's choice keeps it from starting.
        let launch = serde_json::json!({
            "status": 200,
            "headers": [["Content-Type", "application/json"]],
            "body": {
                "installation": installation().as_str(),
                "revision": 1,
                "database": {
                    "host": "db", "database": "member1", "user": "member", "table_prefix": "wp_",
                    "charset": null, "collate": null, "access": "read-write",
                },
                "network": null,
                "home": "https://m.example",
                "site_url": "https://m.example",
                "password": "pw",
                "fingerprint": "0123456789abcdef",
            },
        });
        std::fs::write(self.script.path().join("launch.json"), launch.to_string()).unwrap();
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
        self.front_with(&[]).await
    }

    /// The front, with `extra` settings.
    async fn front_with(&self, extra: &[(&str, &str)]) -> Front {
        let mut env: Vec<(String, String)> = [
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
        env.extend(
            extra
                .iter()
                .map(|(k, v)| ((*k).to_owned(), (*v).to_owned())),
        );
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

fn pairs(value: &serde_json::Value) -> Vec<(String, String)> {
    serde_json::from_value(value.clone()).unwrap()
}

fn param(entry: &serde_json::Value, name: &str) -> Option<String> {
    pairs(&entry["params"])
        .into_iter()
        .find(|(k, _)| k == name)
        .map(|(_, v)| v)
}

const SETTINGS: &str = "/wp-json/ss-admin-api/v1/sites/1/settings/general";

fn hub_cors() -> serde_json::Value {
    serde_json::json!([
        ["Content-Type", "application/json; charset=UTF-8"],
        ["Access-Control-Allow-Origin", ADMIN],
        ["Vary", "Origin"],
        ["X-WP-Total", "1"],
    ])
}

#[tokio::test]
async fn a_token_members_answer_reaches_the_client_with_the_hubs_cors_and_no_pool_starts() {
    let place = Place::new();
    let remote = r#"{"title":"Member blog","timezone":"UTC"}"#;
    place.admit(200, hub_cors(), TOKEN_DECISION, remote);
    let front = place.front().await;
    let answer = send(
        &front.socket,
        "GET",
        SETTINGS,
        &[("HTTP_ORIGIN", ADMIN), ("HTTP_COOKIE", "x=1")],
        "",
    )
    .await;
    assert_eq!(answer.status, 200, "{}", answer.body);
    assert_eq!(answer.body, remote);
    assert_eq!(answer.header("Access-Control-Allow-Origin"), [ADMIN]);
    assert_eq!(answer.header("Vary"), ["Origin"]);
    assert_eq!(answer.header("X-WP-Total"), ["1"]);
    assert!(
        answer.header("X-SS-Admit").is_empty(),
        "the decision leaked"
    );
    assert_eq!(place.boots(), 0, "a member pool started");
    // The hub was asked once (no launch), with the member's root to forward under.
    let log = place.hub_log();
    assert_eq!(log.len(), 1, "{log:?}");
    assert_eq!(param(&log[0], "SPEEDYSPEC_ADMIT").as_deref(), Some("1"));
    assert_eq!(param(&log[0], "REQUEST_URI").as_deref(), Some(SETTINGS));
    assert_eq!(
        param(&log[0], "SPEEDYSPEC_MEMBER_ROOT").as_deref(),
        Some("/wp-json/ss-admin-api/v1/sites/1/")
    );
}

#[tokio::test]
async fn a_client_cannot_name_the_member_root_the_hub_forwards_under() {
    let place = Place::new();
    place.admit(200, hub_cors(), TOKEN_DECISION, "{}");
    let front = place.front().await;
    send(
        &front.socket,
        "GET",
        SETTINGS,
        &[("SPEEDYSPEC_MEMBER_ROOT", "/elsewhere/")],
        "",
    )
    .await;
    let log = place.hub_log();
    assert_eq!(
        param(&log[0], "SPEEDYSPEC_MEMBER_ROOT").as_deref(),
        Some("/wp-json/ss-admin-api/v1/sites/1/")
    );
}

#[tokio::test]
async fn a_token_members_error_and_a_304_pass_through_too() {
    let place = Place::new();
    let front = place.front().await;
    let unreachable = r#"{"code":"ss_admin_member_unreachable","message":"The site is unreachable right now.","data":{"status":502}}"#;
    for (status, body) in [
        (502, unreachable),
        (404, r#"{"code":"rest_no_route"}"#),
        (304, ""),
    ] {
        place.admit(status, hub_cors(), TOKEN_DECISION, body);
        let answer = send(&front.socket, "GET", SETTINGS, &[], "").await;
        assert_eq!(answer.status, status);
        assert_eq!(answer.body, body);
        assert!(answer.header("X-SS-Admit").is_empty());
    }
    assert_eq!(place.boots(), 0);
}

#[tokio::test]
async fn a_large_token_answer_passes_and_a_large_answer_without_one_does_not() {
    let place = Place::new();
    let front = place.front().await;
    // Over the 1 MiB the front reads of its own hub hops.
    let big = format!(r#"{{"items":"{}"}}"#, "x".repeat(3 * 1024 * 1024));
    place.admit(200, hub_cors(), TOKEN_DECISION, &big);
    let answer = send(&front.socket, "GET", SETTINGS, &[], "").await;
    assert_eq!(answer.status, 200);
    assert_eq!(answer.body.len(), big.len());
    // A refusal that long is not one the front holds.
    place.admit(403, hub_cors(), "", &big);
    let answer = send(&front.socket, "GET", SETTINGS, &[], "").await;
    assert_eq!(answer.status, 502);
}

#[tokio::test]
async fn a_token_decision_for_another_site_is_not_passed_on() {
    let place = Place::new();
    let front = place.front().await;
    for decision in [r#"{"kind":"token","site":2}"#, r#"{"kind":"token"}"#] {
        place.admit(200, hub_cors(), decision, r#"{"title":"Another member"}"#);
        let answer = send(&front.socket, "GET", SETTINGS, &[], "").await;
        assert_eq!(answer.status, 502, "{decision}: {}", answer.body);
        assert!(!answer.body.contains("Another member"), "{}", answer.body);
    }
    assert_eq!(place.boots(), 0);
}

#[tokio::test]
async fn a_token_answer_counts_against_the_front_wide_body_budget() {
    let place = Place::new();
    let front = place
        .front_with(&[
            ("SPEEDYSPEC_FRONT_MAX_BUFFERED_BODY", "1048576"),
            ("SPEEDYSPEC_FRONT_BUFFERED_BUDGET", "2097152"),
        ])
        .await;
    // Under the budget: passed on.
    let fits = format!(r#"{{"items":"{}"}}"#, "x".repeat(1024 * 1024));
    place.admit(200, hub_cors(), TOKEN_DECISION, &fits);
    let answer = send(&front.socket, "GET", SETTINGS, &[], "").await;
    assert_eq!(answer.status, 200);
    assert_eq!(answer.body.len(), fits.len());
    // Past it (though under the 64 MiB a token answer may be): 503, to be tried again.
    let big = format!(r#"{{"items":"{}"}}"#, "x".repeat(3 * 1024 * 1024));
    place.admit(200, hub_cors(), TOKEN_DECISION, &big);
    let answer = send(&front.socket, "GET", SETTINGS, &[], "").await;
    assert_eq!(answer.status, 503, "{}", answer.body);
    assert_eq!(answer.header("Retry-After"), ["1"]);
    // Every byte was given back: the answer that fit still does.
    place.admit(200, hub_cors(), TOKEN_DECISION, &fits);
    let answer = send(&front.socket, "GET", SETTINGS, &[], "").await;
    assert_eq!(answer.status, 200);
}

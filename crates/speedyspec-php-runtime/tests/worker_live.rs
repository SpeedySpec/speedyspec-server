//! Live frames in a real worker: `POST /wp-json/ss-admin-api/v1/live` runs each JSON-RPC call through the REST
//! server and answers exactly what the same route answers over REST. Served on the parity crate's stand-in app
//! (`fixtures/apps/admin-api`), signed out: nothing binds `Authentication` there.

use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use speedyspec_admin_parity::transport::{FastCgiTarget, Request, Response, Target};

const BIN: &str = env!("CARGO_BIN_EXE_speedyspec-php-runtime");
const LIVE: &str = "/wp-json/ss-admin-api/v1/live";

/// A worker serving the stand-in with `role`; killed when dropped.
struct Worker {
    child: Child,
    target: FastCgiTarget,
    _dir: tempfile::TempDir,
}

impl Worker {
    fn start(role: &str) -> Worker {
        let app = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../speedyspec-admin-parity/fixtures/apps/admin-api")
            .canonicalize()
            .expect("the parity stand-in app");
        let dir = tempfile::tempdir().unwrap();
        let socket = dir.path().join("w.sock");
        let spec = json!({
            "contract": 1, "app": "live", "socket": socket, "release_dir": app, "site_dir": null,
            "ini": {}, "bindings": [], "env": [["SPEEDYSPEC_APP_ROLE", role]]
        })
        .to_string();
        let child = Command::new(BIN)
            .args(["worker", "--spec", &spec])
            .stderr(Stdio::null())
            .spawn()
            .expect("the worker");
        let mut worker = Worker {
            child,
            target: FastCgiTarget {
                socket,
                script: app.join("index.php"),
            },
            _dir: dir,
        };
        let started = Instant::now();
        while worker.target.send(&get("/wp-json/", "")).is_err() {
            if let Ok(Some(status)) = worker.child.try_wait() {
                panic!("the worker exited: {status}");
            }
            assert!(
                started.elapsed() < Duration::from_secs(60),
                "the worker never answered"
            );
            std::thread::sleep(Duration::from_millis(10));
        }
        worker
    }

    fn send(&self, request: &Request) -> Response {
        self.target.send(request).expect("an answer")
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        self.child.kill().ok();
        self.child.wait().ok();
    }
}

fn get(path: &str, query: &str) -> Request {
    Request {
        method: "GET".into(),
        path: path.into(),
        query: query.into(),
        headers: vec![("Host".into(), "localhost".into())],
        body: Vec::new(),
    }
}

fn frame(body: &Value) -> Request {
    Request {
        method: "POST".into(),
        path: LIVE.into(),
        query: String::new(),
        headers: vec![
            ("Host".into(), "localhost".into()),
            ("Content-Type".into(), "application/json".into()),
        ],
        body: body.to_string().into_bytes(),
    }
}

fn json_of(response: &Response) -> Value {
    serde_json::from_slice(&response.body).unwrap_or_else(|_| {
        panic!(
            "{} {:?}",
            response.status,
            String::from_utf8_lossy(&response.body)
        )
    })
}

#[test]
fn a_batch_answers_what_rest_answers() {
    let worker = Worker::start("admin-api");
    let rest_translations = json_of(&worker.send(&get(
        "/wp-json/ss-admin-api/v1/translations",
        "domain=wp-admin-site&locale=en_US",
    )));
    let rest_router = worker.send(&get("/wp-json/ss-admin-api/v1/router", ""));
    assert_eq!(rest_router.status, 401);
    let rest_router = json_of(&rest_router);

    let answer = worker.send(&frame(&json!([
        {"jsonrpc":"2.0","id":1,"method":"ss-admin-api/translations","params":{"query":{"domain":"wp-admin-site","locale":"en_US"}}},
        {"jsonrpc":"2.0","id":2,"method":"ss-admin-api/router"}
    ])));
    assert_eq!(
        answer.status,
        200,
        "{:?}",
        String::from_utf8_lossy(&answer.body)
    );
    assert!(
        answer
            .header("Content-Type")
            .is_some_and(|t| t.starts_with("application/json")),
        "{:?}",
        answer.headers
    );
    assert!(
        rest_translations.get("code").is_none(),
        "{rest_translations}"
    );
    let replies = json_of(&answer);
    assert_eq!(replies[0]["jsonrpc"], "2.0", "{replies}");
    assert_eq!(replies[0]["id"], 1, "{replies}");
    assert_eq!(replies[0]["result"], rest_translations, "{replies}");
    assert_eq!(replies[1]["id"], 2, "{replies}");
    let error = &replies[1]["error"];
    assert_eq!(error["code"], -32000, "{replies}");
    assert_eq!(error["data"]["status"], 401, "{replies}");
    assert_eq!(error["data"]["code"], "rest_not_logged_in", "{replies}");
    assert_eq!(error["data"]["code"], rest_router["code"], "{replies}");
    assert_eq!(error["message"], rest_router["message"], "{replies}");
    assert_eq!(error["data"]["data"], rest_router["data"], "{replies}");
}

#[test]
fn notifications_only_answer_204_without_a_body() {
    let worker = Worker::start("admin-api");
    let answer = worker.send(&frame(&json!([
        {"jsonrpc":"2.0","method":"ss-admin-api/router"}
    ])));
    assert_eq!(
        answer.status,
        204,
        "{:?}",
        String::from_utf8_lossy(&answer.body)
    );
    assert!(
        answer.body.is_empty(),
        "{:?}",
        String::from_utf8_lossy(&answer.body)
    );
}

#[test]
fn other_roles_have_no_live_route() {
    let worker = Worker::start("front-end");
    let answer = worker.send(&frame(&json!(
        {"jsonrpc":"2.0","id":1,"method":"ss-admin-api/router"}
    )));
    assert_eq!(answer.status, 404);
    assert_eq!(json_of(&answer)["code"], "rest_no_route");
}

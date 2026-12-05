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

/// The routes a worker registers in the admin API role, from the same registrars, read without serving them: the
/// shell's routes (its ports are never built at registration), minus the live routes themselves (C5).
fn registered_routes() -> Vec<speedyspec_admin_contracts::AdminRoute> {
    use speedyspec_admin::{MemoryPageRegistry, MemoryRouteRegistry};
    use speedyspec_admin_contracts::RouteRegistry;
    use speedyspec_transport_live::{LIVE_FRAME_ROUTE, LIVE_ROUTE};

    let pages = MemoryPageRegistry::new();
    let routes = MemoryRouteRegistry::new();
    let never: speedyspec_admin_shell::PortsFactory =
        std::rc::Rc::new(|| unreachable!("registering builds no ports"));
    speedyspec_admin_shell::shell_registrar(never)(&pages, &routes);
    routes
        .routes()
        .into_iter()
        .filter(|r| r.name.as_str() != LIVE_ROUTE && r.name.as_str() != LIVE_FRAME_ROUTE)
        .collect()
}

/// An example value for a path parameter's pattern, `None` for a shape the sampler does not know.
fn sample(pattern: &str) -> Option<&'static str> {
    match pattern {
        r"\d+" | r"[\d]+" => Some("1"),
        "[^/]+" | r"[\w-]+" | r"[\w]+" => Some("general"),
        _ => None,
    }
}

/// `route` with every `(?P<name>pattern)` group replaced by its sample, and the samples by name; `Err` names the
/// first group the sampler cannot fill.
fn fill(route: &str) -> Result<(String, serde_json::Map<String, Value>), String> {
    let mut path = String::new();
    let mut params = serde_json::Map::new();
    let mut rest = route;
    while let Some(start) = rest.find("(?P<") {
        path.push_str(&rest[..start]);
        let group = &rest[start + 4..];
        let name_end = group.find('>').ok_or_else(|| route.to_owned())?;
        let name = &group[..name_end];
        let body = &group[name_end + 1..];
        let (mut depth, mut end, mut escaped) = (1, None, false);
        for (i, c) in body.char_indices() {
            match c {
                _ if escaped => escaped = false,
                '\\' => escaped = true,
                '(' => depth += 1,
                ')' => {
                    depth -= 1;
                    if depth == 0 {
                        end = Some(i);
                        break;
                    }
                }
                _ => {}
            }
        }
        let end = end.ok_or_else(|| route.to_owned())?;
        let value = sample(&body[..end]).ok_or_else(|| format!("{route} ({name})"))?;
        path.push_str(value);
        params.insert(name.to_owned(), Value::from(value));
        rest = &body[end + 1..];
    }
    path.push_str(rest);
    Ok((path, params))
}

#[test]
fn every_route_answers_live_as_over_rest() {
    let routes = registered_routes();
    assert!(!routes.is_empty());
    let unsampled: Vec<String> = routes
        .iter()
        .filter_map(|r| {
            fill(&r.route)
                .err()
                .map(|e| format!("{}: {e}", r.name.as_str()))
        })
        .collect();
    assert!(
        unsampled.is_empty(),
        "routes whose path the sampler cannot build: {unsampled:?}"
    );

    let worker = Worker::start("admin-api");
    let mut compared = 0;
    for route in &routes {
        let (path, params) = fill(&route.route).unwrap();
        for method in &route.methods {
            let method = method.as_str();
            let rest = worker.send(&Request {
                method: method.into(),
                path: format!("/wp-json/ss-admin-api/v1{path}"),
                query: String::new(),
                headers: vec![("Host".into(), "localhost".into())],
                body: Vec::new(),
            });
            let rest_body = json_of(&rest);
            let call = json!({
                "jsonrpc": "2.0", "id": 1, "method": route.name.as_str(),
                "params": {"path": params, "method": method}
            });
            let live = worker.send(&frame(&call));
            assert_eq!(live.status, 200, "{} {method}", route.name.as_str());
            let reply = json_of(&live);
            let what = format!(
                "{} {method}: live {reply}, REST {} {rest_body}",
                route.name.as_str(),
                rest.status
            );
            if (200..300).contains(&rest.status) {
                assert_eq!(reply["result"], rest_body, "{what}");
            } else {
                let error = &reply["error"];
                assert_eq!(error["code"], -32000, "{what}");
                assert_eq!(error["data"]["status"], rest.status, "{what}");
                assert_eq!(error["data"]["code"], rest_body["code"], "{what}");
                assert_eq!(error["message"], rest_body["message"], "{what}");
                assert_eq!(error["data"]["data"], rest_body["data"], "{what}");
            }
            compared += 1;
        }
    }
    assert!(compared >= routes.len());
}

//! PHP apps behind the PHP runtime's front (`app.<id>.php.front`, on by default for admin-api apps): the real runtime
//! binary's `front`, its hub and lane workers, and the scripts in tests/fixtures/php-app; and a connected
//! installation's member route through the whole server, over the runtime's members fixture.

mod support;

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use bytes::Bytes;
use http::{HeaderMap, Method};
use speedyspec_fastcgi::{Client, Event};
use speedyspec_runtime_contract::{CONTRACT_MAJOR, WorkerSpec};
use speedyspec_server::config::MemberPools;
use speedyspec_server::php::pool::{InternalLane, PoolSettings, prepare_socket_dir_for};
use speedyspec_server::php::{InternalError, PhpFront, PhpRequestHandler};

fn fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures")
        .join(name)
}

/// A handler over a front for the php-app fixture, its hub at most `max` workers, recycled past `memory_limit`.
fn handler(max: u32, memory_limit: u64) -> PhpRequestHandler {
    handler_timed(max, memory_limit, Duration::from_secs(10), Duration::ZERO)
}

/// [`handler`], with visitors' requests bounded by `request_timeout` and the server's own by `internal_timeout`.
fn handler_timed(
    max: u32,
    memory_limit: u64,
    request_timeout: Duration,
    internal_timeout: Duration,
) -> PhpRequestHandler {
    let binary = support::runtime::binary();
    let release = std::fs::canonicalize(fixture("php-app")).unwrap();
    let spec = WorkerSpec {
        contract: CONTRACT_MAJOR,
        app: "admin-api".into(),
        socket: PathBuf::new(),
        release_dir: release.clone(),
        site_dir: None,
        ini: Default::default(),
        bindings: Vec::new(),
        env: vec![("SPEEDYSPEC_APP_ROLE".into(), "admin-api".into())],
    };
    let settings = PoolSettings {
        min: 1,
        max,
        max_requests: 100,
        request_timeout,
        memory_limit,
        idle_timeout: Duration::from_secs(60),
    };
    let sockets = prepare_socket_dir_for(
        Path::new("/nonexistent"),
        "admin-api",
        "1.0.0",
        speedyspec_server::php::front::LONGEST_FRONT_SOCKET,
    )
    .unwrap();
    let front = PhpFront::start(
        binary,
        spec,
        sockets,
        &settings,
        &MemberPools::default(),
        internal_timeout,
        "1.0.0".into(),
    )
    .unwrap();
    PhpRequestHandler::new(front, &release.join("public"), "index.php", None).unwrap()
}

fn front(handler: &PhpRequestHandler) -> &PhpFront {
    handler.upstream().front_process().expect("a front")
}

async fn internal(
    handler: &PhpRequestHandler,
    path: &str,
    lane: InternalLane,
) -> Result<http::Response<Bytes>, InternalError> {
    handler
        .internal(
            "/",
            "localhost",
            Method::GET,
            path,
            HeaderMap::new(),
            Bytes::new(),
            Duration::from_secs(5),
            lane,
        )
        .await
}

fn text(response: &http::Response<Bytes>) -> String {
    String::from_utf8_lossy(response.body()).into_owned()
}

/// A visitor's request for `script` straight to `socket`, with `extra` params: its stdout's body.
async fn raw(socket: &Path, script: &str, query: &str, extra: &[(&str, &str)]) -> String {
    let release = std::fs::canonicalize(fixture("php-app")).unwrap();
    let filename = release.join("public").join(script).display().to_string();
    let uri = format!("/{script}?{query}");
    let mut params: Vec<(Vec<u8>, Vec<u8>)> = [
        ("REQUEST_METHOD", "GET"),
        ("REQUEST_URI", uri.as_str()),
        ("QUERY_STRING", query),
        ("SCRIPT_FILENAME", filename.as_str()),
        ("SCRIPT_NAME", &format!("/{script}")),
        ("SERVER_NAME", "localhost"),
    ]
    .iter()
    .map(|(k, v)| (k.as_bytes().to_vec(), v.as_bytes().to_vec()))
    .collect();
    params.extend(
        extra
            .iter()
            .map(|(k, v)| (k.as_bytes().to_vec(), v.as_bytes().to_vec())),
    );
    let no_body: Vec<std::io::Result<Bytes>> = Vec::new();
    let mut response = Client::request(socket, params, futures_util::stream::iter(no_body))
        .await
        .expect("the front accepts the request");
    let mut stdout = Vec::new();
    while let Some(event) = response.next().await {
        match event.expect("an event") {
            Event::Stdout(bytes) => stdout.extend_from_slice(&bytes),
            Event::Stderr(_) => {}
            Event::End(_) => break,
        }
    }
    let text = String::from_utf8_lossy(&stdout).into_owned();
    text.split_once("\r\n\r\n")
        .map_or(text.clone(), |(_, body)| body.to_string())
}

#[tokio::test(flavor = "multi_thread")]
async fn the_fronts_hub_workers_answer_the_servers_calls() {
    let handler = handler(1, u64::MAX);
    assert!(handler.pool().is_none(), "no pool of the server's own");
    let answer = internal(&handler, "/front.php", InternalLane::Calls)
        .await
        .unwrap();
    let started_by = text(&answer);
    assert!(
        started_by
            .parse::<u32>()
            .is_ok_and(|pid| pid != std::process::id()),
        "a hub worker the front started answered: {started_by:?}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn an_internal_call_may_run_past_the_request_timeout() {
    // A migration or a cron run outlasts a visitor's limit: the front bounds the server's calls by their own.
    let handler = handler_timed(1, u64::MAX, Duration::from_secs(1), Duration::from_secs(10));
    let answer = handler
        .internal(
            "/",
            "localhost",
            Method::GET,
            "/sleep.php?s=3",
            HeaderMap::new(),
            Bytes::new(),
            Duration::from_secs(10),
            InternalLane::Calls,
        )
        .await
        .expect("the long internal call finishes");
    assert_eq!(answer.status(), 200, "{}", text(&answer));
    // A visitor's request of the same length is still cut off at the request timeout.
    let socket = front(&handler).socket().to_path_buf();
    let visitor = tokio::time::timeout(
        Duration::from_secs(8),
        raw(&socket, "sleep.php", "s=3", &[]),
    )
    .await
    .expect("the front answers the visitor");
    assert!(
        visitor.contains("\"status\":504"),
        "a visitor's request is bounded by request_timeout: {visitor}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_busy_hub_never_starves_the_servers_calls() {
    let handler = handler(1, u64::MAX);
    let socket = front(&handler).socket().to_path_buf();
    let visitor = tokio::spawn(async move { raw(&socket, "sleep.php", "s=2", &[]).await });
    tokio::time::sleep(Duration::from_millis(300)).await;
    for lane in [InternalLane::Probe, InternalLane::Calls, InternalLane::Cron] {
        let started = Instant::now();
        let answer = internal(&handler, "/internal.php", lane).await.unwrap();
        assert_eq!(answer.status(), 200, "{lane:?}");
        assert!(
            started.elapsed() < Duration::from_millis(1500),
            "{lane:?} waited for the visitor ({:?})",
            started.elapsed()
        );
    }
    visitor.await.unwrap();
}

/// The lanes' reserved workers are reachable over the internal socket only: a visitor naming a lane on the main
/// socket gets the hub's worker, and its lane param never reaches PHP.
#[tokio::test(flavor = "multi_thread")]
async fn internal_lanes_are_reachable_only_over_the_internal_socket() {
    let handler = handler(1, u64::MAX);
    let probe = text(
        &internal(&handler, "/pid.php", InternalLane::Probe)
            .await
            .unwrap(),
    );
    let calls = text(
        &internal(&handler, "/pid.php", InternalLane::Calls)
            .await
            .unwrap(),
    );
    assert_ne!(probe, calls, "each lane has a worker of its own");
    let main = front(&handler).socket().to_path_buf();
    let hub = raw(&main, "pid.php", "", &[]).await;
    let naming = raw(
        &main,
        "pid.php",
        "",
        &[(speedyspec_front_wire::server::LANE_PARAM, "probe")],
    )
    .await;
    assert_eq!(naming, hub, "the visitor got the hub's worker");
    assert_ne!(naming, probe, "never the probe lane's");
    let seen = raw(
        &main,
        "server.php",
        "",
        &[(speedyspec_front_wire::server::LANE_PARAM, "probe")],
    )
    .await;
    assert!(
        !seen.contains("SPEEDYSPEC_FRONT_LANE"),
        "the lane param reached PHP: {seen}"
    );
}

/// Same-user code can open the internal socket too: without the server's tag, no lane answers, whatever it names.
#[tokio::test(flavor = "multi_thread")]
async fn a_raw_client_of_the_internal_socket_reaches_no_lane() {
    let handler = handler(1, u64::MAX);
    let socket = front(&handler).internal_socket().to_path_buf();
    for lane in ["probe", "calls", "cron"] {
        let answer = raw(
            &socket,
            "pid.php",
            "",
            &[
                (speedyspec_front_wire::server::LANE_PARAM, lane),
                ("REMOTE_ADDR", ""),
            ],
        )
        .await;
        assert!(
            answer.contains("ss_front_internal_refused"),
            "{lane}: {answer}"
        );
    }
    // The server's own call, tagged, still goes through.
    assert!(
        internal(&handler, "/pid.php", InternalLane::Calls)
            .await
            .is_ok()
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn next_cron_reaches_the_sink_through_the_front() {
    let seen = Arc::new(Mutex::new(Vec::new()));
    let sink = seen.clone();
    let handler =
        handler(1, u64::MAX).with_wake_sink(Arc::new(move |t| sink.lock().unwrap().push(t)));
    for lane in [InternalLane::Cron, InternalLane::Calls] {
        let answer = internal(&handler, "/wake.php", lane).await.unwrap();
        assert_eq!(text(&answer), "woke");
    }
    let plain = internal(&handler, "/internal.php", InternalLane::Calls)
        .await
        .unwrap();
    assert_eq!(plain.status(), 200);
    assert_eq!(*seen.lock().unwrap(), vec![4242, 4242]);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_worker_past_memory_limit_is_recycled_by_the_front() {
    let handler = handler(1, 16 * 1024 * 1024);
    let before = text(
        &internal(&handler, "/pid.php", InternalLane::Calls)
            .await
            .unwrap(),
    );
    let again = text(
        &internal(&handler, "/pid.php", InternalLane::Calls)
            .await
            .unwrap(),
    );
    assert_eq!(before, again, "kept under the limit");
    let leak = internal(&handler, "/leak.php", InternalLane::Calls)
        .await
        .unwrap();
    assert_eq!(text(&leak), (40 * 1024 * 1024).to_string());
    let after = text(
        &internal(&handler, "/pid.php", InternalLane::Calls)
            .await
            .unwrap(),
    );
    assert_ne!(before, after, "recycled past memory_limit");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_drained_front_finishes_its_requests_then_stops() {
    let handler = Arc::new(handler(1, u64::MAX));
    let dir = front(&handler).socket().parent().unwrap().to_path_buf();
    let running = handler.clone();
    let slow = tokio::spawn(async move {
        running
            .internal(
                "/",
                "localhost",
                Method::GET,
                "/sleep.php?s=2",
                HeaderMap::new(),
                Bytes::new(),
                Duration::from_secs(10),
                InternalLane::Calls,
            )
            .await
    });
    tokio::time::sleep(Duration::from_millis(300)).await;
    handler.upstream().drain();
    let finished = slow.await.unwrap().expect("the open request finishes");
    assert_eq!(finished.status(), 200);
    tokio::time::sleep(Duration::from_millis(1200)).await;
    let refused = internal(&handler, "/internal.php", InternalLane::Calls).await;
    assert!(
        matches!(refused, Err(InternalError::Unavailable(_))),
        "{refused:?}"
    );
    let deadline = Instant::now() + Duration::from_secs(20);
    while dir.exists() {
        assert!(Instant::now() < deadline, "the front's directory remains");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

// ---- Through the whole server ------------------------------------------------------------------------------------

/// A server serving the php-app fixture at `/` as `blog`, with `php` added to its `[app.blog.php]`.
struct Served {
    _dir: tempfile::TempDir,
    server: support::run::Running,
    addr: std::net::SocketAddr,
}

fn serve(php: &str, app: &Path, site: Option<&Path>) -> Served {
    support::runtime::binary();
    let dir = tempfile::tempdir().unwrap();
    let site = site.map_or_else(|| dir.path().join("site"), Path::to_path_buf);
    std::fs::create_dir_all(&site).unwrap();
    let toml = format!(
        r#"mode = "immutable"
run_dir = "{run}"

[[listener]]
address = "127.0.0.1:0"

[app.server]
kind = "server"

[app.blog]
kind = "php"
path = "{app}"

[app.blog.php]
site_dir = "{site}"
{php}

[app.rt]
kind = "runtime"
path = "{runtime}"

[[mount]]
path = "/"
app = "blog"
"#,
        runtime = support::runtime::release(
            &dir.path().join("rt"),
            "1.0.0",
            support::runtime::Workers::Real
        )
        .display(),
        run = dir.path().join("run").display(),
        app = app.display(),
        site = site.display(),
    );
    let config = dir.path().join("server.toml");
    std::fs::write(&config, toml).unwrap();
    let mut server = support::run::start(&config);
    let addr = server.address();
    Served {
        _dir: dir,
        server,
        addr,
    }
}

fn get(addr: std::net::SocketAddr, path: &str, cookie: Option<&str>) -> (u16, String) {
    let client = reqwest::blocking::Client::builder()
        .timeout(Duration::from_secs(30))
        .build()
        .unwrap();
    let mut request = client.get(format!("http://{addr}{path}"));
    if let Some(cookie) = cookie {
        request = request.header("Cookie", cookie);
    }
    let response = request.send().unwrap();
    let status = response.status().as_u16();
    (status, response.text().unwrap_or_default())
}

/// Who started the worker that answered `/front.php`: a front the server started (`front`), by the pid in its
/// `php_front_started` event, or the server itself (`pool`).
fn started_by(served: &mut Served) -> &'static str {
    let (status, pid) = get(served.addr, "/front.php", None);
    assert_eq!(status, 200, "{pid} {:?}", served.server.log());
    let pid: u64 = pid.parse().unwrap_or_else(|_| panic!("a pid: {pid:?}"));
    let front = served.server.log().iter().any(|line| {
        serde_json::from_str::<serde_json::Value>(line).is_ok_and(|value| {
            value["event"] == "php_front_started" && value["pid"].as_u64() == Some(pid)
        })
    });
    if front { "front" } else { "pool" }
}

#[test]
fn an_admin_api_app_runs_behind_the_front_and_a_public_app_does_not() {
    let mut admin = serve(
        "env = { SPEEDYSPEC_APP_ROLE = \"admin-api\" }",
        &fixture("php-app"),
        None,
    );
    assert_eq!(started_by(&mut admin), "front");
    assert!(admin.server.has_event("php_front_started"));

    let mut public = serve("", &fixture("php-app"), None);
    assert_eq!(started_by(&mut public), "pool");
    assert!(!public.server.has_event("php_front_started"));

    let mut opted_in = serve("front = true", &fixture("php-app"), None);
    assert_eq!(started_by(&mut opted_in), "front");
    let mut opted_out = serve(
        "front = false\nenv = { SPEEDYSPEC_APP_ROLE = \"admin-api\" }",
        &fixture("php-app"),
        None,
    );
    assert_eq!(started_by(&mut opted_out), "pool");
}

#[test]
fn a_leaking_worker_is_recycled_behind_the_front() {
    let served = serve(
        "front = true\nworkers = { min = 1, max = 1 }\nmemory_limit = \"16MiB\"",
        &fixture("php-app"),
        None,
    );
    let (_, before) = get(served.addr, "/pid.php", None);
    assert_eq!(
        get(served.addr, "/leak.php", None),
        (200, (40 * 1024 * 1024).to_string())
    );
    let (_, after) = get(served.addr, "/pid.php", None);
    assert_ne!(before, after, "{:?}", served.server.log());
    assert!(
        served
            .server
            .log()
            .iter()
            .any(|line| line.contains("php_front_worker_recycled") && line.contains("memory_limit")),
        "{:?}",
        served.server.log()
    );
}

/// The runtime's members fixture: the release its hub runs, and a copy of the hub's site directory.
fn members_fixture(dir: &Path) -> (PathBuf, PathBuf) {
    let members = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../speedyspec-php-runtime/tests/fixtures/members")
        .canonicalize()
        .unwrap();
    let site = dir.join("hub");
    copy_tree(&members.join("hub"), &site);
    (members.join("app"), site)
}

fn copy_tree(src: &Path, dst: &Path) {
    std::fs::create_dir_all(dst).unwrap();
    for entry in std::fs::read_dir(src).unwrap() {
        let entry = entry.unwrap();
        let to = dst.join(entry.file_name());
        if entry.file_type().unwrap().is_dir() {
            copy_tree(&entry.path(), &to);
        } else {
            std::fs::copy(entry.path(), &to).unwrap();
        }
    }
}

/// A connected installation's member route, through the server: behind the front the hub admits it (here, without a
/// database, the members routes answer 501 `ss_admin_unavailable` for the `members` area); on the server's own pool
/// the hub's workers have no front key, and member routes answer 404 with `unavailable: ["members"]`.
#[test]
fn a_member_route_is_served_through_the_server_by_the_front() {
    let scratch = tempfile::tempdir().unwrap();
    let (app, site) = members_fixture(scratch.path());
    let env = format!(
        "env = {{ SPEEDYSPEC_APP_ROLE = \"admin-api\", SPEEDYSPEC_INSTALLATION_ID = \"00000000-0000-4000-8000-00000000e2e0\", SPEEDYSPEC_INSTALLATIONS_ROOT = \"{}\", SPEEDYSPEC_SECRETS_KEY = \"AAECAwQFBgcICQoLDA0ODxAREhMUFRYXGBkaGxwdHh8=\" }}",
        scratch.path().join("installations").display()
    );
    let route = "/wp-json/ss-admin-api/v1/sites/2/router";

    let front = serve(&env, &app, Some(&site));
    let (status, body) = get(front.addr, route, Some("e2e_user=1"));
    assert_eq!(status, 501, "{body}\n{:?}", front.server.log());
    let json: serde_json::Value = serde_json::from_str(&body).unwrap();
    assert_eq!(json["code"], "ss_admin_unavailable", "{body}");
    assert_eq!(json["data"]["area"], "members", "{body}");
    let (status, _) = get(
        front.addr,
        "/wp-json/ss-admin-api/v1/router",
        Some("e2e_user=1"),
    );
    assert_eq!(status, 200, "the hub's own routes answer");
    drop(front);

    let pool = serve(&format!("front = false\n{env}"), &app, Some(&site));
    let (status, body) = get(pool.addr, route, Some("e2e_user=1"));
    assert_eq!(status, 404, "{body}");
    assert!(body.contains("members"), "{body}");
}

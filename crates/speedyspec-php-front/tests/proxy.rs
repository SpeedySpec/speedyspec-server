//! The front proxies FastCGI requests to its hub pool, with `echo_worker` standing in for the PHP worker.

use std::collections::{BTreeMap, BTreeSet};
use std::io;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use bytes::Bytes;
use speedyspec_fastcgi::{Client, Event};
use speedyspec_php_front::{FrontSettings, run_front};
use speedyspec_runtime_contract::{CONTRACT_MAJOR, WorkerSpec};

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

/// A front serving on a socket in a fresh directory, with `env` as its spec's environment.
struct Front {
    _dir: tempfile::TempDir,
    socket: PathBuf,
    task: tokio::task::JoinHandle<()>,
}

impl Drop for Front {
    fn drop(&mut self) {
        self.task.abort();
    }
}

async fn start_front(env: &[(&str, &str)]) -> Front {
    // Under /tmp: socket paths are short (macOS allows 104 bytes).
    let dir = tempfile::Builder::new()
        .prefix("ssf")
        .tempdir_in("/tmp")
        .expect("a temporary directory");
    let socket = dir.path().join("front.sock");
    let env: Vec<(String, String)> = env
        .iter()
        .map(|(k, v)| ((*k).to_string(), (*v).to_string()))
        .collect();
    let spec = WorkerSpec {
        contract: CONTRACT_MAJOR,
        app: "hub".into(),
        socket: socket.clone(),
        release_dir: dir.path().to_path_buf(),
        site_dir: None,
        ini: BTreeMap::new(),
        bindings: Vec::new(),
        env: env.clone(),
    };
    let settings = FrontSettings::from_env(&env).expect("valid settings");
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
    Front {
        _dir: dir,
        socket,
        task,
    }
}

/// What the echo worker saw.
struct Echo {
    pid: u64,
    argv: Vec<String>,
    env: Vec<(String, String)>,
    params: Vec<(String, String)>,
    body: Vec<u8>,
}

fn pairs(value: &serde_json::Value) -> Vec<(String, String)> {
    serde_json::from_value(value.clone()).expect("pairs")
}

async fn send(socket: &Path, params: &[(&str, &str)], body: Vec<u8>) -> Echo {
    let mut all: Vec<(Vec<u8>, Vec<u8>)> = vec![
        (b"REQUEST_METHOD".to_vec(), b"POST".to_vec()),
        (b"REQUEST_URI".to_vec(), b"/wp-json/".to_vec()),
        (
            b"CONTENT_LENGTH".to_vec(),
            body.len().to_string().into_bytes(),
        ),
    ];
    all.extend(
        params
            .iter()
            .map(|(k, v)| (k.as_bytes().to_vec(), v.as_bytes().to_vec())),
    );
    let chunks: Vec<io::Result<Bytes>> = body
        .chunks(64 * 1024)
        .map(|chunk| Ok(Bytes::copy_from_slice(chunk)))
        .collect();
    let mut response = Client::request(socket, all, futures_util::stream::iter(chunks))
        .await
        .expect("the front accepts the request");
    let mut stdout = Vec::new();
    let mut ended = false;
    while let Some(event) = response.next().await {
        match event.expect("a response event") {
            Event::Stdout(bytes) => stdout.extend_from_slice(&bytes),
            Event::Stderr(_) => {}
            Event::End(end) => {
                assert_eq!(end.protocol_status, 0, "the request completed");
                ended = true;
            }
        }
    }
    assert!(ended, "the response ended");
    let split = stdout
        .windows(4)
        .position(|w| w == b"\r\n\r\n")
        .expect("CGI headers")
        + 4;
    let rest = &stdout[split..];
    let newline = rest
        .iter()
        .position(|b| *b == b'\n')
        .expect("the JSON line");
    let line: serde_json::Value = serde_json::from_slice(&rest[..newline]).expect("JSON");
    Echo {
        pid: line["pid"].as_u64().expect("pid"),
        argv: serde_json::from_value(line["argv"].clone()).expect("argv"),
        env: pairs(&line["env"]),
        params: pairs(&line["params"]),
        body: rest[newline + 1..].to_vec(),
    }
}

#[tokio::test]
async fn reserved_params_never_reach_the_worker_except_the_mount() {
    let front = start_front(&[]).await;
    let echo = send(
        &front.socket,
        &[
            ("SPEEDYSPEC_ASSERTION", "x"),
            ("SPEEDYSPEC_FRONT_PROOF", "y"),
            ("SPEEDYSPEC_MEMBER_BLOG", "2"),
            ("HTTP_X_SS_ASSERTION", "z"),
            ("SPEEDYSPEC_MOUNT", "/"),
        ],
        Vec::new(),
    )
    .await;
    let names: BTreeSet<&str> = echo.params.iter().map(|(k, _)| k.as_str()).collect();
    for reserved in [
        "SPEEDYSPEC_ASSERTION",
        "SPEEDYSPEC_FRONT_PROOF",
        "SPEEDYSPEC_MEMBER_BLOG",
        "HTTP_X_SS_ASSERTION",
    ] {
        assert!(!names.contains(reserved), "{reserved} reached the worker");
    }
    assert!(
        echo.params
            .iter()
            .any(|(k, v)| k == "SPEEDYSPEC_MOUNT" && v == "/"),
        "SPEEDYSPEC_MOUNT is kept: {:?}",
        echo.params
    );
    assert!(
        echo.params
            .iter()
            .any(|(k, v)| k == "REQUEST_METHOD" && v == "POST"),
        "other params are kept"
    );
}

#[tokio::test]
async fn twenty_concurrent_requests_complete_on_four_hub_workers() {
    let front = start_front(&[("SPEEDYSPEC_FRONT_HUB_MAX", "4")]).await;
    let mut tasks = Vec::new();
    for i in 0..20 {
        let socket = front.socket.clone();
        tasks.push(tokio::spawn(async move {
            let body = format!("request {i}").into_bytes();
            let echo = send(&socket, &[("ECHO_SLEEP_MS", "100")], body.clone()).await;
            assert_eq!(echo.body, body, "each request gets its own answer");
            echo.pid
        }));
    }
    let mut pids = BTreeSet::new();
    for task in tasks {
        pids.insert(task.await.expect("the request completes"));
    }
    assert!(
        (2..=4).contains(&pids.len()),
        "the hub pool grew to at most 4 workers: {pids:?}"
    );
}

#[tokio::test]
async fn a_one_mebibyte_body_arrives_intact() {
    let front = start_front(&[]).await;
    let body: Vec<u8> = (0..1024 * 1024).map(|i| (i * 31 % 251) as u8).collect();
    let echo = send(&front.socket, &[], body.clone()).await;
    assert_eq!(echo.body.len(), body.len());
    assert!(echo.body == body, "the body arrives byte for byte");
}

#[tokio::test]
async fn workers_get_the_front_key_in_their_environment_never_in_argv() {
    let front = start_front(&[]).await;
    let echo = send(&front.socket, &[], Vec::new()).await;
    let key = echo
        .env
        .iter()
        .find(|(k, _)| k == "SPEEDYSPEC_FRONT_KEY")
        .map(|(_, v)| v.clone())
        .expect("the worker's environment has SPEEDYSPEC_FRONT_KEY");
    assert_eq!(key.len(), 64, "32 bytes, hex");
    assert!(
        key.bytes().all(|b| b.is_ascii_hexdigit()),
        "hex: the key is {} characters",
        key.len()
    );
    for arg in &echo.argv {
        assert!(
            !arg.contains(&key) && !arg.contains("SPEEDYSPEC_FRONT_KEY"),
            "the front key is not in argv"
        );
    }
}

#[tokio::test]
async fn a_spec_front_key_is_replaced_by_the_fronts_own() {
    let front = start_front(&[("SPEEDYSPEC_FRONT_KEY", "chosen-by-the-spec")]).await;
    let echo = send(&front.socket, &[], Vec::new()).await;
    let keys: Vec<&str> = echo
        .env
        .iter()
        .filter(|(k, _)| k == "SPEEDYSPEC_FRONT_KEY")
        .map(|(_, v)| v.as_str())
        .collect();
    assert_eq!(keys.len(), 1);
    assert_ne!(keys[0], "chosen-by-the-spec");
}

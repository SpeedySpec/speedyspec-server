//! The front's overhead, with `echo_worker` standing in for the PHP workers. Reported, never a gate.
//!
//! - `hub/direct` and `hub/front`: the same request sent to one hub worker's socket, and through the front (which
//!   proxies it to the hub's pool).
//! - `member/front`: a request for a member installation through the front: the admit hop to the hub (a 204 with a
//!   signed assertion), then the member hop. The member's pool is warmed first, so this is the steady state.
//!   Compare it with `hub/front`.
//! - Cold: the first member request on a fresh front (the launch fetch and the pool start), printed once.
//!
//! Criterion times each case; the median and p95 of single requests are measured and printed after it, since
//! Criterion reports neither p95 nor the median of single requests.
//!
//! `echo_worker` is a test target, so build it for this profile first: `cargo test --release --no-run -p
//! speedyspec-php-front`, then `cargo bench -p speedyspec-php-front`. `ECHO_WORKER=<path>` names it (required when more than one `echo_worker-*` sits beside the bench; `--message-format=json` on that test build prints the path). Every answer is checked (clean end, 200, the right installation's worker) before it is timed.
//! `SPEEDYSPEC_BENCH_SAMPLES` sets the single-request samples per case (default 2000).

use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use bytes::Bytes;
use criterion::Criterion;
use speedyspec_fastcgi::{Client, Event};
use speedyspec_php_front::{FrontSettings, run_front};
use speedyspec_runtime_contract::{CONTRACT_MAJOR, WorkerSpec};

const HUB: &str = "0d6f1e2a-3b4c-4d5e-8f60-718293a4b5c6";
const MEMBER: &str = "00000001-55a4-4a7e-9c1e-1f2d3c4b5a69";
const ADMIN: &str = "https://admin.example";
const HUB_URI: &str = "/wp-json/wp/v2/posts";
const MEMBER_URI: &str = "/wp-json/ss-admin-api/v1/sites/1/router";

fn echo_worker() -> PathBuf {
    if let Some(path) = std::env::var_os("ECHO_WORKER") {
        return PathBuf::from(path);
    }
    let deps = std::env::current_exe()
        .expect("the bench binary")
        .parent()
        .expect("its directory")
        .to_path_buf();
    let found: Vec<PathBuf> = std::fs::read_dir(&deps)
        .expect("the deps directory")
        .filter_map(Result::ok)
        .filter(|entry| {
            let name = entry.file_name().to_string_lossy().into_owned();
            name.starts_with("echo_worker-") && !name.contains('.')
        })
        .map(|entry| entry.path())
        .collect();
    match found.as_slice() {
        [one] => one.clone(),
        _ => panic!(
            "set ECHO_WORKER to the echo_worker test binary (found {found:?} beside the bench); \
             `cargo test --release --no-run -p speedyspec-php-front --message-format=json` names it"
        ),
    }
}

/// Sockets, the scripted hub and the member's directory.
struct Place {
    dir: tempfile::TempDir,
    root: tempfile::TempDir,
    script: tempfile::TempDir,
}

impl Place {
    fn new() -> Place {
        // A short path: a unix socket's path is limited to about 100 bytes, and macOS's temp dir is long.
        let base = std::env::temp_dir();
        let base = if base.as_os_str().len() > 40 {
            PathBuf::from("/tmp")
        } else {
            base
        };
        let dir = tempfile::Builder::new()
            .prefix("ssb")
            .tempdir_in(base)
            .unwrap();
        let root = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(root.path().join(MEMBER).join("wp-content")).unwrap();
        let script = tempfile::tempdir().unwrap();
        std::fs::write(
            script.path().join("admit.json"),
            serde_json::json!({
                "status": 204,
                "headers": [],
                "decision": {
                    "hub_rest_origin": "https://hub.example",
                    "installation": MEMBER,
                    "revision": 1,
                    "claims": {
                        "aud": MEMBER, "sub": 5, "mem": 1, "rol": "administrator", "acc": "rw", "grv": 1,
                        "abs": format!("{ADMIN}/wp-admin/"),
                    },
                },
            })
            .to_string(),
        )
        .unwrap();
        std::fs::write(
            script.path().join("launch.json"),
            serde_json::json!({
                "status": 200,
                "headers": [["Content-Type", "application/json"]],
                "body": {
                    "installation": MEMBER,
                    "revision": 1,
                    "database": {
                        "host": "db", "database": "member1", "user": "member", "table_prefix": "wp_",
                        "charset": null, "collate": null, "access": "read-write",
                    },
                    "network": null,
                    "home": "https://m.example",
                    "site_url": "https://m.example",
                    "password": "the-members-db-password",
                    "fingerprint": "0123456789abcdef",
                },
            })
            .to_string(),
        )
        .unwrap();
        Place { dir, root, script }
    }

    fn env(&self) -> Vec<(String, String)> {
        vec![
            ("SPEEDYSPEC_INSTALLATION_ID".into(), HUB.into()),
            (
                "SPEEDYSPEC_INSTALLATIONS_ROOT".into(),
                self.root.path().display().to_string(),
            ),
            (
                "ECHO_HUB_SCRIPT".into(),
                self.script.path().display().to_string(),
            ),
        ]
    }

    async fn front(&self) -> Front {
        let env = self.env();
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
        wait_for(&socket, async |s| {
            Client::get_values(s, &["FCGI_MPXS_CONNS"]).await.is_ok()
        })
        .await;
        Front { socket, task }
    }

    /// One hub worker, started on its own socket with no front.
    async fn direct_worker(&self) -> Direct {
        use std::io::Write;
        let spec = WorkerSpec {
            contract: CONTRACT_MAJOR,
            app: "hub".into(),
            socket: self.dir.path().join("direct.sock"),
            release_dir: self.dir.path().to_path_buf(),
            site_dir: None,
            ini: Default::default(),
            bindings: Vec::new(),
            env: self.env(),
        };
        // The front's workers get a cleared environment and the spec's `env`; so does this one, or its answers (which
        // echo the whole environment) would be larger than the front's.
        let mut child = Command::new(echo_worker())
            .env_clear()
            .arg("worker")
            .stdin(Stdio::piped())
            .spawn()
            .expect("echo_worker starts");
        child
            .stdin
            .take()
            .unwrap()
            .write_all(serde_json::to_string(&spec).unwrap().as_bytes())
            .unwrap();
        wait_for(&spec.socket, async |s| s.exists()).await;
        Direct {
            socket: spec.socket,
            child,
        }
    }
}

async fn wait_for<F>(socket: &Path, ready: F)
where
    F: AsyncFn(&Path) -> bool,
{
    let deadline = Instant::now() + Duration::from_secs(20);
    while !ready(socket).await {
        assert!(Instant::now() < deadline, "not ready in time");
        tokio::time::sleep(Duration::from_millis(20)).await;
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

struct Direct {
    socket: PathBuf,
    child: Child,
}

impl Drop for Direct {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// `GET uri`, read to the end. Panics unless the answer is a 200 from the worker of `installation` (the echo carries
/// the worker's `SPEEDYSPEC_INSTALLATION_ID`), so a wrong answer is never timed. Returns the answer's size.
async fn get(socket: &Path, uri: &str, installation: &str) -> usize {
    let params: Vec<(Vec<u8>, Vec<u8>)> = vec![
        (b"REQUEST_METHOD".to_vec(), b"GET".to_vec()),
        (b"REQUEST_URI".to_vec(), uri.as_bytes().to_vec()),
        (b"CONTENT_LENGTH".to_vec(), b"0".to_vec()),
        (b"HTTP_HOST".to_vec(), b"hub.example".to_vec()),
        (b"HTTP_COOKIE".to_vec(), b"wordpress_logged_in=abc".to_vec()),
    ];
    let none: Vec<std::io::Result<Bytes>> = Vec::new();
    let mut response = Client::request(socket, params, futures_util::stream::iter(none))
        .await
        .expect("the request is sent");
    let mut out = Vec::new();
    let mut end = None;
    while let Some(event) = response.next().await {
        match event.expect("an event") {
            Event::Stdout(bytes) => out.extend_from_slice(&bytes),
            Event::Stderr(_) => {}
            Event::End(status) => {
                end = Some((status.app_status, status.protocol_status));
                break;
            }
        }
    }
    let text = String::from_utf8_lossy(&out);
    assert_eq!(end, Some((0, 0)), "the request did not end cleanly: {text}");
    let (head, body) = text.split_once("\r\n\r\n").expect("a CGI answer");
    // A CGI answer without a `Status` line is a 200.
    assert!(
        head.lines()
            .all(|line| !line.starts_with("Status:") || line.starts_with("Status: 200")),
        "not a 200: {text}"
    );
    assert!(
        body.contains(&format!(
            "[\"SPEEDYSPEC_INSTALLATION_ID\",\"{installation}\"]"
        )),
        "answered by the wrong worker, not {installation}: {text}"
    );
    out.len()
}

/// Median and p95 of `samples` single requests, in microseconds.
fn percentiles(
    rt: &tokio::runtime::Runtime,
    socket: &Path,
    uri: &str,
    installation: &str,
    samples: usize,
) -> (f64, f64) {
    assert!(
        samples >= 20,
        "SPEEDYSPEC_BENCH_SAMPLES must be at least 20 for a p95, got {samples}"
    );
    let mut times: Vec<f64> = (0..samples)
        .map(|_| {
            let start = Instant::now();
            rt.block_on(get(socket, uri, installation));
            start.elapsed().as_secs_f64() * 1e6
        })
        .collect();
    times.sort_by(f64::total_cmp);
    (times[samples / 2], times[samples * 95 / 100])
}

fn main() {
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let place = Place::new();
    let direct = rt.block_on(place.direct_worker());
    let front = rt.block_on(place.front());
    // Warm both pools: the hub's workers, and the member's (the launch fetch and its pool start).
    for _ in 0..20 {
        rt.block_on(get(&direct.socket, HUB_URI, HUB));
        rt.block_on(get(&front.socket, HUB_URI, HUB));
    }
    let cold = Instant::now();
    rt.block_on(get(&front.socket, MEMBER_URI, MEMBER));
    println!(
        "cold (first member request: launch fetch and pool start): {:.1} ms",
        cold.elapsed().as_secs_f64() * 1e3
    );
    for _ in 0..20 {
        rt.block_on(get(&front.socket, MEMBER_URI, MEMBER));
    }

    let cases: [(&str, &Path, &str, &str); 3] = [
        ("hub/direct", &direct.socket, HUB_URI, HUB),
        ("hub/front", &front.socket, HUB_URI, HUB),
        ("member/front", &front.socket, MEMBER_URI, MEMBER),
    ];
    let mut c = Criterion::default()
        .warm_up_time(Duration::from_millis(500))
        .measurement_time(Duration::from_secs(3))
        .sample_size(30)
        .configure_from_args();
    for (name, socket, uri, who) in cases {
        c.bench_function(name, |b| b.iter(|| rt.block_on(get(socket, uri, who))));
    }
    c.final_summary();

    let samples = std::env::var("SPEEDYSPEC_BENCH_SAMPLES")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(2000);
    println!("single requests, {samples} samples each (microseconds):");
    for (name, socket, uri, who) in cases {
        let (median, p95) = percentiles(&rt, socket, uri, who, samples);
        println!("{name:14} median {median:9.1}  p95 {p95:9.1}");
    }
}

//! The admin shell's `router` and `translations` routes: stock WordPress's `wp-admin/v1` against SpeedySpec's
//! `ss-admin-api/v1`. Reported, never a gate.
//!
//! What each side runs (read the numbers with this in mind):
//! - `stock`: the prepared WordPress fork's own `wp-admin/v1` controllers, in a Docker project (nginx, php-fpm, MySQL;
//!   local images, started by you), over HTTP/1.0 to its published port. Every request boots WordPress.
//! - `speedyspec`: a `speedyspec-php-runtime worker` with `SPEEDYSPEC_APP_ROLE=admin-api` serving the parity crate's
//!   stand-in front controller (`fixtures/apps/admin-api/index.php`), over FastCGI to its socket. The routes, REST
//!   server and gate are the real native ones; the front controller is a small stand-in for WordPress, which cannot
//!   boot in the runtime yet, and it opens no database. The `stock` side reads the same routes from a booted site with
//!   MySQL behind it, so the gap includes WordPress's own boot as well as the route.
//!
//! Authentication is not bound on the SpeedySpec side, so only signed-out requests are measured: `router` answers 401
//! (WordPress's permission check) and `translations` answers 200/304 for the public `wp-admin-site` domain and 401 for
//! `default`. Signed-in cases (a router page, `default` translations for a user) are not measured.
//!
//! Environment: `SPEEDYSPEC_BENCH_STOCK_URL=http://localhost:8996` (unset: only the SpeedySpec side runs) and, for the
//! cold stock case, `SPEEDYSPEC_BENCH_STOCK_PHP=<php-fpm container name>` (restarted before each cold sample; use
//! only your own project's container). Criterion times warm requests (`<case>/<side>`); the cold cases are measured
//! once per fresh process or restart (`SPEEDYSPEC_BENCH_COLD=<samples>`, set it to run them; unset, they are skipped) and printed.

use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use criterion::Criterion;
use speedyspec_admin_parity::transport::{FastCgiTarget, HttpTarget, Request, Response, Target};

const BIN: &str = env!("CARGO_BIN_EXE_speedyspec-php-runtime");
const PUBLIC_DOMAIN: &str = "wp-admin-site";

/// A worker serving the stand-in; killed when dropped.
struct Worker {
    child: Child,
    target: FastCgiTarget,
    _dir: tempfile::TempDir,
}

impl Worker {
    /// Spawns a worker and waits until it answers a request, returning it with the time that took.
    fn start() -> (Worker, Duration) {
        Worker::start_with(&request(
            "/wp-json/ss-admin-api/v1/router",
            "path=index.php",
            &[],
        ))
    }

    /// [`Worker::start`] with `probe` as the request that shows the worker is up: its answer is the first one.
    fn start_with(probe: &Request) -> (Worker, Duration) {
        let started = Instant::now();
        let app = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../speedyspec-admin-parity/fixtures/apps/admin-api")
            .canonicalize()
            .expect("the parity stand-in app");
        let dir = tempfile::tempdir().unwrap();
        let socket = dir.path().join("w.sock");
        let spec = serde_json::json!({
            "contract": 1, "app": "bench", "socket": socket, "release_dir": app, "site_dir": null,
            "ini": {}, "bindings": [], "env": [["SPEEDYSPEC_APP_ROLE", "admin-api"]]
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
        loop {
            if worker.target.send(probe).is_ok() {
                break;
            }
            if let Ok(Some(status)) = worker.child.try_wait() {
                panic!("the worker exited: {status}");
            }
            assert!(
                started.elapsed() < Duration::from_secs(60),
                "the worker never answered"
            );
            std::thread::sleep(Duration::from_millis(10));
        }
        let up = started.elapsed();
        (worker, up)
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        self.child.kill().ok();
        self.child.wait().ok();
    }
}

fn request(path: &str, query: &str, headers: &[(&str, &str)]) -> Request {
    Request {
        method: "GET".into(),
        path: path.into(),
        query: query.into(),
        headers: headers
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect(),
        body: Vec::new(),
    }
}

/// One case: a route's path on each side, the query, and the status both are expected to answer.
struct Case {
    name: &'static str,
    route: &'static str,
    query: String,
    /// `If-None-Match` from the ETag the same side answered for this request, when set.
    conditional: bool,
    status: u16,
}

fn cases() -> Vec<Case> {
    let public = format!("domain={PUBLIC_DOMAIN}&locale=en_US");
    vec![
        Case {
            name: "router/signed-out-with-path",
            route: "/router",
            query: "path=index.php".into(),
            conditional: false,
            status: 401,
        },
        Case {
            name: "router/signed-out-no-path",
            route: "/router",
            query: String::new(),
            conditional: false,
            status: 401,
        },
        Case {
            name: "translations/public-domain-200",
            route: "/translations",
            query: public.clone(),
            conditional: false,
            status: 200,
        },
        Case {
            name: "translations/public-domain-304",
            route: "/translations",
            query: public,
            conditional: true,
            status: 304,
        },
        Case {
            name: "translations/default-signed-out-401",
            route: "/translations",
            query: "domain=default&locale=en_US".into(),
            conditional: false,
            status: 401,
        },
    ]
}

#[derive(Clone, Copy, PartialEq)]
enum Side {
    Stock,
    SpeedySpec,
}

impl Side {
    fn name(self) -> &'static str {
        match self {
            Side::Stock => "stock",
            Side::SpeedySpec => "speedyspec",
        }
    }

    fn path(self, route: &str) -> String {
        match self {
            Side::Stock => format!("/wp-json/wp-admin/v1{route}"),
            Side::SpeedySpec => format!("/wp-json/ss-admin-api/v1{route}"),
        }
    }
}

/// The request for `case` on `side`; a conditional case first asks once for the ETag.
fn prepare(case: &Case, side: Side, target: &dyn Target) -> Request {
    let path = side.path(case.route);
    let mut req = request(&path, &case.query, &[("Host", "localhost")]);
    if case.conditional {
        let first = target.send(&req).expect("the unconditional request");
        let etag = first.header("ETag").expect("an ETag").to_owned();
        req.headers.push(("If-None-Match".into(), etag));
    }
    let answer = target.send(&req).expect("the request");
    let want = case.status;
    if answer.status != want {
        eprintln!(
            "NOTE {} {}: answered {} where {want} was expected",
            side.name(),
            case.name,
            answer.status
        );
    }
    req
}

fn send(target: &dyn Target, req: &Request) -> Response {
    target.send(req).expect("a request")
}

fn median(mut samples: Vec<Duration>) -> Duration {
    samples.sort();
    samples[samples.len() / 2]
}

fn ms(d: Duration) -> String {
    format!("{:.2} ms", d.as_secs_f64() * 1000.0)
}

/// Cold: a fresh process (or restarted php-fpm), then the first request. Printed, not criterion.
fn cold(stock: Option<&HttpTarget>) {
    let samples: usize = std::env::var("SPEEDYSPEC_BENCH_COLD")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(10);
    // Per case, on a fresh worker: the case itself is the readiness probe, so the time is spawn to its first answer.
    for case in cases().iter().filter(|c| !c.conditional) {
        let mut spawn_to_answer = Vec::new();
        for _ in 0..samples {
            let probe = request(
                &Side::SpeedySpec.path(case.route),
                &case.query,
                &[("Host", "localhost")],
            );
            let (worker, up) = Worker::start_with(&probe);
            spawn_to_answer.push(up);
            drop(worker);
        }
        println!(
            "cold  speedyspec  {:<40} spawn to first answer, median {} (min {}, max {})",
            case.name,
            ms(median(spawn_to_answer.clone())),
            ms(*spawn_to_answer.iter().min().unwrap()),
            ms(*spawn_to_answer.iter().max().unwrap())
        );
    }
    let (Some(stock), Ok(container)) = (stock, std::env::var("SPEEDYSPEC_BENCH_STOCK_PHP")) else {
        println!("cold  stock       skipped (SPEEDYSPEC_BENCH_STOCK_PHP not set)");
        return;
    };
    for case in cases().iter().filter(|c| !c.conditional) {
        let req = request(
            &Side::Stock.path(case.route),
            &case.query,
            &[("Host", "localhost")],
        );
        let mut firsts = Vec::new();
        for _ in 0..samples {
            let restarted = Command::new("docker")
                .args(["restart", "-t", "2", &container])
                .stdout(Stdio::null())
                .status()
                .map(|s| s.success())
                .unwrap_or(false);
            assert!(restarted, "could not restart {container}");
            // The container is up before php-fpm listens: wait for a connection, then time the first answer.
            let started = Instant::now();
            let mut answered = false;
            while started.elapsed() < Duration::from_secs(30) {
                let t = Instant::now();
                if let Ok(r) = stock.send(&req)
                    && r.status != 502
                    && r.status != 504
                {
                    firsts.push(t.elapsed());
                    answered = true;
                    break;
                }
                std::thread::sleep(Duration::from_millis(50));
            }
            assert!(answered, "stock never answered after the restart");
        }
        println!(
            "cold  stock       {:<40} first answer after a php-fpm restart, median {} (min {}, max {})",
            case.name,
            ms(median(firsts.clone())),
            ms(*firsts.iter().min().unwrap()),
            ms(*firsts.iter().max().unwrap())
        );
    }
}

fn stock_target() -> Option<HttpTarget> {
    let url = std::env::var("SPEEDYSPEC_BENCH_STOCK_URL").ok()?;
    Some(HttpTarget::new(&url).expect("SPEEDYSPEC_BENCH_STOCK_URL"))
}

fn main() {
    let stock = stock_target();
    if stock.is_none() {
        eprintln!("SPEEDYSPEC_BENCH_STOCK_URL is not set: the stock side is skipped");
    }
    let (worker, up) = Worker::start();
    println!("speedyspec worker up in {}", ms(up));

    let mut c = Criterion::default()
        .warm_up_time(Duration::from_millis(500))
        .measurement_time(Duration::from_secs(3))
        .sample_size(50)
        .configure_from_args();
    for case in cases() {
        let mut group = c.benchmark_group(case.name);
        let ss_req = prepare(&case, Side::SpeedySpec, &worker.target);
        group.bench_function(Side::SpeedySpec.name(), |b| {
            b.iter(|| send(&worker.target, &ss_req))
        });
        if let Some(stock) = &stock {
            let req = prepare(&case, Side::Stock, stock);
            group.bench_function(Side::Stock.name(), |b| b.iter(|| send(stock, &req)));
        }
        group.finish();
    }
    c.final_summary();
    drop(worker);
    if std::env::var_os("SPEEDYSPEC_BENCH_COLD").is_some() {
        cold(stock.as_ref());
    }
}

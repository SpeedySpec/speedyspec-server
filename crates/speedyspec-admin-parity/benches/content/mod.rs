//! The shared harness of the content routes' benches, included by `#[path]` from
//! `speedyspec-admin-posts/benches/posts.rs`, `speedyspec-admin-media/benches/media.rs`,
//! `speedyspec-admin-terms/benches/terms.rs`, `speedyspec-admin-comments/benches/comments.rs`,
//! `speedyspec-admin-links/benches/links.rs` and `speedyspec-admin-dashboard/benches/dashboard.rs`: stock WordPress's
//! `wp-admin/v1` against SpeedySpec's `ss-admin-api/v1`, over the same MySQL data, signed in as the administrator
//! unless a case is `signed_out`. Reported, never a gate.
//!
//! What each side runs (read the numbers with this in mind):
//! - `stock`: WordPress's own `wp-admin/v1` controllers in a Docker project (nginx, php-fpm, MySQL; the content
//!   recording site, `fixtures/recording/content/`, seeded and left up), over HTTP/1.0 to its published port, signed in
//!   through `wp-login.php` with a REST nonce. Every request boots WordPress.
//! - `speedyspec`: a `speedyspec-php-runtime worker` with `SPEEDYSPEC_APP_ROLE=admin-api` serving the content parity
//!   replay's stand-in app (`fixtures/apps/admin-api-content`) over the stock site's MySQL (`DB_*`) and its `src/`
//!   classes (`SPEEDYSPEC_BENCH_WORDPRESS`), over FastCGI. The routes, REST server, posts, options and users are the
//!   real native ones; the front controller is a small stand-in for WordPress (it cannot boot in the runtime yet) that
//!   signs in the administrator with `wp_set_current_user()`, so no cookie or nonce is checked. On every request the
//!   stand-in re-reads the site's `taxonomy.php` and `category-template.php`, strips the functions already declared,
//!   and registers the post types: the warm gap is mostly that overhead, not the native route. Areas the worker does
//!   not bind (`post-editing`, `screen`, `media`, `uploads`, `terms`, `comments`, `list-tables`) are `unavailable`: a
//!   case whose answer is a 501, or only names unavailable areas, is reported "unavailable" and not timed; a 200 that
//!   names unavailable areas beside other parts (a frame) is timed and reported "partial", since it is not the work
//!   stock does.
//! - A case is sent signed in (stock: the session's cookie and REST nonce; SpeedySpec: `X-Parity-User`), or with
//!   neither when `signed_out`; both sides must answer `status`.
//! - Cases that change rows run `before` (SQL through `docker exec` into the stock MySQL container) before every
//!   sample, outside the timing, to put the fixture rows back (a post in the Trash again, an attachment untrashed).
//!
//! PHP boots once per worker, so each side runs in its own process: with `SPEEDYSPEC_BENCH_SIDE` unset this binary
//! starts itself once for `speedyspec` and once for `stock`.
//! - Warm: Criterion times each case without a `before` (`<case>/<side>`), then `SPEEDYSPEC_BENCH_SAMPLES` (default
//!   100) single requests are timed one by one and printed as a median and a 95th percentile (`warm` lines).
//! - Cold: measured once per fresh worker or php-fpm restart (`SPEEDYSPEC_BENCH_COLD=<samples>`; unset, skipped).
//!
//! Environment:
//! - `SPEEDYSPEC_BENCH_STOCK_URL=http://localhost:8985`: the stock site (unset: only the SpeedySpec side runs);
//! - `SPEEDYSPEC_BENCH_STOCK_USER` / `SPEEDYSPEC_BENCH_STOCK_PASSWORD`: its administrator (default `admin` /
//!   `password`, the recording seed's local test values);
//! - `SPEEDYSPEC_BENCH_STOCK_PHP=<php-fpm container>`: restarted before each cold stock sample (only your own
//!   project's);
//! - `SPEEDYSPEC_BENCH_MYSQL=<mysql container>`: runs each case's `before` (default `ss-p7-bench-mysql-1`);
//! - `SPEEDYSPEC_BENCH_DB_HOST=127.0.0.1:8986`, `SPEEDYSPEC_BENCH_DB_NAME` (default `wordpress_develop`),
//!   `SPEEDYSPEC_BENCH_DB_USER` (default `root`), `SPEEDYSPEC_BENCH_DB_PASSWORD` (default `password`): the stock site's
//!   MySQL, for the worker;
//! - `SPEEDYSPEC_BENCH_WORDPRESS=<site dir>/src`: the stock site's `src/`, for the stand-in app;
//! - `SPEEDYSPEC_BENCH_RUNTIME` (or `SPEEDYSPEC_BENCH_WORKER`): the `speedyspec-php-runtime` binary (default:
//!   `target/release/speedyspec-php-runtime`);
//! - `SPEEDYSPEC_BENCH_WORKER_LOG`: set, the worker's stderr is shown;
//! - `SPEEDYSPEC_BENCH_ADMIN_BASE=http://localhost:8985/wp-admin/`: set, every request on both sides carries it as
//!   `X-SS-Admin-Base` (stock ignores it) and its origin is the worker's admin allow list (`SPEEDYSPEC_ADMIN_ORIGINS`),
//!   as the parity scenarios and `replay.sh` do; an answer's admin URLs are root-relative on both sides with it or
//!   without it (Ruling R5);
//! - `SPEEDYSPEC_BENCH_PLUGINS=dashboard-http-stub`: set, every request on both sides carries it as `X-Parity-Plugins`,
//!   and the recorder (`fixtures/mu-plugins/parity-recorder.php`) loads those fixture plugins from the site's
//!   `parity-plugins` (record.sh copies them there) or, in the stand-in, from `fixtures/plugins`, without recording.
//!
//! The first launch of a newly built worker binary can take minutes on macOS: start it once by hand
//! (`"$SPEEDYSPEC_BENCH_RUNTIME" --help`) after each build.

use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use criterion::Criterion;
use speedyspec_admin_parity::exchange::Session;
use speedyspec_admin_parity::record::{Credentials, sign_in};
use speedyspec_admin_parity::transport::{FastCgiTarget, HttpTarget, Request, Response, Target};

/// One case: the route, the method, the query and the JSON body, and the SQL that puts its rows back before a sample.
pub struct Case {
    pub name: &'static str,
    pub method: &'static str,
    pub route: &'static str,
    pub query: &'static str,
    pub body: &'static str,
    pub before: &'static str,
    /// Sent with no session (stock) and no `X-Parity-User` (SpeedySpec): the signed-out path.
    pub signed_out: bool,
    /// The status both sides answer (200, or 401 for the signed-out path).
    pub status: u16,
}

fn env_or(key: &str, default: &str) -> String {
    std::env::var(key).unwrap_or_else(|_| default.to_owned())
}

fn worker_binary() -> PathBuf {
    std::env::var_os("SPEEDYSPEC_BENCH_RUNTIME")
        .or_else(|| std::env::var_os("SPEEDYSPEC_BENCH_WORKER"))
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../../target/release/speedyspec-php-runtime")
        })
}

/// `SPEEDYSPEC_BENCH_PLUGINS`: the fixture plugins every request names (`X-Parity-Plugins`), when set.
fn plugins() -> Option<String> {
    std::env::var("SPEEDYSPEC_BENCH_PLUGINS")
        .ok()
        .filter(|plugins| !plugins.is_empty())
}

/// `SPEEDYSPEC_BENCH_ADMIN_BASE`: the admin base every request names (`X-SS-Admin-Base`), when set.
fn admin_base() -> Option<String> {
    std::env::var("SPEEDYSPEC_BENCH_ADMIN_BASE")
        .ok()
        .filter(|base| !base.is_empty())
}

/// The scheme and authority of `url` (`http://localhost:8985` of `http://localhost:8985/wp-admin/`).
fn origin_of(url: &str) -> &str {
    let authority = url.find("://").map_or(0, |at| at + 3);
    url[authority..]
        .find('/')
        .map_or(url, |end| &url[..authority + end])
}

/// The stand-in app the worker serves, in the parity crate (it reads its neighbours by relative path).
fn app_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../speedyspec-admin-parity/fixtures/apps/admin-api-content")
        .canonicalize()
        .expect("the parity crate's admin-api-content app")
}

/// Runs `sql` on the stock site's MySQL (outside any timing).
fn run_sql(sql: &str) {
    if sql.is_empty() {
        return;
    }
    let container = env_or("SPEEDYSPEC_BENCH_MYSQL", "ss-p7-bench-mysql-1");
    let status = Command::new("docker")
        .args([
            "exec",
            &container,
            "mysql",
            "-uroot",
            "-ppassword",
            "wordpress_develop",
            "-e",
            sql,
        ])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .expect("docker");
    assert!(status.success(), "the before SQL failed on {container}");
}

/// A worker serving the stand-in app; killed when dropped.
struct Worker {
    child: Child,
    target: FastCgiTarget,
    _socket_dir: tempfile::TempDir,
}

impl Worker {
    /// Spawns a worker and sends `probe` until it answers, returning it with the time from the spawn to that answer
    /// and the answer.
    fn start(probe: &Request) -> (Worker, Duration, Response) {
        let started = Instant::now();
        let app = app_dir();
        let wordpress = env_or("SPEEDYSPEC_BENCH_WORDPRESS", "");
        let socket_dir = tempfile::tempdir().expect("a temporary folder");
        let socket = socket_dir.path().join("w.sock");
        let mut env = vec![
            ["SPEEDYSPEC_APP_ROLE".to_owned(), "admin-api".to_owned()],
            ["PARITY_WORDPRESS".to_owned(), wordpress.clone()],
        ];
        if let Some(origin) = admin_base().as_deref().map(origin_of) {
            env.push(["SPEEDYSPEC_ADMIN_ORIGINS".to_owned(), origin.to_owned()]);
        }
        let spec = serde_json::json!({
            "contract": 1, "app": "bench", "socket": socket, "release_dir": app, "site_dir": null,
            "ini": {}, "bindings": [], "env": env
        })
        .to_string();
        let database = [
            (
                "DB_HOST",
                env_or("SPEEDYSPEC_BENCH_DB_HOST", "127.0.0.1:8986"),
            ),
            (
                "DB_NAME",
                env_or("SPEEDYSPEC_BENCH_DB_NAME", "wordpress_develop"),
            ),
            ("DB_USER", env_or("SPEEDYSPEC_BENCH_DB_USER", "root")),
            (
                "DB_PASSWORD",
                env_or("SPEEDYSPEC_BENCH_DB_PASSWORD", "password"),
            ),
            ("DB_CHARSET", "utf8mb4".to_owned()),
            ("PARITY_WORDPRESS", wordpress),
        ];
        let child = Command::new(worker_binary())
            .args(["worker", "--spec", &spec])
            .envs(database.iter().map(|(k, v)| (*k, v.as_str())))
            .stderr(
                if std::env::var_os("SPEEDYSPEC_BENCH_WORKER_LOG").is_some() {
                    Stdio::inherit()
                } else {
                    Stdio::null()
                },
            )
            .spawn()
            .expect("the worker");
        let mut worker = Worker {
            child,
            target: FastCgiTarget {
                socket,
                script: app.join("index.php"),
            },
            _socket_dir: socket_dir,
        };
        loop {
            if let Ok(answer) = worker.target.send(probe) {
                return (worker, started.elapsed(), answer);
            }
            if let Ok(Some(status)) = worker.child.try_wait() {
                panic!("the worker exited: {status}");
            }
            assert!(
                started.elapsed() < Duration::from_secs(240),
                "the worker never answered"
            );
            std::thread::sleep(Duration::from_millis(5));
        }
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        self.child.kill().ok();
        self.child.wait().ok();
    }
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

    fn request(self, case: &Case, session: Option<&Session>) -> Request {
        let path = match self {
            Side::Stock => format!("/wp-json/wp-admin/v1{}", case.route),
            Side::SpeedySpec => format!("/wp-json/ss-admin-api/v1{}", case.route),
        };
        let mut headers = Vec::new();
        let session = session.filter(|_| !case.signed_out);
        if self == Side::SpeedySpec {
            headers.push(("Host".to_owned(), "localhost".to_owned()));
            if !case.signed_out {
                headers.push(("X-Parity-User".to_owned(), "administrator".to_owned()));
            }
        }
        if let Some(session) = session {
            if let Some(cookies) = session.cookie_header() {
                headers.push(("Cookie".to_owned(), cookies));
            }
            if let Some(nonce) = &session.rest_nonce {
                headers.push(("X-WP-Nonce".to_owned(), nonce.clone()));
            }
        }
        if let Some(base) = admin_base() {
            headers.push(("X-SS-Admin-Base".to_owned(), base));
        }
        if let Some(plugins) = plugins() {
            headers.push(("X-Parity-Plugins".to_owned(), plugins));
        }
        if !case.body.is_empty() {
            headers.push(("Content-Type".to_owned(), "application/json".to_owned()));
        }
        Request {
            method: case.method.into(),
            path,
            query: case.query.to_owned(),
            headers,
            body: case.body.as_bytes().to_vec(),
        }
    }
}

/// The areas an answer says it went without: a 501's `data.area`, or a body that holds only `unavailable`.
fn unavailable(answer: &Response) -> Option<String> {
    let body: serde_json::Value = serde_json::from_slice(&answer.body).unwrap_or_default();
    if answer.status == 501 {
        return Some(format!(
            "501 area {}",
            body.pointer("/data/area")
                .unwrap_or(&serde_json::Value::Null)
        ));
    }
    if answer.status == 200
        && let Some(object) = body.as_object()
        && object.len() == 1
        && let Some(areas) = object.get("unavailable")
    {
        return Some(format!("200 unavailable {areas}"));
    }
    None
}

/// The areas a 200 went without while it still answered other parts (a frame): timed, but not stock's work.
fn partial(answer: &Response) -> Option<String> {
    let body: serde_json::Value = serde_json::from_slice(&answer.body).unwrap_or_default();
    let areas = body.get("unavailable")?;
    (answer.status == 200 && areas.as_array().is_some_and(|a| !a.is_empty()))
        .then(|| format!("unavailable {areas}"))
}

/// Sends `request` and requires `status`.
fn send(target: &dyn Target, request: &Request, status: u16) -> Response {
    let answer = target.send(request).expect("a request");
    assert_eq!(
        answer.status,
        status,
        "{} {}: {}",
        request.method,
        request.path,
        String::from_utf8_lossy(&answer.body)
    );
    answer
}

fn describe(side: Side, case: &Case, answer: &Response) {
    let note = unavailable(answer)
        .map(|why| format!("UNAVAILABLE ({why})"))
        .or_else(|| partial(answer).map(|why| format!("PARTIAL ({why})")))
        .unwrap_or_else(|| "answers".to_owned());
    println!(
        "answer {:<10}  {:<22} status {} {} bytes: {note}",
        side.name(),
        case.name,
        answer.status,
        answer.body.len()
    );
}

fn percentile(samples: &[Duration], p: usize) -> Duration {
    let mut sorted = samples.to_vec();
    sorted.sort();
    let rank = (p * sorted.len()).div_ceil(100).max(1);
    sorted[rank - 1]
}

fn ms(d: Duration) -> String {
    format!("{:.2} ms", d.as_secs_f64() * 1000.0)
}

fn print_samples(kind: &str, side: Side, case: &Case, what: &str, samples: &[Duration]) {
    println!(
        "{kind:<5} {:<10}  {:<22} {what}, median {} p95 {} (min {}, max {}, n {})",
        side.name(),
        case.name,
        ms(percentile(samples, 50)),
        ms(percentile(samples, 95)),
        ms(*samples.iter().min().unwrap()),
        ms(*samples.iter().max().unwrap()),
        samples.len()
    );
}

fn cold_samples() -> Option<usize> {
    std::env::var("SPEEDYSPEC_BENCH_COLD")
        .ok()
        .map(|v| v.parse().unwrap_or(10))
}

fn warm_samples() -> usize {
    std::env::var("SPEEDYSPEC_BENCH_SAMPLES")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(100)
}

fn criterion() -> Criterion {
    Criterion::default()
        .warm_up_time(Duration::from_millis(500))
        .measurement_time(Duration::from_secs(3))
        .sample_size(50)
        .configure_from_args()
}

/// `count` requests, each timed on its own, `case.before` run before each outside the timing.
fn time_each(target: &dyn Target, case: &Case, request: &Request, count: usize) -> Vec<Duration> {
    (0..count)
        .map(|_| {
            run_sql(case.before);
            let t = Instant::now();
            send(target, request, case.status);
            t.elapsed()
        })
        .collect()
}

/// Times each case warm on `target` (the cases the side answers): Criterion for those with no `before`, then
/// one-by-one samples for the median and 95th percentile.
fn warm(side: Side, cases: &[Case], target: &dyn Target, session: Option<&Session>) {
    let mut c = criterion();
    let mut each = Vec::new();
    for case in cases {
        let request = side.request(case, session);
        run_sql(case.before);
        let first = target.send(&request).expect("a request");
        describe(side, case, &first);
        if unavailable(&first).is_some() || first.status != case.status {
            continue;
        }
        if case.before.is_empty() {
            let mut group = c.benchmark_group(case.name);
            group.bench_function(side.name(), |b| {
                b.iter(|| send(target, &request, case.status))
            });
            group.finish();
        }
        let what = match partial(&first) {
            Some(why) => format!("one request, PARTIAL ({why})"),
            None => "one request".to_owned(),
        };
        each.push((
            case,
            what,
            time_each(target, case, &request, warm_samples()),
        ));
    }
    c.final_summary();
    for (case, what, samples) in &each {
        print_samples("warm", side, case, what, samples);
    }
}

fn run_speedyspec(cases: &[Case]) {
    let worker = worker_binary();
    if !worker.is_file() {
        eprintln!(
            "the speedyspec side is skipped: no worker at {}",
            worker.display()
        );
        return;
    }
    // The warm worker, started on the first case's request (its first answer is the probe).
    run_sql(cases[0].before);
    let first = Side::SpeedySpec.request(&cases[0], None);
    let (worker, up, answer) = Worker::start(&first);
    println!(
        "speedyspec worker up in {} (status {})",
        ms(up),
        answer.status
    );
    warm(Side::SpeedySpec, cases, &worker.target, None);
    drop(worker);
    if let Some(samples) = cold_samples() {
        for case in cases {
            let request = Side::SpeedySpec.request(case, None);
            let mut times = Vec::new();
            let mut skip = None;
            let mut partly = None;
            for _ in 0..samples {
                run_sql(case.before);
                let (worker, up, answer) = Worker::start(&request);
                if let Some(why) = unavailable(&answer) {
                    skip = Some(why);
                    break;
                }
                assert_eq!(answer.status, case.status, "{}: cold probe", case.name);
                partly = partly.or_else(|| partial(&answer));
                times.push(up);
                drop(worker);
            }
            match skip {
                Some(why) => println!("cold  speedyspec   {:<22} UNAVAILABLE ({why})", case.name),
                None => print_samples(
                    "cold",
                    Side::SpeedySpec,
                    case,
                    &match partly {
                        Some(why) => format!("spawn to first answer, PARTIAL ({why})"),
                        None => "spawn to first answer".to_owned(),
                    },
                    &times,
                ),
            }
        }
    }
}

fn run_stock(cases: &[Case], url: &str) {
    let stock = HttpTarget::new(url).expect("SPEEDYSPEC_BENCH_STOCK_URL");
    let session = sign_in(
        &stock,
        &Credentials {
            username: env_or("SPEEDYSPEC_BENCH_STOCK_USER", "admin"),
            password: env_or("SPEEDYSPEC_BENCH_STOCK_PASSWORD", "password"),
        },
    )
    .expect("signing in on the stock site");
    warm(Side::Stock, cases, &stock, Some(&session));
    let (Some(samples), Ok(container)) =
        (cold_samples(), std::env::var("SPEEDYSPEC_BENCH_STOCK_PHP"))
    else {
        println!(
            "cold  stock       skipped (SPEEDYSPEC_BENCH_COLD or SPEEDYSPEC_BENCH_STOCK_PHP not set)"
        );
        return;
    };
    for case in cases {
        let request = Side::Stock.request(case, Some(&session));
        let mut times = Vec::new();
        for _ in 0..samples {
            run_sql(case.before);
            let restarted = Command::new("docker")
                .args(["restart", "-t", "2", &container])
                .stdout(Stdio::null())
                .status()
                .map(|s| s.success())
                .unwrap_or(false);
            assert!(restarted, "could not restart {container}");
            // The container is up before php-fpm listens: retry until a connection, then time the first answer.
            let started = Instant::now();
            let mut answered = false;
            while started.elapsed() < Duration::from_secs(30) {
                let t = Instant::now();
                if let Ok(r) = stock.send(&request)
                    && r.status != 502
                    && r.status != 504
                {
                    assert_eq!(
                        r.status,
                        case.status,
                        "{}: {}",
                        case.name,
                        String::from_utf8_lossy(&r.body)
                    );
                    times.push(t.elapsed());
                    answered = true;
                    break;
                }
                std::thread::sleep(Duration::from_millis(50));
            }
            assert!(answered, "stock never answered after the restart");
        }
        print_samples(
            "cold",
            Side::Stock,
            case,
            "first answer after a php-fpm restart",
            &times,
        );
    }
}

/// The bench's `main`: one side per process, or both in turn.
pub fn main(what: &str, cases: &[Case]) {
    // `cargo test --benches` and `--all-targets` run this binary without `--bench`: there is nothing to test.
    if !std::env::args().any(|arg| arg == "--bench") {
        println!("the {what} bench runs only under cargo bench");
        return;
    }
    if let Ok(side) = std::env::var("SPEEDYSPEC_BENCH_SIDE") {
        match side.as_str() {
            "speedyspec" => run_speedyspec(cases),
            "stock" => match std::env::var("SPEEDYSPEC_BENCH_STOCK_URL") {
                Ok(url) => run_stock(cases, &url),
                Err(_) => {
                    eprintln!("SPEEDYSPEC_BENCH_STOCK_URL is not set: the stock side is skipped")
                }
            },
            other => panic!("SPEEDYSPEC_BENCH_SIDE: {other} is not stock or speedyspec"),
        }
        return;
    }
    let exe = std::env::current_exe().expect("the bench binary's path");
    let args: Vec<String> = std::env::args().skip(1).collect();
    for side in [Side::SpeedySpec, Side::Stock] {
        let status = Command::new(&exe)
            .args(&args)
            .env("SPEEDYSPEC_BENCH_SIDE", side.name())
            .status()
            .expect("the bench runs");
        assert!(status.success(), "{} failed", side.name());
    }
}

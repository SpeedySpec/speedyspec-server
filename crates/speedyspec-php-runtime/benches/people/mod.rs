//! What the People benches (`users.rs`, `privacy.rs`) share: the two sides, signed in as an administrator, over the
//! same MySQL data. Reported, never a gate.
//!
//! What each side runs (read the numbers with this in mind):
//! - `stock`: the recording site's own `wp-admin/v1` controllers at the pin (`crates/speedyspec-admin-parity/fixtures/
//!   recording/people`, compose project `wp-record-people`: nginx, php-fpm, MySQL), over HTTP/1.0 to its published port.
//!   Every request boots WordPress. Signed in as `admin` on `wp-login.php`, with a `wp_rest` nonce, as the parity
//!   recording signs in its administrator scenarios.
//! - `speedyspec`: a `speedyspec-php-runtime worker` with `SPEEDYSPEC_APP_ROLE=admin-api` and the stock site's
//!   database credentials, so the users area (users, passwords, metadata) and the posts area are the runtime's own,
//!   over the same MySQL. It serves `benches/fixtures/people-app/index.php`, a small WordPress stand-in (WordPress
//!   cannot boot in the runtime yet) that signs in the seeded administrator (user 1) for `X-Parity-User:
//!   administrator`, as the parity replay names its administrator scenarios' user, and dispatches through the runtime's
//!   own REST server. The routes are the real native ones; the privacy delete's `wp_delete_post()` also runs
//!   WordPress's own comment.php and revision.php, which the stand-in loads for privacy requests only (no area
//!   declares them yet).
//!
//! Environment:
//! - `SPEEDYSPEC_BENCH_MYSQL_URL=mysql://root:password@127.0.0.1:8991/wordpress_develop` (required: the
//!   SpeedySpec side's database, the stock site's MySQL);
//! - `SPEEDYSPEC_BENCH_STOCK_URL=http://localhost:8990` (unset: only the SpeedySpec side runs);
//! - `SPEEDYSPEC_BENCH_STOCK_PHP=wp-record-people-php-1`, for the cold stock cases (restarted before each cold sample;
//!   use only your own project's container);
//! - `SPEEDYSPEC_BENCH_COLD=<samples>` runs the cold cases (unset, they are skipped).
//!
//! Criterion times warm requests (`<case>/<side>`); the cold cases are measured once per fresh process or restart and
//! printed.
//!
//! Running them: bring the recording site up from its seed (`fixtures/recording/people/record.sh` with `KEEP=1`, or an
//! existing site dir: `docker compose -p wp-record-people up -d wordpress-develop php mysql cli`, then restore its
//! `seed.sql`, then `docker restart wp-record-people-php-1`), and from the server checkout:
//!
//! ```text
//! SPEEDYSPEC_BENCH_MYSQL_URL=mysql://root:password@127.0.0.1:8991/wordpress_develop \
//! SPEEDYSPEC_BENCH_MYSQL_CONTAINER=wp-record-people-mysql-1 \
//! SPEEDYSPEC_BENCH_WORDPRESS=<site dir>/src \
//! SPEEDYSPEC_BENCH_STOCK_URL=http://localhost:8990 SPEEDYSPEC_BENCH_STOCK_PHP=wp-record-people-php-1 \
//! SPEEDYSPEC_BENCH_COLD=10 cargo bench --config platform.local.toml -p speedyspec-php-runtime \
//!   --bench users --bench privacy
//! ```
//!
//! What the SpeedySpec warm numbers are made of (users routes, measured on this setup by cutting the stand-in at
//! successive points, 100 requests each with a plain FastCGI client, so approximate):
//! - ≈9 ms: the worker's floor with a database. An empty `<?php echo 1;` answers in ≈9 ms on a worker with database
//!   credentials and ≈4 ms on one without, so most of the floor is the database areas' request start. Why it costs
//!   that much is not established: the worker runs on the host and reaches MySQL through the container's published
//!   port, where stock php-fpm reaches it inside the compose network, but that hop has not been measured on its own.
//! - ≈2.5–3 ms: the bench stand-in, not the product. Loading the REST classes and stubs and evaluating the parity
//!   stand-in's WordPress copies cost little (within noise); building `WP_Rewrite` and firing `init` and
//!   `parse_request` cost the rest.
//! - ≈2 ms: building the `WP_REST_Request` in PHP, the runtime's REST dispatch, and the route itself. The route alone
//!   was not separated from the dispatch.
//!
//! Signing in also costs the two sides differently: stock validates the logged-in cookie (its HMAC and the session
//! token in usermeta) and the `wp_rest` nonce on every request; the stand-in trusts `X-Parity-User` through a
//! `determine_current_user` filter and skips the REST authentication.
//!
//! The cold columns: for SpeedySpec, spawning a fresh worker to its first answer; for stock, the first request's own
//! time after a php-fpm restart (cold opcache), not the restart itself. A cold sample that answers another status
//! than the case expects is counted in a NOTE.

#![allow(dead_code)] // Each bench uses part of this module.

use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use speedyspec_admin_parity::exchange::Session;
use speedyspec_admin_parity::record::{Credentials, sign_in};
use speedyspec_admin_parity::transport::{FastCgiTarget, HttpTarget, Request, Response, Target};

const BIN: &str = env!("CARGO_BIN_EXE_speedyspec-php-runtime");

/// The header the stand-in signs its user in by, and the user: the recording site's seeded administrator.
pub const USER_HEADER: (&str, &str) = ("X-Parity-User", "administrator");

/// The worker's database, from `SPEEDYSPEC_BENCH_MYSQL_URL` (`mysql://user:password@host:port/name`), as `DB_*`
/// variables.
pub fn database_env() -> Result<Vec<(String, String)>, String> {
    let url = std::env::var("SPEEDYSPEC_BENCH_MYSQL_URL")
        .map_err(|_| "SPEEDYSPEC_BENCH_MYSQL_URL is not set".to_owned())?;
    let rest = url
        .strip_prefix("mysql://")
        .ok_or("SPEEDYSPEC_BENCH_MYSQL_URL: not mysql://")?;
    let (credentials, rest) = rest
        .split_once('@')
        .ok_or("SPEEDYSPEC_BENCH_MYSQL_URL: no user")?;
    let (user, password) = credentials.split_once(':').unwrap_or((credentials, ""));
    let (host, name) = rest
        .split_once('/')
        .ok_or("SPEEDYSPEC_BENCH_MYSQL_URL: no database name")?;
    Ok(vec![
        ("DB_NAME".into(), name.into()),
        ("DB_USER".into(), user.into()),
        ("DB_PASSWORD".into(), password.into()),
        ("DB_HOST".into(), host.into()),
        ("TABLE_PREFIX".into(), "wp_".into()),
    ])
}

/// The stand-in front controller's folder.
pub fn app() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("benches/fixtures/people-app")
        .canonicalize()
        .expect("the people bench app")
}

/// A worker with a database serving the stand-in; killed when dropped.
pub struct Worker {
    child: Child,
    pub target: FastCgiTarget,
    _dir: tempfile::TempDir,
}

impl Worker {
    /// Spawns a worker and waits until `probe` is answered, returning it with the time that took and the status:
    /// `probe`'s answer is the worker's first.
    pub fn start_with(database: &[(String, String)], probe: &Request) -> (Worker, Duration, u16) {
        let started = Instant::now();
        let app = app();
        let dir = tempfile::tempdir().unwrap();
        let socket = dir.path().join("w.sock");
        let spec = serde_json::json!({
            "contract": 1, "app": "bench", "socket": socket, "release_dir": app, "site_dir": null,
            "ini": {}, "bindings": [], "env": [["SPEEDYSPEC_APP_ROLE", "admin-api"]]
        })
        .to_string();
        let child = Command::new(BIN)
            .args(["worker", "--spec", &spec])
            .envs(database.iter().map(|(k, v)| (k, v)))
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
        let status = loop {
            if let Ok(answer) = worker.target.send(probe) {
                break answer.status;
            }
            if let Ok(Some(status)) = worker.child.try_wait() {
                panic!("the worker exited: {status}");
            }
            assert!(
                started.elapsed() < Duration::from_secs(120),
                "the worker never answered"
            );
            std::thread::sleep(Duration::from_millis(10));
        };
        let up = started.elapsed();
        (worker, up, status)
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        self.child.kill().ok();
        self.child.wait().ok();
    }
}

#[derive(Clone, Copy, PartialEq)]
pub enum Side {
    Stock,
    SpeedySpec,
}

impl Side {
    pub fn name(self) -> &'static str {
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

/// The stock site, signed in as its administrator; `None` when `SPEEDYSPEC_BENCH_STOCK_URL` is unset.
pub struct Stock {
    pub target: HttpTarget,
    session: Session,
}

impl Stock {
    pub fn from_env() -> Option<Stock> {
        let url = std::env::var("SPEEDYSPEC_BENCH_STOCK_URL").ok()?;
        let target = HttpTarget::new(&url).expect("SPEEDYSPEC_BENCH_STOCK_URL");
        let credentials = Credentials {
            username: std::env::var("PARITY_WP_USER").unwrap_or_else(|_| "admin".into()),
            password: std::env::var("PARITY_WP_PASSWORD").unwrap_or_else(|_| "password".into()),
        };
        let session = sign_in(&target, &credentials).expect("signing in on the stock site");
        Some(Stock { target, session })
    }
}

/// `method` of `route` on `side`, with `body` (a JSON object, or none), signed in as the administrator.
pub fn request(
    side: Side,
    stock: Option<&Stock>,
    method: &str,
    route: &str,
    body: Option<&str>,
) -> Request {
    let mut headers = vec![("Host".to_owned(), "localhost".to_owned())];
    match side {
        Side::SpeedySpec => headers.push((USER_HEADER.0.into(), USER_HEADER.1.into())),
        Side::Stock => {
            let session = &stock.expect("the stock site").session;
            if let Some(cookies) = session.cookie_header() {
                headers.push(("Cookie".into(), cookies));
            }
            if let Some(nonce) = &session.rest_nonce {
                headers.push(("X-WP-Nonce".into(), nonce.clone()));
            }
        }
    }
    if body.is_some() {
        headers.push(("Content-Type".into(), "application/json".into()));
    }
    Request {
        method: method.into(),
        path: side.path(route),
        query: String::new(),
        headers,
        body: body.unwrap_or_default().as_bytes().to_vec(),
    }
}

pub fn send(target: &dyn Target, req: &Request) -> Response {
    target.send(req).expect("a request")
}

/// Sends `req` once and notes an answer other than `status`.
pub fn check(name: &str, side: Side, target: &dyn Target, req: &Request, status: u16) {
    let answer = send(target, req);
    if answer.status != status {
        eprintln!(
            "NOTE {} {name}: answered {} where {status} was expected: {:.300}",
            side.name(),
            answer.status,
            String::from_utf8_lossy(&answer.body)
        );
    }
}

pub fn median(mut samples: Vec<Duration>) -> Duration {
    samples.sort();
    samples[samples.len() / 2]
}

pub fn ms(d: Duration) -> String {
    format!("{:.2} ms", d.as_secs_f64() * 1000.0)
}

/// The number of cold samples, when `SPEEDYSPEC_BENCH_COLD` asks for them.
pub fn cold_samples() -> Option<usize> {
    std::env::var("SPEEDYSPEC_BENCH_COLD")
        .ok()
        .map(|v| v.parse().unwrap_or(10))
}

/// Prints one cold line: the median, min and max of `samples` (time, status), and a NOTE for each status other than
/// `want`.
pub fn print_cold(side: Side, name: &str, what: &str, samples: &[(Duration, u16)], want: u16) {
    let refused: Vec<u16> = samples
        .iter()
        .map(|(_, status)| *status)
        .filter(|status| *status != want)
        .collect();
    if !refused.is_empty() {
        eprintln!(
            "NOTE {} {name} cold: {} of {} answered other than {want}: {refused:?}",
            side.name(),
            refused.len(),
            samples.len()
        );
    }
    let samples: Vec<Duration> = samples.iter().map(|(time, _)| *time).collect();
    println!(
        "cold  {:<11} {name:<32} {what}, median {} (min {}, max {})",
        side.name(),
        ms(median(samples.to_vec())),
        ms(*samples.iter().min().unwrap()),
        ms(*samples.iter().max().unwrap())
    );
}

/// The stock php-fpm container to restart for a cold sample (`SPEEDYSPEC_BENCH_STOCK_PHP`).
pub fn stock_php() -> Option<String> {
    std::env::var("SPEEDYSPEC_BENCH_STOCK_PHP").ok()
}

/// Restarts `container`, then times the first request served once php-fpm listens (a 502/504 means it did not yet, and
/// the request was not served), with its status. The time is that request's own, not the restart's.
pub fn stock_cold_once(container: &str, stock: &Stock, req: &Request) -> (Duration, u16) {
    let restarted = Command::new("docker")
        .args(["restart", "-t", "2", container])
        .stdout(Stdio::null())
        .status()
        .map(|s| s.success())
        .unwrap_or(false);
    assert!(restarted, "could not restart {container}");
    // nginx can answer 502 for some seconds after php-fpm is back (observed up to about 30 s here): wait it out.
    let started = Instant::now();
    while started.elapsed() < Duration::from_secs(120) {
        let t = Instant::now();
        if let Ok(r) = stock.target.send(req)
            && r.status != 502
            && r.status != 504
        {
            return (t.elapsed(), r.status);
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    panic!("stock never answered after the restart");
}

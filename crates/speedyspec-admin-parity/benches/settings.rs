//! The settings routes signed in as the administrator: stock WordPress's `wp-admin/v1` against SpeedySpec's
//! `ss-admin-api/v1`, over the same MySQL data. Reported, never a gate.
//!
//! The cases: `GET settings/general`, `POST settings/general {"blogdescription": …}` (one field) and
//! `GET settings/all`. Each side must answer each case 200 before anything is timed.
//!
//! What each side runs (read the numbers with this in mind):
//! - `stock`: WordPress's own `wp-admin/v1` controllers in a Docker project (nginx, php-fpm, MySQL; started by you, for
//!   example this crate's settings recording site, `fixtures/recording/settings/`), over HTTP/1.0 to its published
//!   port, signed in through `wp-login.php` with a REST nonce. Every request boots WordPress.
//! - `speedyspec`: a `speedyspec-php-runtime worker` with `SPEEDYSPEC_APP_ROLE=admin-api` and the stock site's
//!   database (`DB_*`), so its options and users are the native areas over the same MySQL, over FastCGI to its socket.
//!   The routes, REST server, options and users are the real native ones; the front controller is a small stand-in
//!   for WordPress (WordPress cannot boot in the runtime yet) that signs in user 1 with `wp_set_current_user()`, so no
//!   cookie or nonce is checked, and gives the General screen's WordPress helpers (dates, timezones, roles) as small
//!   stand-ins. The `stock` side does check the cookie and nonce, and runs WordPress's real helpers, so the gap
//!   includes WordPress's own boot and authentication as well as the route.
//! - The General screen's areas this worker does not bind (`i18n`, `media`'s site icons, `screen`) are `unavailable`
//!   on the `speedyspec` side: its read and its save's fresh body answer without them (`"unavailable"` in the body),
//!   and stock computes them (its General body is about 14 times larger, most of it the timezone choices). The save
//!   itself writes one option through `update_option` on both sides.
//! - The classic menu: stock builds it and fires `admin_init` on every request (`wp_admin_load_classic_menu()`); the
//!   front controller fires `admin_menu` itself, so the `speedyspec` side counts the menu as built and does neither.
//!   Building it needs most of WordPress, which cannot boot in the runtime yet.
//!
//! The save writes `blogdescription` on both sides. After the first request each write stores what is already there.
//!
//! PHP boots once per worker, so each side runs in its own process: with `SPEEDYSPEC_BENCH_SIDE` unset this binary
//! starts itself once for `speedyspec` and once for `stock`; with it set it benchmarks that side.
//! - Warm: Criterion times each case (`<case>/<side>`), then `SPEEDYSPEC_BENCH_SAMPLES` (default 200) single requests
//!   are timed one by one and printed as a median and a 95th percentile (`warm` lines).
//! - Cold: measured once per fresh worker or php-fpm restart and printed (`SPEEDYSPEC_BENCH_COLD=<samples>`; unset,
//!   they are skipped).
//!
//! Environment:
//! - `SPEEDYSPEC_BENCH_STOCK_URL=http://localhost:8996`: the stock site (unset: only the SpeedySpec side runs);
//! - `SPEEDYSPEC_BENCH_STOCK_USER` / `SPEEDYSPEC_BENCH_STOCK_PASSWORD`: its administrator (default `admin` /
//!   `password`, the recording seed's local test values);
//! - `SPEEDYSPEC_BENCH_STOCK_PHP=<php-fpm container name>`: restarted before each cold stock sample (use only your own
//!   project's container, for example `wp-record-settings-php-1`);
//! - `SPEEDYSPEC_BENCH_DB_HOST=127.0.0.1:8997`, `SPEEDYSPEC_BENCH_DB_NAME` (default `wordpress_develop`),
//!   `SPEEDYSPEC_BENCH_DB_USER` (default `root`), `SPEEDYSPEC_BENCH_DB_PASSWORD` (default `password`): the stock
//!   site's MySQL, for the worker;
//! - `SPEEDYSPEC_BENCH_WORKER`: the `speedyspec-php-runtime` binary (default: the workspace's
//!   `target/release/speedyspec-php-runtime`; build it with `cargo build --release -p speedyspec-php-runtime`);
//! - `SPEEDYSPEC_BENCH_WORKER_LOG`: set, the worker's stderr is shown.
//!
//! The worker's start limit: each worker must answer its first probe within 60 s of its spawn, or the bench stops
//! ("the worker never answered"). The first launch of a newly built binary can take longer than that on macOS (its
//! first-exec scan of a binary over 100 MB took about 114 s, even from an SSD); later launches take about 50 ms. So
//! after each build, start the binary once by hand before benchmarking, for example
//! `"$SPEEDYSPEC_BENCH_WORKER" --help`, and wait until it prints.

use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use criterion::Criterion;
use speedyspec_admin_parity::exchange::Session;
use speedyspec_admin_parity::record::{Credentials, sign_in};
use speedyspec_admin_parity::transport::{FastCgiTarget, HttpTarget, Request, Response, Target};

/// The front controller the worker serves: WordPress's REST request and response classes (the REST crate's test
/// copies), the runtime tests' WordPress stubs (`wordpress-stubs.php`) and the few other WordPress functions no native
/// area declares, `$wpdb`'s table prefix, the object cache and `$wp_rewrite` set as wp-settings.php sets them, the
/// General screen's helpers as stand-ins, user 1 signed in, and the request dispatched through the runtime's own
/// `WP_REST_Server`, as the parity crate's `fixtures/apps/admin-api/index.php` does.
const FRONT_CONTROLLER: &str = r#"<?php
foreach ( array( 'class-wp-error.php', 'class-wp-http-response.php', 'class-wp-rest-response.php', 'class-wp-rest-request.php' ) as $bench_file ) {
	require_once __DIR__ . '/' . $bench_file;
}
require __DIR__ . '/wordpress-stubs.php';
global $wpdb;
$wpdb->set_prefix( 'wp_' );
wp_cache_init();
$wp_rewrite = new WP_Rewrite();
if ( ! function_exists( 'absint' ) ) { function absint( $maybeint ) { return abs( (int) $maybeint ); } }
if ( ! function_exists( 'wp_is_json_media_type' ) ) { function wp_is_json_media_type( $media_type ) { return 'application/json' === $media_type; } }
if ( ! function_exists( 'is_wp_error' ) ) { function is_wp_error( $thing ) { return $thing instanceof WP_Error; } }
if ( ! function_exists( 'wp_strip_all_tags' ) ) { function wp_strip_all_tags( $text ) { return trim( strip_tags( $text ) ); } }
if ( ! function_exists( 'home_url' ) ) { function home_url( $path = '' ) { return 'http://localhost' . $path; } }
if ( ! function_exists( 'site_url' ) ) { function site_url( $path = '' ) { return 'http://localhost' . $path; } }
if ( ! function_exists( 'admin_url' ) ) { function admin_url( $path = '' ) { return 'http://localhost/wp-admin/' . ltrim( $path, '/' ); } }
if ( ! function_exists( 'self_admin_url' ) ) { function self_admin_url( $path = '' ) { return admin_url( $path ); } }
if ( ! function_exists( 'wp_parse_url' ) ) { function wp_parse_url( $url, $component = -1 ) { return parse_url( $url, $component ); } }
if ( ! function_exists( 'determine_locale' ) ) { function determine_locale() { return 'en_US'; } }
if ( ! function_exists( 'get_user_locale' ) ) { function get_user_locale( $user = 0 ) { return 'en_US'; } }
if ( ! function_exists( 'get_locale' ) ) { function get_locale() { return 'en_US'; } }
if ( ! function_exists( 'get_site_option' ) ) { function get_site_option( $name, $default = false ) { return $default; } }
if ( ! function_exists( 'is_utf8_charset' ) ) { function is_utf8_charset() { return true; } }
if ( ! function_exists( 'translate_user_role' ) ) { function translate_user_role( $name ) { return $name; } }
if ( ! function_exists( 'date_i18n' ) ) { function date_i18n( $format, $timestamp = false, $gmt = false ) { return gmdate( $format, false === $timestamp ? time() : (int) $timestamp ); } }
if ( ! function_exists( 'wp_date' ) ) { function wp_date( $format, $timestamp = null ) { return gmdate( $format, $timestamp ?? time() ); } }
if ( ! function_exists( 'wp_get_timezone_choices' ) ) { function wp_get_timezone_choices( $locale = null ) { return array( array( 'group' => 'UTC', 'options' => array( array( 'value' => 'UTC', 'label' => 'UTC' ) ) ) ); } }
if ( ! function_exists( 'get_editable_roles' ) ) { function get_editable_roles() { return array( 'subscriber' => array( 'name' => 'Subscriber' ) ); } }
// get_translations_for_domain() is now the runtime's native, WordPress's own: a domain with nothing loaded asks
// $wp_textdomain_registry for a just-in-time path, then answers with WordPress's NOOP_Translations. The stand-in
// declares and sets both as wp-settings.php does, with no translations.
if ( ! class_exists( 'NOOP_Translations' ) ) {
	class NOOP_Translations {
		public function translate( $singular, $context = null ) { return $singular; }
		public function translate_plural( $singular, $plural, $count, $context = null ) { return 1 === (int) $count ? $singular : $plural; }
	}
}
if ( class_exists( 'WP_Textdomain_Registry' ) && ! isset( $GLOBALS['wp_textdomain_registry'] ) ) {
	$GLOBALS['wp_textdomain_registry'] = new WP_Textdomain_Registry();
}
// No translations are loaded: every domain answers as WordPress's NOOP_Translations does, for the runtime's native
// gettext functions to read.
if ( ! function_exists( 'get_translations_for_domain' ) ) {
	final class Bench_Noop_Translations {
		public function translate( $singular, $context = null ) { return $singular; }
		public function translate_plural( $singular, $plural, $count, $context = null ) { return 1 === (int) $count ? $singular : $plural; }
	}
	function get_translations_for_domain( $domain ) {
		static $noop = null;
		$noop ??= new Bench_Noop_Translations();
		return $noop;
	}
}
final class Bench_Locale {
	public function get_weekday( $day ) { return array( 'Sunday', 'Monday', 'Tuesday', 'Wednesday', 'Thursday', 'Friday', 'Saturday' )[ $day ] ?? ''; }
}
$GLOBALS['wp_locale'] = new Bench_Locale();

do_action( 'init' );
wp_set_current_user( 1 );
// The classic menu counts as built (as the runtime's own admin API tests do): building it as
// wp_admin_load_classic_menu() does needs most of WordPress, which cannot boot here. So neither the menu nor
// `admin_init` runs on this side; on the stock side both do.
do_action( 'admin_menu', '' );
$wp = new stdClass();
do_action( 'parse_request', $wp );

$bench_path    = (string) parse_url( $_SERVER['REQUEST_URI'] ?? '/', PHP_URL_PATH );
$bench_request = new WP_REST_Request( $_SERVER['REQUEST_METHOD'], substr( $bench_path, strlen( '/wp-json' ) ) );
$bench_request->set_query_params( $_GET );
$bench_headers = array();
foreach ( $_SERVER as $bench_key => $bench_value ) {
	if ( 0 === strpos( $bench_key, 'HTTP_' ) ) {
		$bench_headers[ strtolower( substr( $bench_key, 5 ) ) ] = $bench_value;
	}
}
if ( isset( $_SERVER['CONTENT_TYPE'] ) ) {
	$bench_headers['content_type'] = $_SERVER['CONTENT_TYPE'];
}
$bench_request->set_headers( $bench_headers );
$bench_body = (string) file_get_contents( 'php://input' );
$bench_request->set_body( $bench_body );
if ( '' !== $bench_body ) {
	$bench_request->set_body_params( (array) json_decode( $bench_body, true ) );
}

$bench_server   = new WP_REST_Server();
$bench_response = $bench_server->dispatch( $bench_request );
http_response_code( $bench_response->get_status() );
header( 'Content-Type: application/json; charset=UTF-8' );
echo json_encode( $bench_response->get_data() );
"#;

/// One case: the route, the method and the JSON body.
struct Case {
    name: &'static str,
    method: &'static str,
    route: &'static str,
    body: &'static str,
}

const CASES: [Case; 3] = [
    Case {
        name: "settings-general-get",
        method: "GET",
        route: "/settings/general",
        body: "",
    },
    Case {
        name: "settings-general-post",
        method: "POST",
        route: "/settings/general",
        body: r#"{"blogdescription":"Benchmarked settings"}"#,
    },
    Case {
        name: "settings-all-get",
        method: "GET",
        route: "/settings/all",
        body: "",
    },
];

fn env_or(key: &str, default: &str) -> String {
    std::env::var(key).unwrap_or_else(|_| default.to_owned())
}

/// The worker binary.
fn worker_binary() -> PathBuf {
    std::env::var_os("SPEEDYSPEC_BENCH_WORKER")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../../target/release/speedyspec-php-runtime")
        })
}

/// The worker's app: the [`FRONT_CONTROLLER`] in a folder of its own.
struct App {
    dir: tempfile::TempDir,
}

impl App {
    /// The app in a temporary folder, with the PHP files it requires copied beside it (the requests then read no file
    /// from the checkout).
    fn new() -> App {
        let dir = tempfile::tempdir().expect("a temporary folder");
        let crates = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
        let wordpress = crates.join("speedyspec-rest-php/tests/wordpress");
        for file in [
            "class-wp-error.php",
            "class-wp-http-response.php",
            "class-wp-rest-response.php",
            "class-wp-rest-request.php",
        ] {
            std::fs::copy(wordpress.join(file), dir.path().join(file))
                .expect("the REST crate's WordPress test classes");
        }
        std::fs::copy(
            crates.join("speedyspec-php-runtime/tests/fixtures/wordpress-stubs.php"),
            dir.path().join("wordpress-stubs.php"),
        )
        .expect("the runtime tests' WordPress stubs");
        std::fs::write(dir.path().join("index.php"), FRONT_CONTROLLER)
            .expect("the front controller");
        App { dir }
    }

    fn script(&self) -> PathBuf {
        self.dir.path().join("index.php")
    }
}

/// A worker serving the [`App`]; killed when dropped.
struct Worker {
    child: Child,
    target: FastCgiTarget,
    _socket_dir: tempfile::TempDir,
}

impl Worker {
    /// Spawns a worker and sends `probe` until it answers, returning it with the time from the spawn to that answer.
    fn start(app: &App, probe: &Request) -> (Worker, Duration) {
        let started = Instant::now();
        let socket_dir = tempfile::tempdir().expect("a temporary folder");
        let socket = socket_dir.path().join("w.sock");
        let database = [
            (
                "DB_HOST",
                env_or("SPEEDYSPEC_BENCH_DB_HOST", "127.0.0.1:8997"),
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
        ];
        let spec = serde_json::json!({
            "contract": 1, "app": "bench", "socket": socket, "release_dir": app.dir.path(), "site_dir": null,
            "ini": {}, "bindings": [], "env": [["SPEEDYSPEC_APP_ROLE", "admin-api"]]
        })
        .to_string();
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
                script: app.script(),
            },
            _socket_dir: socket_dir,
        };
        loop {
            if let Ok(answer) = worker.target.send(probe) {
                // A first answer that is not a 200 (the database unreachable, a route regressing) is no cold sample.
                assert_eq!(
                    answer.status,
                    200,
                    "the probe {} {}: {}",
                    probe.method,
                    probe.path,
                    String::from_utf8_lossy(&answer.body)
                );
                break;
            }
            if let Ok(Some(status)) = worker.child.try_wait() {
                panic!("the worker exited: {status}");
            }
            assert!(
                started.elapsed() < Duration::from_secs(60),
                "the worker never answered"
            );
            std::thread::sleep(Duration::from_millis(5));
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

#[derive(Clone, Copy, PartialEq)]
enum Side {
    Stock,
    SpeedySpec,
}

impl Side {
    fn from_name(name: &str) -> Side {
        match name {
            "stock" => Side::Stock,
            "speedyspec" => Side::SpeedySpec,
            other => panic!("SPEEDYSPEC_BENCH_SIDE: {other} is not stock or speedyspec"),
        }
    }

    fn name(self) -> &'static str {
        match self {
            Side::Stock => "stock",
            Side::SpeedySpec => "speedyspec",
        }
    }

    /// `case`'s request on this side; the stock side's carries `session`'s cookies and REST nonce.
    fn request(self, case: &Case, session: Option<&Session>) -> Request {
        let path = match self {
            Side::Stock => format!("/wp-json/wp-admin/v1{}", case.route),
            Side::SpeedySpec => format!("/wp-json/ss-admin-api/v1{}", case.route),
        };
        let mut headers = Vec::new();
        if self == Side::SpeedySpec {
            headers.push(("Host".to_owned(), "localhost".to_owned()));
        }
        if let Some(session) = session {
            if let Some(cookies) = session.cookie_header() {
                headers.push(("Cookie".to_owned(), cookies));
            }
            if let Some(nonce) = &session.rest_nonce {
                headers.push(("X-WP-Nonce".to_owned(), nonce.clone()));
            }
        }
        if !case.body.is_empty() {
            headers.push(("Content-Type".to_owned(), "application/json".to_owned()));
        }
        Request {
            method: case.method.into(),
            path,
            query: String::new(),
            headers,
            body: case.body.as_bytes().to_vec(),
        }
    }
}

/// Sends `request` and requires a 200.
fn send(target: &dyn Target, request: &Request) -> Response {
    let answer = target.send(request).expect("a request");
    assert_eq!(
        answer.status,
        200,
        "{} {}: {}",
        request.method,
        request.path,
        String::from_utf8_lossy(&answer.body)
    );
    answer
}

/// Prints what `case`'s first answer on `side` held: its size and its top-level keys (with `unavailable`, the areas it
/// answered without), so the two sides' work can be compared.
fn describe(side: Side, case: &Case, answer: &Response) {
    let body: serde_json::Value = serde_json::from_slice(&answer.body).unwrap_or_default();
    let keys = body
        .as_object()
        .map(|object| object.len())
        .unwrap_or_default();
    println!(
        "answer {:<10}  {:<24} {} bytes, {keys} keys, unavailable {}",
        side.name(),
        case.name,
        answer.body.len(),
        body.get("unavailable").unwrap_or(&serde_json::Value::Null)
    );
}

/// The `p`th percentile of `samples` by nearest rank (`p` 50 is the median).
fn percentile(samples: &[Duration], p: usize) -> Duration {
    let mut sorted = samples.to_vec();
    sorted.sort();
    let rank = (p * sorted.len()).div_ceil(100).max(1);
    sorted[rank - 1]
}

fn ms(d: Duration) -> String {
    format!("{:.2} ms", d.as_secs_f64() * 1000.0)
}

/// One printed line: the side, the case, what was timed, its median and 95th percentile.
fn print_samples(kind: &str, side: Side, case: &Case, what: &str, samples: &[Duration]) {
    println!(
        "{kind:<5} {:<10}  {:<24} {what}, median {} p95 {} (min {}, max {}, n {})",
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
        .unwrap_or(200)
}

/// `count` requests, each timed on its own.
fn time_each(target: &dyn Target, request: &Request, count: usize) -> Vec<Duration> {
    (0..count)
        .map(|_| {
            let t = Instant::now();
            send(target, request);
            t.elapsed()
        })
        .collect()
}

/// Cold SpeedySpec: per case, a fresh worker whose first request is the case; spawn to its answer.
fn cold_speedyspec(app: &App, samples: usize) {
    for case in &CASES {
        let request = Side::SpeedySpec.request(case, None);
        let mut times = Vec::new();
        for _ in 0..samples {
            let (worker, up) = Worker::start(app, &request);
            times.push(up);
            drop(worker);
        }
        print_samples(
            "cold",
            Side::SpeedySpec,
            case,
            "spawn to first answer",
            &times,
        );
    }
}

/// Cold stock: per case, php-fpm restarted, then the case's first answer.
fn cold_stock(stock: &HttpTarget, session: &Session, samples: usize) {
    let Ok(container) = std::env::var("SPEEDYSPEC_BENCH_STOCK_PHP") else {
        println!("cold  stock       skipped (SPEEDYSPEC_BENCH_STOCK_PHP not set)");
        return;
    };
    for case in &CASES {
        let request = Side::Stock.request(case, Some(session));
        let mut times = Vec::new();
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
                if let Ok(r) = stock.send(&request)
                    && r.status != 502
                    && r.status != 504
                {
                    assert_eq!(
                        r.status,
                        200,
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

fn criterion() -> Criterion {
    Criterion::default()
        .warm_up_time(Duration::from_millis(500))
        .measurement_time(Duration::from_secs(3))
        .sample_size(50)
        .configure_from_args()
}

/// Why the SpeedySpec side cannot run here, if it cannot: no worker binary, or the database does not accept a
/// connection.
fn speedyspec_missing() -> Option<String> {
    let worker = worker_binary();
    if !worker.is_file() {
        return Some(format!(
            "no worker at {} (cargo build --release -p speedyspec-php-runtime, or SPEEDYSPEC_BENCH_WORKER)",
            worker.display()
        ));
    }
    let host = env_or("SPEEDYSPEC_BENCH_DB_HOST", "127.0.0.1:8997");
    let reachable = std::net::ToSocketAddrs::to_socket_addrs(host.as_str())
        .ok()
        .into_iter()
        .flatten()
        .any(|address| {
            std::net::TcpStream::connect_timeout(&address, Duration::from_secs(2)).is_ok()
        });
    (!reachable).then(|| format!("the database at {host} does not accept a connection"))
}

/// Times every case warm on `target`: Criterion, then one-by-one samples for the median and 95th percentile.
fn warm(side: Side, target: &dyn Target, session: Option<&Session>) {
    let mut c = criterion();
    let mut each = Vec::new();
    for case in &CASES {
        let request = side.request(case, session);
        describe(side, case, &send(target, &request));
        let mut group = c.benchmark_group(case.name);
        group.bench_function(side.name(), |b| b.iter(|| send(target, &request)));
        group.finish();
        each.push(time_each(target, &request, warm_samples()));
    }
    c.final_summary();
    for (case, samples) in CASES.iter().zip(&each) {
        print_samples("warm", side, case, "one request", samples);
    }
}

fn run_speedyspec() {
    if let Some(why) = speedyspec_missing() {
        eprintln!("the speedyspec side is skipped: {why}");
        return;
    }
    let app = App::new();
    let first = Side::SpeedySpec.request(&CASES[0], None);
    let (worker, up) = Worker::start(&app, &first);
    println!("speedyspec worker up in {}", ms(up));
    warm(Side::SpeedySpec, &worker.target, None);
    drop(worker);
    if let Some(samples) = cold_samples() {
        cold_speedyspec(&app, samples);
    }
}

fn run_stock(url: &str) {
    let stock = HttpTarget::new(url).expect("SPEEDYSPEC_BENCH_STOCK_URL");
    let session = sign_in(
        &stock,
        &Credentials {
            username: env_or("SPEEDYSPEC_BENCH_STOCK_USER", "admin"),
            password: env_or("SPEEDYSPEC_BENCH_STOCK_PASSWORD", "password"),
        },
    )
    .expect("signing in on the stock site");
    warm(Side::Stock, &stock, Some(&session));
    if let Some(samples) = cold_samples() {
        cold_stock(&stock, &session, samples);
    }
}

fn main() {
    // `cargo test --benches` and `--all-targets` run this binary without `--bench`: there is nothing to test.
    if !std::env::args().any(|arg| arg == "--bench") {
        println!("the settings routes bench runs only under cargo bench");
        return;
    }
    if let Ok(side) = std::env::var("SPEEDYSPEC_BENCH_SIDE") {
        match Side::from_name(&side) {
            Side::SpeedySpec => run_speedyspec(),
            Side::Stock => match std::env::var("SPEEDYSPEC_BENCH_STOCK_URL") {
                Ok(url) => run_stock(&url),
                Err(_) => {
                    eprintln!("SPEEDYSPEC_BENCH_STOCK_URL is not set: the stock side is skipped")
                }
            },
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

//! Latency per transport: the same two admin calls over REST (HTTP/1.1 keep-alive, and HTTP/3), WebSocket and
//! WebTransport, through the real `speedyspec-server` to one real `admin-api` worker. Reported, never a gate. One more
//! row sends the live frame as a plain `POST` to the live route, which separates the frame run's cost from the
//! server's relay.
//!
//! Run in release (the server and the runtime are then built in release too):
//! `cargo test -p speedyspec-admin-live-e2e --release --test latency -- --ignored --nocapture`.
//!
//! Both cases answer signed out (401): nothing binds `Authentication` in the stand-in, so a signed-in run is a
//! follow-up. Each answer is checked to be that 401, so the table never times a different answer.

#[macro_use]
mod support;

use std::time::{Duration, Instant};

use serde_json::json;
use support::{Live, Options, Rest, Server, Transport, admin_path, live_path, open_plain, rpc};

const WARM_UP: usize = 50;
const CALLS: usize = 1000;
const SCREEN: &str = "dashboard";

#[derive(Clone, Copy)]
enum Case {
    /// `GET router`.
    Router,
    /// `POST screen-preferences/{screen}`, a save.
    ScreenPreferences,
}

impl Case {
    fn name(self) -> String {
        match self {
            Case::Router => "router".to_owned(),
            Case::ScreenPreferences => format!("screen-preferences/{SCREEN} POST"),
        }
    }

    fn rest(self) -> (http::Method, String, Option<&'static [u8]>) {
        match self {
            Case::Router => (http::Method::GET, admin_path("/router"), None),
            Case::ScreenPreferences => (
                http::Method::POST,
                admin_path(&format!("/screen-preferences/{SCREEN}")),
                Some(b"{}"),
            ),
        }
    }

    fn frame(self, id: usize) -> String {
        let id = i64::try_from(id).unwrap();
        match self {
            Case::Router => rpc(id, "ss-admin-api/router", json!({})),
            Case::ScreenPreferences => rpc(
                id,
                "ss-admin-api/screen-preferences",
                json!({"path": {"screen": SCREEN}, "body": {}}),
            ),
        }
        .to_string()
    }
}

/// Times `calls` sequential calls of `call` after `WARM_UP` untimed ones.
async fn measure<F: AsyncFnMut(usize)>(mut call: F) -> Vec<Duration> {
    for i in 0..WARM_UP {
        call(i).await;
    }
    let mut times = Vec::with_capacity(CALLS);
    for i in 0..CALLS {
        let started = Instant::now();
        call(WARM_UP + i).await;
        times.push(started.elapsed());
    }
    times
}

/// A live answer is the route's signed-out 401, carried as a route error.
fn assert_live_401(answer: &str) {
    assert!(answer.contains(r#""status":401"#), "{answer}");
}

async fn over_rest_h1(server: &Server, case: Case) -> Vec<Duration> {
    let mut rest = Rest::connect(server).await;
    let (method, path, body) = case.rest();
    measure(async |_| {
        let (status, answer) = rest.request(method.clone(), &path, body).await;
        assert_eq!(status, 401, "{}", String::from_utf8_lossy(&answer));
    })
    .await
}

/// The live frame as JSON-RPC over plain HTTP (ruling L2): `POST {live}` on the same kept-open HTTP/1.1 connection as
/// REST. Against REST it adds the frame run (decode, resolve, encode); against WebSocket it lacks the server's relay.
async fn over_frame_post_h1(server: &Server, case: Case) -> Vec<Duration> {
    let mut rest = Rest::connect(server).await;
    let path = live_path();
    measure(async |id| {
        let frame = case.frame(id);
        let (status, answer) = rest
            .request(http::Method::POST, &path, Some(frame.as_bytes()))
            .await;
        assert_eq!(status, 200, "{}", String::from_utf8_lossy(&answer));
        assert_live_401(&String::from_utf8_lossy(&answer));
    })
    .await
}

async fn over_rest_h3(server: &Server, case: Case) -> Vec<Duration> {
    let mut rest = support::h3::H3Rest::connect(server.quic, &server.ca).await;
    let (method, path, body) = case.rest();
    let times = measure(async |_| {
        let (status, answer) = rest.request(method.clone(), &path, body).await;
        assert_eq!(status, 401, "{}", String::from_utf8_lossy(&answer));
    })
    .await;
    rest.end();
    times
}

async fn over_live(server: &Server, transport: Transport, case: Case) -> Vec<Duration> {
    let mut live: Live = open_plain(server, transport).await;
    let times = measure(async |id| {
        live.send(&case.frame(id)).await;
        assert_live_401(&live.recv().await);
    })
    .await;
    live.close().await;
    times
}

/// p50, p95, p99 and mean, in microseconds.
fn summary(mut times: Vec<Duration>) -> [u128; 4] {
    times.sort();
    let at = |p: usize| times[(times.len() * p / 100).min(times.len() - 1)].as_micros();
    let mean = times.iter().map(Duration::as_micros).sum::<u128>() / times.len() as u128;
    [at(50), at(95), at(99), mean]
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "a measurement, not a check: run in --release with --ignored --nocapture"]
async fn latency_per_transport() {
    let server = Server::start(Options {
        workers: 1,
        record: false,
        ..Options::default()
    });
    let mut rows = Vec::new();
    for case in [Case::Router, Case::ScreenPreferences] {
        rows.push((
            case,
            "REST HTTP/1.1 keep-alive",
            over_rest_h1(&server, case).await,
        ));
        rows.push((case, "REST HTTP/3", over_rest_h3(&server, case).await));
        rows.push((
            case,
            "JSON-RPC POST /live, HTTP/1.1 keep-alive",
            over_frame_post_h1(&server, case).await,
        ));
        rows.push((
            case,
            "WebSocket (HTTP/1.1)",
            over_live(&server, Transport::Http1, case).await,
        ));
        rows.push((
            case,
            "WebTransport (HTTP/3)",
            over_live(&server, Transport::Http3, case).await,
        ));
    }

    let profile = if cfg!(debug_assertions) {
        "debug"
    } else {
        "release"
    };
    println!(
        "\nLatency per transport ({profile} build; one worker; {WARM_UP} warm-up then {CALLS} sequential calls each).\n\
         Signed out: both cases answer 401 (Authentication is not bound), over REST and over live alike.\n"
    );
    println!(
        "| case | transport | p50 µs | p95 µs | p99 µs | mean µs |\n|---|---|---:|---:|---:|---:|"
    );
    for (case, transport, times) in rows {
        let [p50, p95, p99, mean] = summary(times);
        println!(
            "| {} | {transport} | {p50} | {p95} | {p99} | {mean} |",
            case.name()
        );
    }
}

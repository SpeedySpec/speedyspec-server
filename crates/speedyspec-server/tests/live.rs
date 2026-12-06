//! Live mounts end to end: the real binary, real PHP workers, and the fixture app in tests/fixtures/live-app, whose
//! release declares `php.live` (see docs/live-mounts.md).

mod support;

use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use futures_util::{SinkExt, StreamExt};
use speedyspec_runtime_contract::live::{MAX_MESSAGE, SUBPROTOCOL, close};
use support::run::{Running, start_with};
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::protocol::Role;
use tokio_tungstenite::tungstenite::{self, Message};

fn fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures")
        .join(name)
}

/// A temp directory with the live app mounted at `/` and its site directory.
struct Setup {
    dir: tempfile::TempDir,
    /// The HTTP/3 listener's certificates, kept while the server runs.
    certs: Option<tempfile::TempDir>,
}

impl Setup {
    /// The lines the fixture app wrote for each request it served.
    fn requests(&self) -> Vec<serde_json::Value> {
        std::fs::read_to_string(self.dir.path().join("site/wp-content/requests"))
            .unwrap_or_default()
            .lines()
            .map(|line| serde_json::from_str(line).unwrap())
            .collect()
    }

    /// The requests with method `method`.
    fn requests_by(&self, method: &str) -> Vec<serde_json::Value> {
        self.requests()
            .into_iter()
            .filter(|request| request["method"] == method)
            .collect()
    }
}

/// How a test's server differs from the default.
#[derive(Default)]
struct Options<'a> {
    /// `access` of the live app's mount at `/` (default `public`).
    access: Option<&'a str>,
    /// Lines added to `[app.live.php]`.
    php: &'a str,
    /// Appended to the config.
    extra: &'a str,
    /// The server's environment.
    env: &'a [(&'a str, &'a str)],
}

/// Serves the live app at `/` and the static admin fixture at `/static/`, with `extra` appended to the config.
fn serve(extra: &str) -> (Setup, Running, SocketAddr) {
    serve_with(Options {
        extra,
        ..Options::default()
    })
}

/// Starts the server with the live app at `/` and the static admin fixture at `/static/`.
fn launch(options: Options<'_>) -> (Setup, Running) {
    support::runtime::binary();
    let dir = tempfile::tempdir().unwrap();
    let site = dir.path().join("site");
    std::fs::create_dir_all(site.join("wp-content")).unwrap();
    let toml = format!(
        r#"mode = "immutable"
run_dir = "{run}"

[[listener]]
address = "127.0.0.1:0"

[app.server]
kind = "server"

[app.live]
kind = "php"
path = "{app}"

[app.live.php]
site_dir = "{site}"
{php}

[app.admin]
kind = "static"
path = "{admin}"

[app.rt]
kind = "runtime"
path = "{runtime}"

[[mount]]
path = "/"
app = "live"
access = "{access}"

[[mount]]
path = "/static/"
app = "admin"
{extra}
"#,
        runtime = support::runtime::release(
            &dir.path().join("rt"),
            "1.0.0",
            support::runtime::Workers::Real
        )
        .display(),
        run = dir.path().join("run").display(),
        app = fixture("live-app").display(),
        admin = fixture("admin-a").display(),
        site = site.display(),
        php = options.php,
        access = options.access.unwrap_or("public"),
        extra = options.extra,
    );
    let config = dir.path().join("server.toml");
    std::fs::write(&config, toml).unwrap();
    let server = start_with(&config, options.env);
    (Setup { dir, certs: None }, server)
}

fn serve_with(options: Options<'_>) -> (Setup, Running, SocketAddr) {
    let (setup, mut server) = launch(options);
    let addr = server.address();
    (setup, server, addr)
}

/// Serves as [`serve_with`] does, with a TLS listener that also takes HTTP/3: the QUIC address, and the CA the
/// client trusts.
fn serve_h3(options: Options<'_>) -> (Setup, Running, SocketAddr, PathBuf) {
    let certs_dir = tempfile::tempdir().unwrap();
    let certs = support::certs::generate(certs_dir.path());
    let extra = format!(
        "{}\n[[listener]]\naddress = \"127.0.0.1:0\"\ntls = {{ cert = \"{}\", key = \"{}\" }}\nhttp3 = true\n",
        options.extra,
        certs.tls.cert.display(),
        certs.tls.key.display()
    );
    let (mut setup, mut server) = launch(Options {
        extra: &extra,
        ..options
    });
    let quic = server
        .listening(3)
        .into_iter()
        .find(|(protocol, _)| protocol == "udp")
        .unwrap()
        .1;
    setup.certs = Some(certs_dir);
    (setup, server, quic, certs.ca)
}

type Ws =
    tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>;

/// How long a test waits for one answer: the first request of a fresh worker is slow on a cold disk.
const ANSWER: Duration = Duration::from_secs(60);

/// Opens a WebSocket to `path` offering `protocols`, with `headers` added to the handshake.
async fn connect(
    addr: SocketAddr,
    path: &str,
    protocols: &[&str],
    headers: &[(&str, &str)],
) -> Result<(Ws, tungstenite::handshake::client::Response), tungstenite::Error> {
    let mut request = format!("ws://{addr}{path}").into_client_request().unwrap();
    if !protocols.is_empty() {
        request.headers_mut().insert(
            "sec-websocket-protocol",
            protocols.join(", ").parse().unwrap(),
        );
    }
    for (name, value) in headers {
        request.headers_mut().insert(
            http::HeaderName::from_bytes(name.as_bytes()).unwrap(),
            value.parse().unwrap(),
        );
    }
    tokio::time::timeout(ANSWER, tokio_tungstenite::connect_async(request))
        .await
        .expect("the handshake answered in time")
}

/// The next message, within [`ANSWER`].
async fn next(ws: &mut Ws) -> Message {
    tokio::time::timeout(ANSWER, ws.next())
        .await
        .expect("a message in time")
        .expect("the connection is open")
        .expect("a valid message")
}

/// The next text message.
async fn text(ws: &mut Ws) -> String {
    match next(ws).await {
        Message::Text(text) => text.to_string(),
        other => panic!("expected a text message, got {other:?}"),
    }
}

/// The code of the close frame that ends the connection, and the text messages before it.
async fn close_code(ws: &mut Ws) -> (u16, Vec<String>) {
    let mut texts = Vec::new();
    loop {
        match next(ws).await {
            Message::Close(Some(frame)) => return (u16::from(frame.code), texts),
            Message::Close(None) => return (0, texts),
            Message::Text(text) => texts.push(text.to_string()),
            _ => {}
        }
    }
}

#[test]
fn a_live_app_serves_plain_requests() {
    let (_setup, _server, addr) = serve("[live]\nmax_in_flight = 2\n");
    let response = reqwest::blocking::get(format!("http://{addr}/")).unwrap();
    assert_eq!(response.status().as_u16(), 200);
    assert_eq!(response.text().unwrap(), "live app");
}

#[tokio::test(flavor = "multi_thread")]
async fn ws_echoes_over_http1() {
    let (setup, _server, addr) = serve("");
    let (mut ws, response) = connect(addr, "/", &[SUBPROTOCOL], &[]).await.unwrap();
    assert_eq!(response.status().as_u16(), 101);
    assert_eq!(response.headers()["sec-websocket-protocol"], SUBPROTOCOL);
    ws.send(Message::text(r#"{"x":1}"#)).await.unwrap();
    assert_eq!(text(&mut ws).await, r#"{"x":1}"#);
    ws.send(Message::text(r#"{"x":2}"#)).await.unwrap();
    assert_eq!(text(&mut ws).await, r#"{"x":2}"#);

    let handshake = &setup.requests_by("GET")[0];
    assert_eq!(handshake["headers"]["HTTP_X_SS_LIVE"], "websocket");
    assert_eq!(
        handshake["headers"]["HTTP_X_SS_LIVE_PROTOCOLS"],
        SUBPROTOCOL
    );
    let frames = setup.requests_by("POST");
    assert_eq!(frames.len(), 2);
    assert_eq!(frames[0]["uri"], "/");
    assert_eq!(frames[0]["headers"]["HTTP_X_SS_LIVE"], "websocket");
}

type H2Ws = tokio_tungstenite::WebSocketStream<hyper_util::rt::TokioIo<hyper::upgrade::Upgraded>>;

/// An HTTP/2 connection with prior knowledge (h2c), and a WebSocket over its extended CONNECT (RFC 8441): the answer's
/// status and headers, and the WebSocket when it was accepted.
async fn h2_connect(addr: SocketAddr, path: &str) -> (u16, http::HeaderMap, Option<H2Ws>) {
    use http_body_util::Empty;
    use hyper_util::rt::{TokioExecutor, TokioIo};

    let stream = tokio::net::TcpStream::connect(addr).await.unwrap();
    let (mut sender, connection) =
        hyper::client::conn::http2::handshake(TokioExecutor::new(), TokioIo::new(stream))
            .await
            .unwrap();
    tokio::spawn(connection);
    // A first request, so the server's SETTINGS (with SETTINGS_ENABLE_CONNECT_PROTOCOL) have arrived.
    let warm = http::Request::get(format!("http://{addr}/static/"))
        .body(Empty::<bytes::Bytes>::new())
        .unwrap();
    sender.send_request(warm).await.unwrap();
    let mut request = http::Request::builder()
        .method(http::Method::CONNECT)
        .uri(format!("http://{addr}{path}"))
        .header("sec-websocket-version", "13")
        .header("sec-websocket-protocol", SUBPROTOCOL)
        .body(Empty::<bytes::Bytes>::new())
        .unwrap();
    request
        .extensions_mut()
        .insert(hyper::ext::Protocol::from_static("websocket"));
    let response = tokio::time::timeout(ANSWER, sender.send_request(request))
        .await
        .unwrap()
        .unwrap();
    let status = response.status().as_u16();
    let headers = response.headers().clone();
    if status != 200 {
        return (status, headers, None);
    }
    let upgraded = hyper::upgrade::on(response).await.unwrap();
    let ws = tokio_tungstenite::WebSocketStream::from_raw_socket(
        TokioIo::new(upgraded),
        Role::Client,
        None,
    )
    .await;
    (status, headers, Some(ws))
}

#[tokio::test(flavor = "multi_thread")]
async fn ws_over_h2_extended_connect() {
    let (_setup, _server, addr) = serve("");
    let (status, headers, ws) = h2_connect(addr, "/").await;
    assert_eq!(status, 200);
    assert_eq!(headers["sec-websocket-protocol"], SUBPROTOCOL);
    let mut ws = ws.unwrap();
    ws.send(Message::text(r#"{"h2":true}"#)).await.unwrap();
    let answer = tokio::time::timeout(ANSWER, ws.next())
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    assert_eq!(answer, Message::text(r#"{"h2":true}"#));
}

#[tokio::test(flavor = "multi_thread")]
async fn extended_connect_to_an_app_without_live_answers_501() {
    let (setup, _server, addr) = serve("");
    let (status, _, _) = h2_connect(addr, "/static/").await;
    assert_eq!(status, 501);
    assert!(setup.requests_by("GET").is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn bearer_is_relayed_not_echoed() {
    let (setup, server, addr) = serve("");
    let (mut ws, response) = connect(addr, "/", &[SUBPROTOCOL, "bearer.abc.def.ghi"], &[])
        .await
        .unwrap();
    assert_eq!(response.headers()["sec-websocket-protocol"], SUBPROTOCOL);
    let all_headers = format!("{:?}", response.headers());
    assert!(!all_headers.contains("abc.def.ghi"), "{all_headers}");
    ws.send(Message::text("auth")).await.unwrap();
    assert_eq!(text(&mut ws).await, "Bearer abc.def.ghi");

    let handshake = &setup.requests_by("GET")[0];
    assert_eq!(
        handshake["headers"]["HTTP_AUTHORIZATION"],
        "Bearer abc.def.ghi"
    );
    assert_eq!(
        handshake["headers"]["HTTP_X_SS_LIVE_PROTOCOLS"],
        SUBPROTOCOL
    );
    assert!(!handshake["uri"].as_str().unwrap().contains("abc.def.ghi"));
    let log = server.log().join("\n");
    assert!(!log.contains("abc.def.ghi"), "the token was logged: {log}");
}

/// A plain HTTP/1.1 GET with WebSocket upgrade headers, through reqwest (which does not upgrade).
async fn upgrade_get(addr: SocketAddr, path: &str) -> (u16, http::HeaderMap, String) {
    let url = format!("http://{addr}{path}");
    tokio::task::spawn_blocking(move || {
        let response = reqwest::blocking::Client::new()
            .get(url)
            .header("connection", "Upgrade")
            .header("upgrade", "websocket")
            .header("sec-websocket-version", "13")
            .header("sec-websocket-key", "dGhlIHNhbXBsZSBub25jZQ==")
            .header("sec-websocket-protocol", SUBPROTOCOL)
            .send()
            .unwrap();
        let status = response.status().as_u16();
        let headers = response.headers().clone();
        (status, headers, response.text().unwrap())
    })
    .await
    .unwrap()
}

#[tokio::test(flavor = "multi_thread")]
async fn refused_handshake_is_relayed() {
    let (setup, _server, addr) = serve("");
    let (status, headers, body) = upgrade_get(addr, "/denied/").await;
    assert_eq!(status, 401);
    assert!(headers.get("upgrade").is_none());
    assert!(headers.get("sec-websocket-accept").is_none());
    assert_eq!(headers["content-type"], "application/json");
    assert_eq!(body, r#"{"code":"denied"}"#);
    assert_eq!(setup.requests_by("GET").len(), 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn non_live_app_ignores_upgrade() {
    let (_setup, _server, addr) = serve("");
    let (status, headers, body) = upgrade_get(addr, "/static/").await;
    assert_eq!(status, 200);
    assert!(headers.get("sec-websocket-accept").is_none());
    assert!(!body.is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn client_live_headers_are_stripped() {
    let (setup, _server, addr) = serve("");
    let (mut ws, _) = connect(
        addr,
        "/",
        &[SUBPROTOCOL],
        &[
            ("x-ss-live", "forged"),
            ("x-ss-live-accept", "forged"),
            ("x-ss-live-extra", "forged"),
        ],
    )
    .await
    .unwrap();
    ws.send(Message::text("{}")).await.unwrap();
    assert_eq!(text(&mut ws).await, "{}");
    let requests = setup.requests();
    assert_eq!(requests.len(), 2);
    for request in requests {
        let headers = request["headers"].as_object().unwrap();
        assert_eq!(headers["HTTP_X_SS_LIVE"], "websocket", "{request}");
        assert!(!headers.contains_key("HTTP_X_SS_LIVE_ACCEPT"), "{request}");
        assert!(!headers.contains_key("HTTP_X_SS_LIVE_EXTRA"), "{request}");
        assert!(!request.to_string().contains("forged"), "{request}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn logout_closes_4401() {
    let (_setup, _server, addr) = serve("");
    let (mut ws, _) = connect(addr, "/", &[SUBPROTOCOL], &[]).await.unwrap();
    ws.send(Message::text("logout")).await.unwrap();
    assert_eq!(close_code(&mut ws).await.0, close::UNAUTHORIZED);
}

#[tokio::test(flavor = "multi_thread")]
async fn answers_map_to_close_codes() {
    let (_setup, _server, addr) = serve("");
    // 204: nothing is sent, and the connection stays open.
    let (mut ws, _) = connect(addr, "/", &[SUBPROTOCOL], &[]).await.unwrap();
    ws.send(Message::text("silent")).await.unwrap();
    ws.send(Message::text("after")).await.unwrap();
    assert_eq!(text(&mut ws).await, "after");
    for (command, code) in [("forbid", close::FORBIDDEN), ("fail", close::INTERNAL)] {
        let (mut ws, _) = connect(addr, "/", &[SUBPROTOCOL], &[]).await.unwrap();
        ws.send(Message::text(command)).await.unwrap();
        assert_eq!(close_code(&mut ws).await.0, code, "{command}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn binary_message_closes_1003() {
    let (_setup, _server, addr) = serve("");
    let (mut ws, _) = connect(addr, "/", &[SUBPROTOCOL], &[]).await.unwrap();
    ws.send(Message::binary(vec![1, 2, 3])).await.unwrap();
    assert_eq!(close_code(&mut ws).await.0, close::UNSUPPORTED);
}

#[tokio::test(flavor = "multi_thread")]
async fn oversized_closes_1009() {
    let (_setup, _server, addr) = serve("");
    let (mut ws, _) = connect(addr, "/", &[SUBPROTOCOL], &[]).await.unwrap();
    // Exactly the limit is relayed, and its echo (as long) comes back.
    ws.send(Message::text("a".repeat(MAX_MESSAGE)))
        .await
        .unwrap();
    assert_eq!(text(&mut ws).await.len(), MAX_MESSAGE);
    ws.send(Message::text("a".repeat(MAX_MESSAGE + 1)))
        .await
        .unwrap();
    assert_eq!(close_code(&mut ws).await.0, close::TOO_BIG);
}

#[tokio::test(flavor = "multi_thread")]
#[cfg_attr(
    not(feature = "test-hooks"),
    ignore = "the 2 s idle timeout is a test hook: run with --features test-hooks"
)]
async fn idle_closes() {
    let (_setup, _server, addr) = serve_with(Options {
        env: &[("SPEEDYSPEC_TEST_LIVE_IDLE_MS", "2000")],
        ..Options::default()
    });
    let (mut ws, _) = connect(addr, "/", &[SUBPROTOCOL], &[]).await.unwrap();
    ws.send(Message::text("{}")).await.unwrap();
    assert_eq!(text(&mut ws).await, "{}");
    let quiet = Instant::now();
    let (code, _) = close_code(&mut ws).await;
    assert_eq!(code, 1001, "going away");
    let waited = quiet.elapsed();
    assert!(
        waited >= Duration::from_millis(1500) && waited < Duration::from_secs(10),
        "{waited:?}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn drain_closes_1012() {
    let (setup, server, addr) = serve("");
    let (mut ws, _) = connect(addr, "/", &[SUBPROTOCOL], &[]).await.unwrap();
    ws.send(Message::text("{}")).await.unwrap();
    assert_eq!(text(&mut ws).await, "{}");
    // A relay in flight when the generation stops accepting finishes first.
    ws.send(Message::text("sleep-drain")).await.unwrap();
    let started = Instant::now();
    while !setup.requests().iter().any(|r| r["body"] == "sleep-drain") {
        assert!(started.elapsed() < ANSWER, "the relay never reached PHP");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    std::process::Command::new("kill")
        .arg("-TERM")
        .arg(server.child.id().to_string())
        .status()
        .unwrap();
    let (code, texts) = close_code(&mut ws).await;
    assert_eq!(texts, ["sleep-drain"]);
    assert_eq!(code, close::RESTART);
}

#[tokio::test(flavor = "multi_thread")]
async fn in_flight_is_bounded() {
    let (setup, _server, addr) = serve_with(Options {
        php: "workers = { min = 4, max = 4 }",
        extra: "[live]\nmax_in_flight = 2\n",
        ..Options::default()
    });
    let (mut ws, _) = connect(addr, "/", &[SUBPROTOCOL], &[]).await.unwrap();
    let started = Instant::now();
    for i in 0..5 {
        ws.send(Message::text(format!("sleep{i}"))).await.unwrap();
    }
    let mut answers = Vec::new();
    for _ in 0..5 {
        answers.push(text(&mut ws).await);
    }
    assert!(started.elapsed() >= Duration::from_secs(2));
    answers.sort();
    assert_eq!(answers, ["sleep0", "sleep1", "sleep2", "sleep3", "sleep4"]);

    // At no moment did PHP run more than two of them, though four workers were free.
    let mut events = Vec::new();
    for line in setup.requests() {
        if line["method"] == "POST" {
            events.push((line["t"].as_f64().unwrap(), 1));
        } else if line.get("done").is_some() {
            events.push((line["t"].as_f64().unwrap(), -1));
        }
    }
    events.sort_by(|a, b| a.partial_cmp(b).unwrap());
    let (mut running, mut most) = (0, 0);
    for (_, step) in events {
        running += step;
        most = most.max(running);
    }
    assert!(most <= 2, "{most} relays ran at once");
}

#[tokio::test(flavor = "multi_thread")]
async fn access_check_runs_first() {
    let (setup, _server, addr) = serve_with(Options {
        access: Some("signed-in"),
        ..Options::default()
    });
    match connect(addr, "/", &[SUBPROTOCOL], &[]).await {
        Err(tungstenite::Error::Http(response)) => {
            assert_eq!(response.status().as_u16(), 401);
        }
        other => panic!("expected the gate's refusal, got {other:?}"),
    }
    assert!(setup.requests().is_empty(), "PHP saw a handshake");
}

// WebTransport (HTTP/3 extended CONNECT with `:protocol webtransport`): one message per bidirectional stream.

/// `protocol` as a structured-field string, as `WT-Protocol` carries it.
fn sf_string(protocol: &str) -> String {
    format!("\"{protocol}\"")
}

#[tokio::test(flavor = "multi_thread")]
async fn wt_echoes_over_h3() {
    let (setup, _server, quic, ca) = serve_h3(Options::default());
    let session = support::h3::wt_connect(quic, &ca, "/", &[SUBPROTOCOL]).await;
    assert_eq!(session.status, 200);
    assert_eq!(session.headers["wt-protocol"], sf_string(SUBPROTOCOL));
    assert_eq!(session.call(br#"{"x":1}"#).await, br#"{"x":1}"#);
    // 204: the stream is finished with no answer, and the session stays open.
    assert_eq!(session.call(b"silent").await, b"");
    assert_eq!(session.call(br#"{"x":2}"#).await, br#"{"x":2}"#);

    let handshake = &setup.requests_by("GET")[0];
    assert_eq!(handshake["headers"]["HTTP_X_SS_LIVE"], "webtransport");
    assert_eq!(
        handshake["headers"]["HTTP_X_SS_LIVE_PROTOCOLS"],
        SUBPROTOCOL
    );
    let frames = setup.requests_by("POST");
    assert_eq!(frames.len(), 3);
    assert_eq!(frames[0]["uri"], "/");
    assert_eq!(frames[0]["headers"]["HTTP_X_SS_LIVE"], "webtransport");
    assert_eq!(frames[0]["body"], r#"{"x":1}"#);
    session.end();
}

#[tokio::test(flavor = "multi_thread")]
async fn wt_bearer_is_relayed_not_echoed() {
    let (setup, server, quic, ca) = serve_h3(Options::default());
    let session =
        support::h3::wt_connect(quic, &ca, "/", &[SUBPROTOCOL, "bearer.abc.def.ghi"]).await;
    assert_eq!(session.status, 200);
    assert_eq!(session.headers["wt-protocol"], sf_string(SUBPROTOCOL));
    let all_headers = format!("{:?}", session.headers);
    assert!(!all_headers.contains("abc.def.ghi"), "{all_headers}");
    assert_eq!(session.call(b"auth").await, b"Bearer abc.def.ghi");

    let handshake = &setup.requests_by("GET")[0];
    assert_eq!(
        handshake["headers"]["HTTP_AUTHORIZATION"],
        "Bearer abc.def.ghi"
    );
    assert_eq!(
        handshake["headers"]["HTTP_X_SS_LIVE_PROTOCOLS"],
        SUBPROTOCOL
    );
    assert!(!handshake["uri"].as_str().unwrap().contains("abc.def.ghi"));
    session.end();
    let log = server.log().join("\n");
    assert!(!log.contains("abc.def.ghi"), "the token was logged: {log}");
}

#[tokio::test(flavor = "multi_thread")]
async fn wt_concurrent_streams() {
    let (setup, _server, quic, ca) = serve_h3(Options {
        php: "workers = { min = 3, max = 3 }",
        ..Options::default()
    });
    let session = support::h3::wt_connect(quic, &ca, "/", &[SUBPROTOCOL]).await;
    let started = Instant::now();
    let mut streams = Vec::new();
    for i in 0..3 {
        streams.push(session.send(format!("sleep{i}").as_bytes()).await);
    }
    let answers =
        futures_util::future::join_all(streams.iter_mut().map(support::h3::WtSession::read)).await;
    let mut answers: Vec<String> = answers
        .into_iter()
        .map(|answer| String::from_utf8(answer.expect("answered")).unwrap())
        .collect();
    answers.sort();
    assert_eq!(answers, ["sleep0", "sleep1", "sleep2"]);
    // Each sleeps a second: they ran side by side, not one after another.
    assert!(
        started.elapsed() < Duration::from_millis(2900),
        "{:?}",
        started.elapsed()
    );
    assert_eq!(setup.requests_by("POST").len(), 3);
    session.end();
}

#[tokio::test(flavor = "multi_thread")]
async fn wt_logout_closes_4401() {
    let (_setup, _server, quic, ca) = serve_h3(Options::default());
    let mut session = support::h3::wt_connect(quic, &ca, "/", &[SUBPROTOCOL]).await;
    let mut stream = session.send(b"logout").await;
    assert_eq!(session.closed().await, Some(u32::from(close::UNAUTHORIZED)));
    // The message that closed the session gets no answer.
    assert_ne!(
        support::h3::WtSession::read(&mut stream).await,
        Some(b"logout".to_vec())
    );
    session.end();
}

#[tokio::test(flavor = "multi_thread")]
async fn wt_oversized_closes_1009() {
    let (_setup, _server, quic, ca) = serve_h3(Options::default());
    let mut session = support::h3::wt_connect(quic, &ca, "/", &[SUBPROTOCOL]).await;
    // Exactly the limit is relayed, and its echo (as long) comes back.
    assert_eq!(
        session.call("a".repeat(MAX_MESSAGE).as_bytes()).await.len(),
        MAX_MESSAGE
    );
    let _stream = session.send("a".repeat(MAX_MESSAGE + 1).as_bytes()).await;
    assert_eq!(session.closed().await, Some(u32::from(close::TOO_BIG)));
    session.end();
}

#[tokio::test(flavor = "multi_thread")]
async fn wt_drain_closes_1012() {
    let (setup, server, quic, ca) = serve_h3(Options::default());
    let mut session = support::h3::wt_connect(quic, &ca, "/", &[SUBPROTOCOL]).await;
    assert_eq!(session.call(b"{}").await, b"{}");
    // A relay in flight when the generation stops accepting finishes first.
    let mut stream = session.send(b"sleep-drain").await;
    let started = Instant::now();
    while !setup.requests().iter().any(|r| r["body"] == "sleep-drain") {
        assert!(started.elapsed() < ANSWER, "the relay never reached PHP");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    std::process::Command::new("kill")
        .arg("-TERM")
        .arg(server.child.id().to_string())
        .status()
        .unwrap();
    assert_eq!(
        support::h3::WtSession::read(&mut stream).await,
        Some(b"sleep-drain".to_vec())
    );
    assert_eq!(session.closed().await, Some(u32::from(close::RESTART)));
    session.end();
}

#[tokio::test(flavor = "multi_thread")]
async fn wt_on_non_live_app_is_501() {
    let (setup, _server, quic, ca) = serve_h3(Options::default());
    let session = support::h3::wt_connect(quic, &ca, "/static/", &[SUBPROTOCOL]).await;
    assert_eq!(session.status, 501);
    assert!(session.headers.get("wt-protocol").is_none());
    assert!(setup.requests_by("GET").is_empty());
    session.end();
}

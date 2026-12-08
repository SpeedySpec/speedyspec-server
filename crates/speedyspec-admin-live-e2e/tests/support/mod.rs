//! Clients for the end-to-end tests: one live connection type over the three transports, and REST over a kept-open
//! HTTP/1.1 connection.
#![allow(dead_code)]

pub mod cases;
pub mod h3;
pub mod server;

use std::collections::VecDeque;
use std::time::Duration;

use futures_util::{SinkExt, StreamExt};
use serde_json::Value;
use speedyspec_admin_contracts::NAMESPACE;
use tokio::io::{AsyncRead, AsyncWrite};
use tokio_tungstenite::WebSocketStream;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::protocol::Role;
use tokio_tungstenite::tungstenite::{self, Message};

pub use server::{ADMIN_ORIGIN, Options, Server};

/// WordPress's REST root, where the stand-in serves its routes.
pub const REST_ROOT: &str = "/wp-json";

/// `{rest root}/ss-admin-api/v1{route}`.
pub fn admin_path(route: &str) -> String {
    format!("{REST_ROOT}/{NAMESPACE}{route}")
}

/// `GET translations?domain=wp-admin-site&locale=en_US`: answered 200 signed out, so it is what the tests compare a
/// live result with, wait for the app on, and warm a connection with. (The route requires `locale`; the REST index,
/// `{rest root}/`, needs WordPress functions the stand-in does not define.)
pub fn ready_path() -> String {
    admin_path("/translations?domain=wp-admin-site&locale=en_US")
}

/// The live route: `GET` upgrades, `POST` takes a frame (`speedyspec-transport-live`'s `/live`).
pub fn live_path() -> String {
    admin_path("/live")
}

/// How long a test waits for one answer: a fresh worker's first request is slow on a cold disk.
pub const ANSWER: Duration = Duration::from_secs(60);

/// The ways a client reaches the live route.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Transport {
    /// WebSocket, HTTP/1.1 `Upgrade`.
    Http1,
    /// WebSocket over HTTP/2 extended CONNECT (RFC 8441), cleartext with prior knowledge.
    Http2,
    /// WebTransport over HTTP/3 extended CONNECT.
    Http3,
}

/// An upgrade the server answered without opening a connection: the app's status and JSON body.
#[derive(Debug)]
pub struct Refused {
    pub status: u16,
    pub body: Value,
}

type H1Ws = WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>;
type H2Ws = WebSocketStream<hyper_util::rt::TokioIo<hyper::upgrade::Upgraded>>;

/// An open live connection.
pub enum Live {
    Http1(H1Ws),
    Http2(H2Ws),
    /// The session (boxed: it is several times the size of a WebSocket) and its streams sent and not yet read, oldest
    /// first.
    WebTransport(Box<h3::WtSession>, VecDeque<quinn::RecvStream>),
}

/// Opens a live connection over `transport`, offering `protocols`, with `headers` on the upgrade.
pub async fn open(
    server: &Server,
    transport: Transport,
    protocols: &[&str],
    headers: &[(&str, &str)],
) -> Result<Live, Refused> {
    match transport {
        Transport::Http1 => open_http1(server, protocols, headers).await,
        Transport::Http2 => open_http2(server, protocols, headers).await,
        Transport::Http3 => {
            let session = h3::wt_connect(
                server.quic,
                &server.ca,
                &ready_path(),
                &live_path(),
                protocols,
                headers,
            )
            .await;
            if session.status == 200 {
                Ok(Live::WebTransport(Box::new(session), VecDeque::new()))
            } else {
                let refused = Refused {
                    status: session.status,
                    body: json_or_text(&session.body),
                };
                session.end();
                Err(refused)
            }
        }
    }
}

/// Opens a live connection offering only `ss-jsonrpc.v1`, and expects it accepted.
pub async fn open_plain(server: &Server, transport: Transport) -> Live {
    open(
        server,
        transport,
        &[speedyspec_runtime_contract::live::SUBPROTOCOL],
        &[],
    )
    .await
    .unwrap_or_else(|refused| panic!("{transport:?}: the upgrade was refused: {refused:?}"))
}

fn json_or_text(body: &[u8]) -> Value {
    serde_json::from_slice(body)
        .unwrap_or_else(|_| Value::String(String::from_utf8_lossy(body).into_owned()))
}

async fn open_http1(
    server: &Server,
    protocols: &[&str],
    headers: &[(&str, &str)],
) -> Result<Live, Refused> {
    let mut request = format!("ws://{}{}", server.tcp, live_path())
        .into_client_request()
        .unwrap();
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
    match tokio::time::timeout(ANSWER, tokio_tungstenite::connect_async(request))
        .await
        .expect("the handshake answered in time")
    {
        Ok((ws, _)) => Ok(Live::Http1(ws)),
        Err(tungstenite::Error::Http(response)) => Err(Refused {
            status: response.status().as_u16(),
            body: json_or_text(response.body().as_deref().unwrap_or_default()),
        }),
        Err(other) => panic!("the HTTP/1.1 upgrade failed: {other}"),
    }
}

async fn open_http2(
    server: &Server,
    protocols: &[&str],
    headers: &[(&str, &str)],
) -> Result<Live, Refused> {
    use http_body_util::{BodyExt, Empty};
    use hyper_util::rt::{TokioExecutor, TokioIo};

    let stream = tokio::net::TcpStream::connect(server.tcp).await.unwrap();
    stream.set_nodelay(true).unwrap();
    let (mut sender, connection) =
        hyper::client::conn::http2::handshake(TokioExecutor::new(), TokioIo::new(stream))
            .await
            .unwrap();
    tokio::spawn(connection);
    // A first request, so the server's SETTINGS (with SETTINGS_ENABLE_CONNECT_PROTOCOL) have arrived.
    let warm = http::Request::get(format!("http://{}{}", server.tcp, ready_path()))
        .body(Empty::<bytes::Bytes>::new())
        .unwrap();
    let warm = sender.send_request(warm).await.unwrap();
    warm.into_body().collect().await.unwrap();
    let mut request = http::Request::builder()
        .method(http::Method::CONNECT)
        .uri(format!("http://{}{}", server.tcp, live_path()))
        .header("sec-websocket-version", "13");
    if !protocols.is_empty() {
        request = request.header("sec-websocket-protocol", protocols.join(", "));
    }
    for (name, value) in headers {
        request = request.header(*name, *value);
    }
    let mut request = request.body(Empty::<bytes::Bytes>::new()).unwrap();
    request
        .extensions_mut()
        .insert(hyper::ext::Protocol::from_static("websocket"));
    let response = tokio::time::timeout(ANSWER, sender.send_request(request))
        .await
        .expect("the CONNECT answered in time")
        .unwrap();
    if response.status() != http::StatusCode::OK {
        let status = response.status().as_u16();
        let body = response.into_body().collect().await.unwrap().to_bytes();
        return Err(Refused {
            status,
            body: json_or_text(&body),
        });
    }
    let upgraded = hyper::upgrade::on(response).await.unwrap();
    let ws = WebSocketStream::from_raw_socket(TokioIo::new(upgraded), Role::Client, None).await;
    Ok(Live::Http2(ws))
}

async fn ws_send<S: AsyncRead + AsyncWrite + Unpin>(ws: &mut WebSocketStream<S>, text: &str) {
    ws.send(Message::text(text)).await.unwrap();
}

async fn ws_recv<S: AsyncRead + AsyncWrite + Unpin>(ws: &mut WebSocketStream<S>) -> String {
    loop {
        let message = tokio::time::timeout(ANSWER, ws.next())
            .await
            .expect("a message in time")
            .expect("the connection is open")
            .expect("a valid message");
        match message {
            Message::Text(text) => return text.to_string(),
            Message::Ping(_) | Message::Pong(_) => {}
            other => panic!("expected a text message, got {other:?}"),
        }
    }
}

impl Live {
    /// Sends one message (a WebSocket text message, or a WebTransport stream).
    pub async fn send(&mut self, text: &str) {
        match self {
            Live::Http1(ws) => ws_send(ws, text).await,
            Live::Http2(ws) => ws_send(ws, text).await,
            Live::WebTransport(session, pending) => {
                pending.push_back(session.send(text.as_bytes()).await);
            }
        }
    }

    /// The next answer: a WebSocket's next text message, or the oldest unread stream's answer.
    pub async fn recv(&mut self) -> String {
        match self {
            Live::Http1(ws) => ws_recv(ws).await,
            Live::Http2(ws) => ws_recv(ws).await,
            Live::WebTransport(_, pending) => {
                let mut stream = pending.pop_front().expect("a message was sent");
                let answer = h3::WtSession::read(&mut stream)
                    .await
                    .expect("the stream was answered");
                String::from_utf8(answer).unwrap()
            }
        }
    }

    /// Sends `frame` and parses its answer.
    pub async fn call(&mut self, frame: &Value) -> Value {
        self.send_raw(&frame.to_string()).await
    }

    /// Sends `text` as it is and parses its answer.
    pub async fn send_raw(&mut self, text: &str) -> Value {
        self.send(text).await;
        let answer = self.recv().await;
        serde_json::from_str(&answer).unwrap_or_else(|_| panic!("not JSON: {answer:?}"))
    }

    pub async fn close(self) {
        match self {
            Live::Http1(mut ws) => {
                let _ = ws.close(None).await;
            }
            Live::Http2(mut ws) => {
                let _ = ws.close(None).await;
            }
            Live::WebTransport(session, _) => (*session).end(),
        }
    }
}

/// A JSON-RPC 2.0 call.
pub fn rpc(id: i64, method: &str, params: Value) -> Value {
    serde_json::json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params})
}

/// REST over one kept-open HTTP/1.1 connection.
pub struct Rest {
    sender: hyper::client::conn::http1::SendRequest<http_body_util::Full<bytes::Bytes>>,
    host: String,
}

impl Rest {
    pub async fn connect(server: &Server) -> Rest {
        use hyper_util::rt::TokioIo;

        let stream = tokio::net::TcpStream::connect(server.tcp).await.unwrap();
        stream.set_nodelay(true).unwrap();
        let (sender, connection) = hyper::client::conn::http1::handshake(TokioIo::new(stream))
            .await
            .unwrap();
        tokio::spawn(connection);
        Rest {
            sender,
            host: server.tcp.to_string(),
        }
    }

    /// One request: (status, body).
    pub async fn request(
        &mut self,
        method: http::Method,
        path: &str,
        body: Option<&[u8]>,
    ) -> (u16, Vec<u8>) {
        use http_body_util::{BodyExt, Full};

        let mut request = http::Request::builder()
            .method(method)
            .uri(path)
            .header("host", &self.host);
        if body.is_some() {
            request = request.header("content-type", "application/json");
        }
        let request = request
            .body(Full::new(bytes::Bytes::copy_from_slice(
                body.unwrap_or_default(),
            )))
            .unwrap();
        self.sender.ready().await.unwrap();
        let response = tokio::time::timeout(ANSWER, self.sender.send_request(request))
            .await
            .expect("an answer in time")
            .unwrap();
        let status = response.status().as_u16();
        let body = response.into_body().collect().await.unwrap().to_bytes();
        (status, body.to_vec())
    }

    /// `GET path`: (status, JSON body).
    pub async fn get_json(&mut self, path: &str) -> (u16, Value) {
        let (status, body) = self.request(http::Method::GET, path, None).await;
        (status, json_or_text(&body))
    }
}

/// Generates one `#[tokio::test]` per case in [`cases`] for each `module => Transport` given.
#[allow(unused_macros)]
macro_rules! every_case {
    ($($module:ident => $transport:ident),+ $(,)?) => {
        $(
            mod $module {
                use super::support::{Transport, cases};

                every_case!(@cases $transport;
                    translations_over_live_equals_rest,
                    router_signed_out_is_route_error_401,
                    batch_of_three_in_order_with_a_notification,
                    unknown_method_is_32601,
                    bad_path_param_is_32602,
                    foreign_origin_is_refused,
                    allowed_admin_origin_is_accepted,
                    forged_bearer_is_refused_at_upgrade,
                    worker_survives_a_bad_frame,
                    session_not_pinned,
                );
            }
        )+
    };
    (@cases $transport:ident; $($case:ident),+ $(,)?) => {
        $(
            #[tokio::test(flavor = "multi_thread")]
            async fn $case() {
                cases::$case(Transport::$transport).await;
            }
        )+
    };
}

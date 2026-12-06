//! Live connections to a live app (docs/live-mounts.md): recognizing an upgrade, the handshake the app decides, and
//! the relay loop that turns every message into an ordinary request to the app.
//!
//! Each connection kind is a [`LiveSession`] (Strategy): [`WsSession`] is a WebSocket over HTTP/1.1 or HTTP/2
//! extended CONNECT, and [`crate::live_webtransport::WtSession`] a WebTransport session over HTTP/3. [`relay`] is the
//! one loop every kind runs (Template Method: read, limit, relay, answer, close).

use std::future::Future;
use std::sync::Arc;
use std::time::Duration;

use bytes::Bytes;
use futures_util::stream::FuturesUnordered;
use futures_util::{SinkExt, StreamExt};
use http::{HeaderMap, HeaderName, HeaderValue, Method, StatusCode, header};
use salvo::hyper::upgrade::OnUpgrade;
use salvo::{ConnCtrl, Depot, FlowCtrl, Handler, Request, Response, async_trait};
use speedyspec_runtime_contract::live::{
    IDLE_TIMEOUT_SECS, LIVE_ACCEPT_HEADER, LIVE_HEADER, LIVE_PROTOCOLS_HEADER, MAX_MESSAGE,
    PING_SECS, app_protocols, bearer_from_protocols, close,
};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite};
use tokio_tungstenite::WebSocketStream;
use tokio_tungstenite::tungstenite::protocol::frame::coding::CloseCode;
use tokio_tungstenite::tungstenite::protocol::{CloseFrame, Role, WebSocketConfig};
use tokio_tungstenite::tungstenite::{self, Message, Utf8Bytes};

use crate::handlers::{FrameAnswer, Handshake, LiveEndpoint, LiveKind, LiveRequest, PhpCall, text};

/// The limits every live connection keeps.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LiveSettings {
    /// How many of a connection's messages may be relayed or waiting for a worker at once.
    pub max_in_flight: usize,
    /// No traffic for this long closes the connection.
    pub idle: Duration,
    /// How often the server pings.
    pub ping: Duration,
}

impl Default for LiveSettings {
    fn default() -> Self {
        LiveSettings {
            max_in_flight: speedyspec_runtime_contract::live::DEFAULT_MAX_IN_FLIGHT,
            idle: Duration::from_secs(IDLE_TIMEOUT_SECS),
            ping: Duration::from_secs(PING_SECS),
        }
    }
}

/// A generation's signal to its live connections: when it stops accepting, every one of them closes with `1012`
/// once its relays in flight have answered. A hoop: it hands itself to the gate through the depot.
///
/// It also counts the open sessions that ride on a QUIC connection (WebTransport): a draining generation releases its
/// QUIC endpoint at once, which ends them, so it waits for them to close first ([`LiveDrain::quic_sessions_closed`]).
#[derive(Clone, Debug)]
pub struct LiveDrain {
    closing: Arc<tokio::sync::watch::Sender<bool>>,
    quic_sessions: Arc<tokio::sync::watch::Sender<usize>>,
}

impl Default for LiveDrain {
    fn default() -> Self {
        LiveDrain {
            closing: Arc::new(tokio::sync::watch::Sender::new(false)),
            quic_sessions: Arc::new(tokio::sync::watch::Sender::new(0)),
        }
    }
}

impl LiveDrain {
    /// Closes every live connection, and every one opened from now on, with `1012`.
    pub fn close_all(&self) {
        self.closing.send_replace(true);
    }

    /// Lets new live connections stay open again (the generation resumed).
    pub fn reopen(&self) {
        self.closing.send_replace(false);
    }

    /// Resolves once no session rides on a QUIC connection of this generation.
    pub async fn quic_sessions_closed(&self) {
        let mut receiver = self.quic_sessions.subscribe();
        let _ = receiver.wait_for(|open| *open == 0).await;
    }

    /// Counts a session on a QUIC connection until the guard is dropped.
    pub(crate) fn quic_session(&self) -> QuicSessionGuard {
        self.quic_sessions.send_modify(|open| *open += 1);
        QuicSessionGuard(self.quic_sessions.clone())
    }

    /// Whether the connections are told to close.
    pub(crate) fn is_closing(&self) -> bool {
        *self.closing.borrow()
    }

    /// Resolves once the connections are told to close.
    fn closing(&self) -> impl Future<Output = ()> + Send + 'static {
        let mut receiver = self.closing.subscribe();
        async move {
            if receiver.wait_for(|closing| *closing).await.is_err() {
                std::future::pending::<()>().await;
            }
        }
    }
}

/// An open session on a QUIC connection, counted by [`LiveDrain`] while it lives.
#[derive(Debug)]
pub(crate) struct QuicSessionGuard(Arc<tokio::sync::watch::Sender<usize>>);

impl Drop for QuicSessionGuard {
    fn drop(&mut self) {
        self.0.send_modify(|open| *open -= 1);
    }
}

#[async_trait]
impl Handler for LiveDrain {
    async fn handle(
        &self,
        req: &mut Request,
        depot: &mut Depot,
        res: &mut Response,
        ctrl: &mut FlowCtrl,
    ) {
        depot.insert_typed(self.clone());
        ctrl.call_next(req, depot, res).await;
    }
}

/// What kind of upgrade a request asks for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Upgrade {
    /// None: an ordinary request.
    None,
    /// An HTTP/1.1 `GET` with `Connection: upgrade` and `Upgrade: websocket`.
    WebSocketH1,
    /// An HTTP/2 extended `CONNECT` with `:protocol websocket` (RFC 8441).
    WebSocketH2,
    /// An HTTP/3 extended `CONNECT` with `:protocol webtransport`.
    WebTransport,
    /// Any other `CONNECT`.
    Connect,
}

/// Whether `value`, a comma-separated header, holds `token` (ASCII case-insensitive).
fn has_token(headers: &HeaderMap, name: HeaderName, token: &str) -> bool {
    headers
        .get_all(name)
        .iter()
        .filter_map(|value| value.to_str().ok())
        .flat_map(|value| value.split(','))
        .any(|item| item.trim().eq_ignore_ascii_case(token))
}

pub(crate) fn upgrade_of(req: &Request) -> Upgrade {
    if req.method() == Method::CONNECT {
        let websocket = req
            .extensions()
            .get::<salvo::hyper::ext::Protocol>()
            .is_some_and(|protocol| protocol.as_str().eq_ignore_ascii_case("websocket"));
        let webtransport =
            req.extensions().get::<h3::ext::Protocol>() == Some(&h3::ext::Protocol::WEB_TRANSPORT);
        return if websocket {
            Upgrade::WebSocketH2
        } else if webtransport {
            Upgrade::WebTransport
        } else {
            Upgrade::Connect
        };
    }
    if req.method() == Method::GET
        && req.version() <= http::Version::HTTP_11
        && has_token(req.headers(), header::CONNECTION, "upgrade")
        && has_token(req.headers(), header::UPGRADE, "websocket")
    {
        return Upgrade::WebSocketH1;
    }
    Upgrade::None
}

/// The protocols a WebSocket client offered (`Sec-WebSocket-Protocol`), credentials included, in order.
pub fn offered_protocols(headers: &HeaderMap) -> Vec<String> {
    headers
        .get_all(header::SEC_WEBSOCKET_PROTOCOL)
        .iter()
        .filter_map(|value| value.to_str().ok())
        .flat_map(|value| value.split(','))
        .map(str::trim)
        .filter(|protocol| !protocol.is_empty())
        .map(str::to_string)
        .collect()
}

/// Headers that belong to one connection, never passed on (RFC 9110 §7.6.1), and those a relay request sets itself.
const NOT_RELAYED: &[&str] = &[
    "connection",
    "keep-alive",
    "proxy-connection",
    "proxy-authenticate",
    "proxy-authorization",
    "te",
    "trailer",
    "transfer-encoding",
    "upgrade",
    "content-length",
    "content-type",
    "content-encoding",
];

/// Prefixes no relay request or upgrade answer takes from the other side: the transports' own headers, and the live
/// headers only the server sets.
const NOT_RELAYED_PREFIXES: &[&str] = &["sec-websocket-", "wt-", "x-ss-live"];

/// Whether a header may pass between the client and the app on a live connection. `connection` lists more
/// hop-by-hop headers by name.
fn relayed(name: &HeaderName, connection: &[String]) -> bool {
    let name = name.as_str();
    !NOT_RELAYED.contains(&name)
        && !NOT_RELAYED_PREFIXES
            .iter()
            .any(|prefix| name.starts_with(prefix))
        && !connection.iter().any(|listed| listed == name)
}

/// The header names a `Connection` header lists, lowercased.
fn connection_listed(headers: &HeaderMap) -> Vec<String> {
    headers
        .get_all(header::CONNECTION)
        .iter()
        .filter_map(|value| value.to_str().ok())
        .flat_map(|value| value.split(','))
        .map(|name| name.trim().to_ascii_lowercase())
        .filter(|name| !name.is_empty())
        .collect()
}

/// The headers of every relay request of a connection: the client's end-to-end headers, without hop-by-hop headers,
/// `Sec-WebSocket-*`, `WT-*` and any client-sent `X-SS-Live*`; then `X-SS-Live: <kind>`, `X-SS-Live-Protocols` (the
/// offered protocols without credentials) and, when the client offered `bearer.<token>`, `Authorization: Bearer
/// <token>` in place of any `Authorization` it sent. `offered` is everything the client offered.
pub fn relay_headers(client: &HeaderMap, kind: LiveKind, offered: &[String]) -> HeaderMap {
    let connection = connection_listed(client);
    let mut headers = HeaderMap::new();
    for (name, value) in client {
        if relayed(name, &connection) {
            headers.append(name.clone(), value.clone());
        }
    }
    headers.insert(
        live_name(LIVE_HEADER),
        HeaderValue::from_static(kind.as_str()),
    );
    let protocols = app_protocols(offered.iter().map(String::as_str)).join(", ");
    if let Ok(value) = HeaderValue::from_str(&protocols) {
        headers.insert(live_name(LIVE_PROTOCOLS_HEADER), value);
    }
    if let Some(token) = bearer_from_protocols(offered.iter().map(String::as_str))
        && let Ok(mut value) = HeaderValue::from_str(&format!("Bearer {token}"))
    {
        value.set_sensitive(true);
        headers.insert(header::AUTHORIZATION, value);
    }
    headers
}

/// One of the contract's header names.
fn live_name(name: &'static str) -> HeaderName {
    HeaderName::from_bytes(name.as_bytes()).expect("the contract's header names are valid")
}

/// The app's answer to a handshake: only a `200` naming one of `offered` (the app protocols the client offered) in
/// `X-SS-Live-Accept` upgrades, and the upgrade then takes the answer's end-to-end headers (a `Set-Cookie`, say). Any
/// other answer goes to the client as it is, without `X-SS-Live-Accept`.
pub fn handshake_answer(mut response: http::Response<Bytes>, offered: &[String]) -> Handshake {
    let accept = live_name(LIVE_ACCEPT_HEADER);
    let accepted = response
        .headers()
        .get(&accept)
        .and_then(|value| value.to_str().ok())
        .map(str::trim)
        .filter(|protocol| offered.iter().any(|offer| offer == protocol))
        .map(str::to_string);
    match accepted {
        Some(protocol) if response.status() == StatusCode::OK => {
            let connection = connection_listed(response.headers());
            let mut headers = HeaderMap::new();
            for (name, value) in response.headers() {
                if relayed(name, &connection) {
                    headers.append(name.clone(), value.clone());
                }
            }
            Handshake::Accepted { protocol, headers }
        }
        _ => {
            response.headers_mut().remove(accept);
            Handshake::Refused(response)
        }
    }
}

/// What the server does with the app's answer to one message.
pub fn frame_answer(status: StatusCode, body: Bytes) -> FrameAnswer {
    match status {
        StatusCode::OK if body.len() > MAX_MESSAGE => FrameAnswer::Close(close::TOO_BIG),
        StatusCode::OK if std::str::from_utf8(&body).is_err() => {
            FrameAnswer::Close(close::INTERNAL)
        }
        StatusCode::OK => FrameAnswer::Reply(body),
        StatusCode::NO_CONTENT => FrameAnswer::Nothing,
        StatusCode::UNAUTHORIZED => FrameAnswer::Close(close::UNAUTHORIZED),
        StatusCode::FORBIDDEN => FrameAnswer::Close(close::FORBIDDEN),
        _ => FrameAnswer::Close(close::INTERNAL),
    }
}

/// What a session read.
pub enum Inbound<R> {
    /// A message to relay, and where its answer goes.
    Message(Bytes, R),
    /// Traffic that is not a message (a ping or a pong).
    Traffic,
    /// A message the server refuses: close with this code.
    Refuse(u16),
    /// The client closed the connection, or it broke.
    Gone,
}

/// One kind of live connection (Strategy). Every method's future must be safe to drop before it completes: the relay
/// loop races [`LiveSession::next`] against answers, pings and the drain.
pub trait LiveSession: Send {
    /// Where a message's answer goes (nothing for a WebSocket; its stream for WebTransport).
    type Reply: Send + 'static;
    /// The next thing the client sent.
    fn next(&mut self) -> impl Future<Output = Inbound<Self::Reply>> + Send;
    /// Sends an answer; an error means the connection is gone.
    fn answer(
        &mut self,
        to: Self::Reply,
        body: Bytes,
    ) -> impl Future<Output = Result<(), ()>> + Send;
    /// The app answered a message with nothing (`204`). A WebSocket sends nothing; a WebTransport stream is finished
    /// with no body. An error means the connection is gone.
    fn nothing(&mut self, to: Self::Reply) -> impl Future<Output = Result<(), ()>> + Send;
    /// Keeps the connection alive; an error means it is gone.
    fn ping(&mut self) -> impl Future<Output = Result<(), ()>> + Send;
    /// Closes the connection with `code`.
    fn close(&mut self, code: u16) -> impl Future<Output = ()> + Send;
}

/// The close code of an idle connection: Going Away.
const IDLE_CLOSE: u16 = 1001;

/// The relay loop (Template Method): reads a message only while fewer than `max_in_flight` are being relayed (no
/// queue), relays each to the app, answers as the app says, pings, closes an idle connection, and on the drain stops
/// reading, lets the relays in flight answer, then closes with `1012`.
pub async fn relay<S: LiveSession>(
    mut session: S,
    endpoint: Arc<dyn LiveEndpoint>,
    call: PhpCall,
    request: LiveRequest,
    settings: LiveSettings,
    drain: LiveDrain,
) {
    let call = Arc::new(call);
    let request = Arc::new(request);
    let mut in_flight = FuturesUnordered::new();
    let mut ping =
        tokio::time::interval_at(tokio::time::Instant::now() + settings.ping, settings.ping);
    let idle = tokio::time::sleep(settings.idle);
    tokio::pin!(idle);
    let closing = drain.closing();
    tokio::pin!(closing);
    let mut draining = false;
    loop {
        if draining && in_flight.is_empty() {
            session.close(close::RESTART).await;
            return;
        }
        tokio::select! {
            biased;
            () = &mut closing, if !draining => draining = true,
            Some((answer, to)) = in_flight.next(), if !in_flight.is_empty() => {
                idle.as_mut().reset(tokio::time::Instant::now() + settings.idle);
                match answer {
                    FrameAnswer::Reply(body) => {
                        if session.answer(to, body).await.is_err() {
                            return;
                        }
                    }
                    FrameAnswer::Nothing => {
                        if session.nothing(to).await.is_err() {
                            return;
                        }
                    }
                    FrameAnswer::Close(code) => {
                        session.close(code).await;
                        return;
                    }
                }
            }
            inbound = session.next(), if !draining && in_flight.len() < settings.max_in_flight => {
                idle.as_mut().reset(tokio::time::Instant::now() + settings.idle);
                match inbound {
                    Inbound::Message(body, to) => {
                        let (endpoint, call, request) = (endpoint.clone(), call.clone(), request.clone());
                        in_flight.push(async move { (endpoint.frame(&call, &request, body).await, to) });
                    }
                    Inbound::Traffic => {}
                    Inbound::Refuse(code) => {
                        session.close(code).await;
                        return;
                    }
                    Inbound::Gone => return,
                }
            }
            _ = ping.tick() => {
                if session.ping().await.is_err() {
                    return;
                }
            }
            () = &mut idle, if in_flight.is_empty() => {
                session.close(IDLE_CLOSE).await;
                return;
            }
        }
    }
}

/// How long a closing WebSocket waits for the client's close frame, reading and dropping what it still sends.
const CLOSE_WAIT: Duration = Duration::from_secs(2);

/// How long one send (an answer, a ping, a close frame) may wait for the client to read. A peer that keeps the
/// connection open but stops reading would otherwise block the relay loop: no ping, idle close or drain.
pub(crate) const SEND_TIMEOUT: Duration = Duration::from_secs(5);

/// A WebSocket over an upgraded HTTP/1.1 connection or HTTP/2 stream.
pub struct WsSession<T> {
    ws: WebSocketStream<T>,
}

impl<T: AsyncRead + AsyncWrite + Unpin + Send> WsSession<T> {
    /// A server-side WebSocket over `io`, with the message limits of docs/live-mounts.md.
    pub async fn new(io: T) -> WsSession<T> {
        let config = WebSocketConfig::default()
            .max_message_size(Some(MAX_MESSAGE))
            .max_frame_size(Some(MAX_MESSAGE));
        WsSession {
            ws: WebSocketStream::from_raw_socket(io, Role::Server, Some(config)).await,
        }
    }
}

impl<T: AsyncRead + AsyncWrite + Unpin + Send> WsSession<T> {
    /// Sends `message`; an error means the connection is gone, or the client stopped reading.
    async fn send(&mut self, message: Message) -> Result<(), ()> {
        match tokio::time::timeout(SEND_TIMEOUT, self.ws.send(message)).await {
            Ok(Ok(())) => Ok(()),
            Ok(Err(_)) => Err(()),
            Err(_) => {
                tracing::debug!(event = "live_send_timed_out", "the client stopped reading");
                Err(())
            }
        }
    }
}

impl<T: AsyncRead + AsyncWrite + Unpin + Send> LiveSession for WsSession<T> {
    type Reply = ();

    async fn next(&mut self) -> Inbound<()> {
        match self.ws.next().await {
            None => Inbound::Gone,
            Some(Ok(Message::Text(text))) => Inbound::Message(Bytes::from(text), ()),
            Some(Ok(Message::Binary(_))) => Inbound::Refuse(close::UNSUPPORTED),
            Some(Ok(Message::Ping(_) | Message::Pong(_) | Message::Frame(_))) => Inbound::Traffic,
            Some(Ok(Message::Close(_))) => {
                // The close reply is queued; send it.
                let _ = tokio::time::timeout(SEND_TIMEOUT, self.ws.flush()).await;
                Inbound::Gone
            }
            Some(Err(tungstenite::Error::Capacity(_))) => Inbound::Refuse(close::TOO_BIG),
            Some(Err(tungstenite::Error::Utf8(_))) => Inbound::Refuse(CloseCode::Invalid.into()),
            Some(Err(tungstenite::Error::Protocol(_))) => {
                Inbound::Refuse(CloseCode::Protocol.into())
            }
            Some(Err(_)) => Inbound::Gone,
        }
    }

    async fn answer(&mut self, (): (), body: Bytes) -> Result<(), ()> {
        let Ok(text) = Utf8Bytes::try_from(body) else {
            self.close(close::INTERNAL).await;
            return Err(());
        };
        self.send(Message::Text(text)).await
    }

    async fn nothing(&mut self, (): ()) -> Result<(), ()> {
        Ok(())
    }

    async fn ping(&mut self) -> Result<(), ()> {
        self.send(Message::Ping(Bytes::new())).await
    }

    async fn close(&mut self, code: u16) {
        let frame = CloseFrame {
            code: CloseCode::from(code),
            reason: Utf8Bytes::from_static(""),
        };
        if self.send(Message::Close(Some(frame))).await.is_err() {
            return;
        }
        // Wait for the client's close frame. A read the server refused (a message too big) leaves the rest of it
        // unread, and closing with unread bytes resets the connection, losing the close frame: read them and drop
        // them, until the client closes or the wait ends.
        let _ = tokio::time::timeout(CLOSE_WAIT, async {
            let mut answered = false;
            loop {
                match self.ws.next().await {
                    Some(Ok(Message::Close(_))) => answered = true,
                    Some(Ok(_)) => {}
                    None | Some(Err(_)) => break,
                }
            }
            if answered {
                return;
            }
            let mut sink = [0u8; 8192];
            while let Ok(read) = self.ws.get_mut().read(&mut sink).await {
                if read == 0 {
                    break;
                }
            }
        })
        .await;
    }
}

/// The gate's answer to a WebSocket upgrade on a live app: checks the request, asks the app, and when it accepts,
/// answers the upgrade (`101`, or `200` to an HTTP/2 extended CONNECT) and runs the connection on its own task,
/// registered with the transport connection so a graceful stop waits for it.
pub(crate) async fn websocket(
    endpoint: Arc<dyn LiveEndpoint>,
    call: PhpCall,
    req: &mut Request,
    res: &mut Response,
    settings: LiveSettings,
    drain: LiveDrain,
) {
    let h2 = req.method() == Method::CONNECT;
    let version_13 = req
        .headers()
        .get(header::SEC_WEBSOCKET_VERSION)
        .is_some_and(|value| value == "13");
    let key = req.headers().get(header::SEC_WEBSOCKET_KEY).cloned();
    if !version_13 || (!h2 && key.is_none()) {
        let mut answer = text(StatusCode::BAD_REQUEST, "bad websocket handshake");
        answer.headers_mut().insert(
            header::SEC_WEBSOCKET_VERSION,
            HeaderValue::from_static("13"),
        );
        return crate::service::write(res, answer);
    }
    // A draining generation would close the connection with `1012` at once: refuse it before the app's handshake.
    if drain.is_closing() {
        let mut answer = text(StatusCode::SERVICE_UNAVAILABLE, "try again shortly");
        answer
            .headers_mut()
            .insert(header::RETRY_AFTER, HeaderValue::from_static("1"));
        return crate::service::write(res, answer);
    }
    if req.extensions().get::<OnUpgrade>().is_none() {
        tracing::warn!(
            event = "live_upgrade_unavailable",
            "the connection cannot be upgraded"
        );
        return crate::service::write(
            res,
            text(StatusCode::INTERNAL_SERVER_ERROR, "upgrade unavailable"),
        );
    }
    let offered = offered_protocols(req.headers());
    let app_offered: Vec<String> = app_protocols(offered.iter().map(String::as_str))
        .into_iter()
        .map(str::to_string)
        .collect();
    let request = LiveRequest {
        kind: LiveKind::WebSocket,
        uri: req.uri().clone(),
        version: req.version(),
        headers: relay_headers(req.headers(), LiveKind::WebSocket, &offered),
        local_port: req.local_addr().clone().into_std().map(|addr| addr.port()),
    };
    let (protocol, headers) = match endpoint.handshake(&call, &request, &app_offered).await {
        Handshake::Refused(answer) => return crate::service::write(res, answer),
        Handshake::Accepted { protocol, headers } => (protocol, headers),
    };
    let Ok(protocol) = HeaderValue::from_str(&protocol) else {
        return crate::service::write(res, text(StatusCode::BAD_GATEWAY, "bad gateway"));
    };
    let on_upgrade = req
        .extensions_mut()
        .remove::<OnUpgrade>()
        .expect("checked above");
    for (name, value) in &headers {
        res.headers_mut().append(name.clone(), value.clone());
    }
    res.headers_mut()
        .insert(header::SEC_WEBSOCKET_PROTOCOL, protocol);
    if h2 {
        res.status_code(StatusCode::OK);
    } else {
        let accept = tungstenite::handshake::derive_accept_key(
            key.as_ref().expect("checked above").as_bytes(),
        );
        res.status_code(StatusCode::SWITCHING_PROTOCOLS);
        res.headers_mut()
            .insert(header::CONNECTION, HeaderValue::from_static("upgrade"));
        res.headers_mut()
            .insert(header::UPGRADE, HeaderValue::from_static("websocket"));
        res.headers_mut().insert(
            header::SEC_WEBSOCKET_ACCEPT,
            HeaderValue::from_str(&accept).expect("base64"),
        );
    }
    let session = async move {
        match on_upgrade.await {
            Ok(upgraded) => {
                let session = WsSession::new(hyper_util::rt::TokioIo::new(upgraded)).await;
                relay(session, endpoint, call, request, settings, drain).await;
            }
            Err(err) => tracing::debug!(event = "live_upgrade_failed", error = %err),
        }
    };
    match req.extensions().get::<ConnCtrl>() {
        Some(ctrl) => {
            ctrl.relax_timeouts();
            ctrl.spawn_upgrade(session);
        }
        None => {
            tokio::spawn(session);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn headers(pairs: &[(&str, &str)]) -> HeaderMap {
        let mut map = HeaderMap::new();
        for (name, value) in pairs {
            map.append(
                HeaderName::from_bytes(name.as_bytes()).unwrap(),
                HeaderValue::from_str(value).unwrap(),
            );
        }
        map
    }

    fn strings(values: &[&str]) -> Vec<String> {
        values.iter().map(|value| value.to_string()).collect()
    }

    #[test]
    fn relay_headers_drop_hop_by_hop_transport_and_live_headers() {
        let client = headers(&[
            ("host", "example.com"),
            ("cookie", "a=1"),
            ("origin", "https://example.com"),
            ("connection", "Upgrade, X-Private"),
            ("x-private", "hop"),
            ("upgrade", "websocket"),
            ("keep-alive", "timeout=5"),
            ("sec-websocket-key", "dGhlIHNhbXBsZSBub25jZQ=="),
            ("sec-websocket-version", "13"),
            ("sec-websocket-protocol", "ss-jsonrpc.v1"),
            ("wt-available-protocols", "\"ss-jsonrpc.v1\""),
            ("x-ss-live", "forged"),
            ("x-ss-live-accept", "forged"),
            ("x-ss-live-protocols", "forged"),
            ("content-length", "5"),
        ]);
        let relayed = relay_headers(&client, LiveKind::WebSocket, &strings(&["ss-jsonrpc.v1"]));
        let mut names: Vec<&str> = relayed.keys().map(HeaderName::as_str).collect();
        names.sort_unstable();
        assert_eq!(
            names,
            [
                "cookie",
                "host",
                "origin",
                "x-ss-live",
                "x-ss-live-protocols"
            ]
        );
        assert_eq!(relayed["x-ss-live"], "websocket");
        assert_eq!(relayed["x-ss-live-protocols"], "ss-jsonrpc.v1");
        assert!(relayed.get("authorization").is_none());
    }

    #[test]
    fn the_bearer_protocol_becomes_authorization_and_nothing_else() {
        let client = headers(&[
            ("authorization", "Basic c2VjcmV0"),
            (
                "sec-websocket-protocol",
                "ss-jsonrpc.v1, bearer.abc.def.ghi",
            ),
        ]);
        let offered = offered_protocols(&client);
        assert_eq!(offered, ["ss-jsonrpc.v1", "bearer.abc.def.ghi"]);
        let relayed = relay_headers(&client, LiveKind::WebTransport, &offered);
        assert_eq!(relayed["authorization"], "Bearer abc.def.ghi");
        assert!(relayed["authorization"].is_sensitive());
        assert_eq!(relayed.get_all("authorization").iter().count(), 1);
        assert_eq!(relayed["x-ss-live"], "webtransport");
        assert_eq!(relayed["x-ss-live-protocols"], "ss-jsonrpc.v1");
        let shown = format!("{relayed:?}");
        assert!(!shown.contains("abc.def.ghi"), "{shown}");
    }

    #[test]
    fn a_client_authorization_stays_without_a_bearer_protocol() {
        let client = headers(&[("authorization", "Basic c2VjcmV0")]);
        let relayed = relay_headers(&client, LiveKind::WebSocket, &[]);
        assert_eq!(relayed["authorization"], "Basic c2VjcmV0");
        assert_eq!(relayed["x-ss-live-protocols"], "");
    }

    fn answer(status: u16, pairs: &[(&str, &str)], body: &'static str) -> http::Response<Bytes> {
        let mut response = http::Response::new(Bytes::from_static(body.as_bytes()));
        *response.status_mut() = StatusCode::from_u16(status).unwrap();
        *response.headers_mut() = headers(pairs);
        response
    }

    #[test]
    fn only_a_200_naming_an_offered_protocol_upgrades() {
        let offered = strings(&["ss-jsonrpc.v1"]);
        match handshake_answer(
            answer(
                200,
                &[
                    ("x-ss-live-accept", "ss-jsonrpc.v1"),
                    ("set-cookie", "a=1"),
                    ("content-type", "text/html"),
                    ("connection", "close"),
                ],
                "",
            ),
            &offered,
        ) {
            Handshake::Accepted { protocol, headers } => {
                assert_eq!(protocol, "ss-jsonrpc.v1");
                let names: Vec<&str> = headers.keys().map(HeaderName::as_str).collect();
                assert_eq!(names, ["set-cookie"]);
            }
            Handshake::Refused(_) => panic!("accepted"),
        }
        for refused in [
            answer(200, &[("x-ss-live-accept", "other")], ""),
            answer(200, &[("x-ss-live-accept", "bearer.abc")], ""),
            answer(200, &[], "plain page"),
            answer(
                401,
                &[("x-ss-live-accept", "ss-jsonrpc.v1")],
                "{\"code\":\"denied\"}",
            ),
        ] {
            let status = refused.status();
            match handshake_answer(refused, &offered) {
                Handshake::Refused(response) => {
                    assert_eq!(response.status(), status);
                    assert!(response.headers().get("x-ss-live-accept").is_none());
                }
                Handshake::Accepted { .. } => panic!("refused"),
            }
        }
    }

    #[test]
    fn answers_map_to_close_codes() {
        let body = Bytes::from_static(b"{}");
        assert!(
            matches!(frame_answer(StatusCode::OK, body.clone()), FrameAnswer::Reply(b) if b == body)
        );
        assert!(matches!(
            frame_answer(StatusCode::NO_CONTENT, Bytes::new()),
            FrameAnswer::Nothing
        ));
        for (status, code) in [
            (StatusCode::UNAUTHORIZED, close::UNAUTHORIZED),
            (StatusCode::FORBIDDEN, close::FORBIDDEN),
            (StatusCode::INTERNAL_SERVER_ERROR, close::INTERNAL),
            (StatusCode::BAD_GATEWAY, close::INTERNAL),
            (StatusCode::GATEWAY_TIMEOUT, close::INTERNAL),
            (StatusCode::NOT_FOUND, close::INTERNAL),
            (StatusCode::CREATED, close::INTERNAL),
        ] {
            assert!(
                matches!(frame_answer(status, body.clone()), FrameAnswer::Close(c) if c == code),
                "{status}"
            );
        }
        let too_big = Bytes::from(vec![b'a'; MAX_MESSAGE + 1]);
        assert!(matches!(
            frame_answer(StatusCode::OK, too_big),
            FrameAnswer::Close(close::TOO_BIG)
        ));
        let largest = Bytes::from(vec![b'a'; MAX_MESSAGE]);
        assert!(matches!(
            frame_answer(StatusCode::OK, largest),
            FrameAnswer::Reply(_)
        ));
        assert!(matches!(
            frame_answer(StatusCode::OK, Bytes::from_static(b"\xff")),
            FrameAnswer::Close(close::INTERNAL)
        ));
    }

    #[test]
    fn the_manifest_credential_prefix_is_the_contract_bearer_prefix() {
        assert_eq!(
            speedyspec_server_domain::LiveSection::CREDENTIAL_PREFIX,
            speedyspec_runtime_contract::live::BEARER_PREFIX
        );
    }

    /// An app that answers every message with `size` bytes.
    #[derive(Debug)]
    struct Replies(usize);

    #[async_trait]
    impl LiveEndpoint for Replies {
        async fn handshake(&self, _: &PhpCall, _: &LiveRequest, _: &[String]) -> Handshake {
            Handshake::Refused(text(StatusCode::FORBIDDEN, "forbidden"))
        }

        async fn frame(&self, _: &PhpCall, _: &LiveRequest, _: Bytes) -> FrameAnswer {
            FrameAnswer::Reply(Bytes::from(vec![b'a'; self.0]))
        }
    }

    #[tokio::test(start_paused = true)]
    async fn a_peer_that_stops_reading_cannot_stall_the_relay() {
        let (server, client) = tokio::io::duplex(1024);
        let session = WsSession::new(server).await;
        let mut client = WebSocketStream::from_raw_socket(client, Role::Client, None).await;
        let call = PhpCall {
            mount_prefix: "/".to_string(),
            rel_path: String::new(),
            origin: crate::forwarded::origin(
                std::net::Ipv4Addr::LOCALHOST.into(),
                &HeaderMap::new(),
                false,
                &[],
                crate::ForwardedHeaders::XForwarded,
            ),
        };
        let request = LiveRequest {
            kind: LiveKind::WebSocket,
            uri: http::Uri::from_static("/"),
            version: http::Version::HTTP_11,
            headers: HeaderMap::new(),
            local_port: None,
        };
        let drain = LiveDrain::default();
        let relay = tokio::spawn(relay(
            session,
            Arc::new(Replies(256 * 1024)),
            call,
            request,
            LiveSettings::default(),
            drain.clone(),
        ));
        client.send(Message::text("x")).await.unwrap();
        // The client never reads: the reply fills the connection's buffers and its send blocks.
        tokio::time::sleep(Duration::from_secs(1)).await;
        drain.close_all();
        tokio::time::timeout(Duration::from_secs(60), relay)
            .await
            .expect("a stalled send ends the connection")
            .unwrap();
        drop(client);
    }
}

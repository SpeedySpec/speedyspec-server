//! WebTransport live connections (docs/live-mounts.md, decisions 2–6): [`WtSession`], the second [`LiveSession`]
//! Strategy, over an HTTP/3 extended CONNECT with `:protocol webtransport` (draft-ietf-webtrans-http3-02, the version
//! h3 0.0.8, salvo and browsers speak).
//!
//! salvo hands a WebTransport CONNECT to the gate with the HTTP/3 connection and the CONNECT stream in the request's
//! extensions, and takes the connection back when the handler returns; the session runs inside the handler.
//! salvo-http3's own `WebTransportSession::accept` answers the CONNECT itself, with no headers of the app's or a
//! `WT-Protocol`, and cannot close a session with a code, so this module accepts the session itself, over the same
//! h3 connection (an Adapter over h3's third-party-backend interface, which salvo-http3 also uses).

use std::borrow::Cow;
use std::sync::{Arc, Mutex};
use std::task::{Context, Poll};
use std::time::Duration;

use bytes::{Buf, BufMut, Bytes, BytesMut};
use h3::ConnectionState;
use h3::frame::FrameStream;
use h3::proto::frame::Frame;
use h3::quic::{RecvStream, SendStream, SendStreamUnframed};
use h3::stream::BufRecvStream;
use h3::webtransport::SessionId;
use http::{HeaderMap, HeaderName, HeaderValue, StatusCode, header};
use salvo::proto::quinn;
use salvo::{ConnCtrl, Request, Response};
use speedyspec_runtime_contract::live::{MAX_MESSAGE, app_protocols, close};

use crate::handlers::{Handshake, LiveEndpoint, LiveKind, LiveRequest, PhpCall, text};
use crate::live_session::{
    Inbound, LiveDrain, LiveSession, LiveSettings, QuicSessionGuard, SEND_TIMEOUT, relay,
    relay_headers,
};

/// The HTTP/3 connection salvo puts in a WebTransport CONNECT's extensions, and takes back.
type Conn = h3::server::Connection<h3_quinn::Connection, Bytes>;
/// The CONNECT stream: its answer opens the session, and its body carries the session's capsules.
type ConnectStream = h3::server::RequestStream<h3_quinn::BidiStream<Bytes>, Bytes>;
/// One of the session's bidirectional streams, after its WebTransport header.
type Stream = BufRecvStream<h3_quinn::BidiStream<Bytes>, Bytes>;

/// Where the client offers its protocols (structured-field strings).
const AVAILABLE_PROTOCOLS: &str = "wt-available-protocols";
/// Where the server names the one it selected (a structured-field string).
const PROTOCOL: &str = "wt-protocol";
/// CLOSE_WEBTRANSPORT_SESSION (draft-ietf-webtrans-http3-02, section 5): an application code, then a message.
const CLOSE_SESSION: u64 = 0x2843;
/// WEBTRANSPORT_SESSION_GONE: the stream reset of a stream whose session has ended.
const SESSION_GONE: u64 = 0x170d_7b68;
/// H3_REQUEST_REJECTED: an HTTP/3 request sent on the session's connection while the session runs.
const REQUEST_REJECTED: u64 = 0x10b;
/// How long the CONNECT waits for the client's SETTINGS, which say whether it speaks WebTransport.
const SETTINGS_WAIT: Duration = Duration::from_secs(5);
/// How long a closing session waits for the client to finish its side of the CONNECT stream.
const CLOSE_WAIT: Duration = Duration::from_secs(2);
/// Capsules the client may leave unread on the CONNECT stream (it sends none the server acts on but a close).
const CAPSULE_LIMIT: usize = 64 * 1024;

/// The protocols a WebTransport client offered (`WT-Available-Protocols`, a structured-field list of strings),
/// credentials included, in order. A field that does not parse offers nothing (RFC 8941, section 4.2); an item that
/// is not a string is skipped.
pub fn offered_protocols(headers: &HeaderMap) -> Vec<String> {
    headers
        .get_all(AVAILABLE_PROTOCOLS)
        .iter()
        .filter_map(|value| value.to_str().ok())
        .filter_map(sf_strings)
        .flatten()
        .collect()
}

/// The strings of a structured-field list, parameters ignored; `None` when it does not parse.
fn sf_strings(value: &str) -> Option<Vec<String>> {
    let bytes = value.as_bytes();
    let mut at = 0;
    let mut strings = Vec::new();
    let skip_ows = |at: &mut usize| {
        while *at < bytes.len() && matches!(bytes[*at], b' ' | b'\t') {
            *at += 1;
        }
    };
    skip_ows(&mut at);
    while at < bytes.len() {
        match bare_item(bytes, &mut at)? {
            Item::String(string) => strings.push(string),
            Item::Other => {}
        }
        while bytes.get(at) == Some(&b';') {
            at += 1;
            while at < bytes.len() && bytes[at] == b' ' {
                at += 1;
            }
            token(bytes, &mut at)?;
            if bytes.get(at) == Some(&b'=') {
                at += 1;
                bare_item(bytes, &mut at)?;
            }
        }
        skip_ows(&mut at);
        match bytes.get(at) {
            None => break,
            Some(b',') => {
                at += 1;
                skip_ows(&mut at);
                if at == bytes.len() {
                    return None;
                }
            }
            Some(_) => return None,
        }
    }
    Some(strings)
}

enum Item {
    String(String),
    Other,
}

/// A string, or any other bare item (a token, a number, a boolean) as [`Item::Other`].
fn bare_item(bytes: &[u8], at: &mut usize) -> Option<Item> {
    match bytes.get(*at)? {
        b'"' => {
            *at += 1;
            let mut string = String::new();
            loop {
                match *bytes.get(*at)? {
                    b'"' => {
                        *at += 1;
                        return Some(Item::String(string));
                    }
                    b'\\' => {
                        let escaped = *bytes.get(*at + 1)?;
                        if !matches!(escaped, b'"' | b'\\') {
                            return None;
                        }
                        string.push(char::from(escaped));
                        *at += 2;
                    }
                    byte @ 0x20..=0x7e => {
                        string.push(char::from(byte));
                        *at += 1;
                    }
                    _ => return None,
                }
            }
        }
        b'?' => {
            *at += 1;
            matches!(bytes.get(*at)?, b'0' | b'1').then(|| {
                *at += 1;
                Item::Other
            })
        }
        b'-' | b'0'..=b'9' => {
            *at += 1;
            while bytes
                .get(*at)
                .is_some_and(|byte| byte.is_ascii_digit() || *byte == b'.')
            {
                *at += 1;
            }
            Some(Item::Other)
        }
        _ => token(bytes, at).map(|()| Item::Other),
    }
}

/// A token or a key: a letter or `*` first, then token characters.
fn token(bytes: &[u8], at: &mut usize) -> Option<()> {
    let first = *bytes.get(*at)?;
    if !(first.is_ascii_alphabetic() || first == b'*') {
        return None;
    }
    *at += 1;
    while bytes
        .get(*at)
        .is_some_and(|byte| byte.is_ascii_alphanumeric() || b"!#$%&'*+-.^_`|~:/".contains(byte))
    {
        *at += 1;
    }
    Some(())
}

/// `value` as a structured-field string.
fn sf_string(value: &str) -> Option<HeaderValue> {
    let mut quoted = String::with_capacity(value.len() + 2);
    quoted.push('"');
    for character in value.chars() {
        if !(' '..='~').contains(&character) {
            return None;
        }
        if matches!(character, '"' | '\\') {
            quoted.push('\\');
        }
        quoted.push(character);
    }
    quoted.push('"');
    HeaderValue::from_str(&quoted).ok()
}

/// A QUIC variable-length integer (RFC 9000, section 16).
fn put_varint(buf: &mut BytesMut, value: u64) {
    match value {
        0..=0x3f => buf.put_u8(value as u8),
        0x40..=0x3fff => buf.put_u16(0x4000 | value as u16),
        0x4000..=0x3fff_ffff => buf.put_u32(0x8000_0000 | value as u32),
        _ => buf.put_u64(0xc000_0000_0000_0000 | value),
    }
}

/// Reads a QUIC variable-length integer from the front of `data`, or `None` when it is not all there.
fn take_varint(data: &mut &[u8]) -> Option<u64> {
    let first = *data.first()?;
    let length = 1usize << (first >> 6);
    if data.len() < length {
        return None;
    }
    let value = data[1..length]
        .iter()
        .fold(u64::from(first & 0x3f), |value, byte| {
            (value << 8) | u64::from(*byte)
        });
    *data = &data[length..];
    Some(value)
}

/// The CLOSE_WEBTRANSPORT_SESSION capsule with `code` and no message.
fn close_capsule(code: u32) -> Bytes {
    let mut capsule = BytesMut::new();
    put_varint(&mut capsule, CLOSE_SESSION);
    put_varint(&mut capsule, 4);
    capsule.put_u32(code);
    capsule.freeze()
}

/// Consumes the whole capsules at the front of `data`; whether one of them closes the session.
fn closes_session(data: &mut BytesMut) -> bool {
    let mut rest: &[u8] = data;
    let mut consumed = 0;
    let mut closes = false;
    loop {
        let mut cursor = rest;
        let (Some(kind), Some(length)) = (take_varint(&mut cursor), take_varint(&mut cursor))
        else {
            break;
        };
        let Ok(length) = usize::try_from(length) else {
            break;
        };
        if cursor.len() < length {
            break;
        }
        closes |= kind == CLOSE_SESSION;
        cursor = &cursor[length..];
        consumed += rest.len() - cursor.len();
        rest = cursor;
    }
    data.advance(consumed);
    closes
}

/// Where one message's answer goes: its stream, reset with WEBTRANSPORT_SESSION_GONE if it is dropped unanswered (the
/// session closed first), so the client never reads a missing answer as an empty one.
pub struct WtReply(Option<Stream>);

impl Drop for WtReply {
    fn drop(&mut self) {
        if let Some(stream) = &mut self.0 {
            stream.reset(SESSION_GONE);
        }
    }
}

/// What the session is reading.
enum Reading {
    /// Waiting for the client to open a stream.
    Idle,
    /// A stream whose first frame is not read yet: a WebTransport stream header, or an HTTP/3 request.
    Header(FrameStream<h3_quinn::BidiStream<Bytes>, Bytes>),
    /// A message, until its stream ends.
    Body(Stream, BytesMut),
}

/// A WebTransport session: each bidirectional stream the client opens is one message, read to its end; the answer
/// is written on the same stream, which is then finished. One stream is read at a time, and only while the relay
/// loop has a free slot, so at most `max_in_flight` messages are read or relayed at once. Datagrams and
/// unidirectional streams are not used: the latter are dropped as they arrive.
///
/// WebTransport has no ping of its own (QUIC keeps the connection alive): any packet from the client during a ping
/// period counts as traffic, so the idle close reaches only a client the server has stopped hearing from.
pub struct WtSession {
    conn: Arc<Mutex<Conn>>,
    connect: ConnectStream,
    session_id: SessionId,
    reading: Reading,
    capsules: BytesMut,
    quic: Option<quinn::Connection>,
    heard: u64,
    liveness: tokio::time::Interval,
    _open: QuicSessionGuard,
}

impl WtSession {
    fn new(
        conn: Arc<Mutex<Conn>>,
        connect: ConnectStream,
        quic: Option<quinn::Connection>,
        settings: LiveSettings,
        drain: &LiveDrain,
    ) -> WtSession {
        let session_id = SessionId::from(connect.send_id());
        let heard = quic
            .as_ref()
            .map_or(0, |quic| quic.stats().udp_rx.datagrams);
        WtSession {
            conn,
            connect,
            session_id,
            reading: Reading::Idle,
            capsules: BytesMut::new(),
            quic,
            heard,
            liveness: tokio::time::interval_at(
                tokio::time::Instant::now() + settings.ping,
                settings.ping,
            ),
            _open: drain.quic_session(),
        }
    }

    /// The state machine behind [`LiveSession::next`]: everything it waits on lives in `self`, so the future may be
    /// dropped at any await without losing a stream or a byte.
    fn poll_inbound(&mut self, cx: &mut Context<'_>) -> Poll<Inbound<WtReply>> {
        loop {
            // The CONNECT stream carries the client's capsules, and its end ends the session.
            match self.connect.poll_recv_data(cx) {
                Poll::Ready(Ok(Some(mut data))) => {
                    self.capsules.put(data.copy_to_bytes(data.remaining()));
                    if closes_session(&mut self.capsules) {
                        return Poll::Ready(Inbound::Gone);
                    }
                    if self.capsules.len() > CAPSULE_LIMIT {
                        return Poll::Ready(Inbound::Refuse(close::TOO_BIG));
                    }
                    continue;
                }
                Poll::Ready(Ok(None) | Err(_)) => return Poll::Ready(Inbound::Gone),
                Poll::Pending => {}
            }
            if self.liveness.poll_tick(cx).is_ready()
                && let Some(quic) = &self.quic
            {
                let datagrams = quic.stats().udp_rx.datagrams;
                if datagrams != self.heard {
                    self.heard = datagrams;
                    return Poll::Ready(Inbound::Traffic);
                }
            }
            match &mut self.reading {
                Reading::Idle => {
                    let mut conn = self.conn.lock().expect("the session's connection");
                    let accepted = conn.poll_accept_request_stream(cx);
                    // Unidirectional streams are not used.
                    conn.inner.accepted_streams_mut().wt_uni_streams.clear();
                    drop(conn);
                    match accepted {
                        Poll::Ready(Ok(Some(stream))) => {
                            self.reading =
                                Reading::Header(FrameStream::new(BufRecvStream::new(stream)));
                        }
                        Poll::Ready(Ok(None) | Err(_)) => return Poll::Ready(Inbound::Gone),
                        Poll::Pending => return Poll::Pending,
                    }
                }
                Reading::Header(frames) => match frames.poll_next(cx) {
                    Poll::Ready(Ok(Some(Frame::WebTransportStream(id))))
                        if id == self.session_id =>
                    {
                        let Reading::Header(frames) =
                            std::mem::replace(&mut self.reading, Reading::Idle)
                        else {
                            unreachable!("reading a header");
                        };
                        self.reading = Reading::Body(frames.into_inner(), BytesMut::new());
                    }
                    Poll::Ready(Ok(Some(_))) => {
                        // An HTTP/3 request, or a stream of another session: salvo serves nothing else on this
                        // connection while the session runs, so the client must send it on another.
                        frames.stream.stop_sending(REQUEST_REJECTED);
                        frames.stream.reset(REQUEST_REJECTED);
                        self.reading = Reading::Idle;
                    }
                    // The stream ended or broke before its header: nothing to answer.
                    Poll::Ready(Ok(None) | Err(_)) => self.reading = Reading::Idle,
                    Poll::Pending => return Poll::Pending,
                },
                Reading::Body(stream, body) => match stream.poll_data(cx) {
                    Poll::Ready(Ok(Some(mut chunk))) => {
                        if body.len() + chunk.remaining() > MAX_MESSAGE {
                            return Poll::Ready(Inbound::Refuse(close::TOO_BIG));
                        }
                        body.put(chunk.copy_to_bytes(chunk.remaining()));
                    }
                    Poll::Ready(Ok(None)) => {
                        let Reading::Body(stream, body) =
                            std::mem::replace(&mut self.reading, Reading::Idle)
                        else {
                            unreachable!("reading a body");
                        };
                        return Poll::Ready(Inbound::Message(body.freeze(), WtReply(Some(stream))));
                    }
                    // The client reset the stream: it wants no answer.
                    Poll::Ready(Err(_)) => self.reading = Reading::Idle,
                    Poll::Pending => return Poll::Pending,
                },
            }
        }
    }

    /// Writes `body` on `stream` and finishes it, within [`SEND_TIMEOUT`]. A stream the client reset or stopped is
    /// its own business (`Ok`); a client that stops reading is dropped (`Err`), as a WebSocket peer is.
    async fn write(stream: &mut Stream, body: Bytes) -> Result<(), ()> {
        let write = async {
            let mut body = body;
            while body.has_remaining() {
                std::future::poll_fn(|cx| stream.poll_send(cx, &mut body)).await?;
            }
            std::future::poll_fn(|cx| stream.poll_finish(cx)).await
        };
        match tokio::time::timeout(SEND_TIMEOUT, write).await {
            Ok(_) => Ok(()),
            Err(_) => {
                tracing::debug!(event = "live_send_timed_out", "the client stopped reading");
                stream.reset(SESSION_GONE);
                Err(())
            }
        }
    }
}

impl LiveSession for WtSession {
    type Reply = WtReply;

    async fn next(&mut self) -> Inbound<WtReply> {
        std::future::poll_fn(|cx| self.poll_inbound(cx)).await
    }

    async fn answer(&mut self, mut to: WtReply, body: Bytes) -> Result<(), ()> {
        let mut stream = to.0.take().expect("an unanswered stream");
        WtSession::write(&mut stream, body).await
    }

    async fn nothing(&mut self, to: WtReply) -> Result<(), ()> {
        self.answer(to, Bytes::new()).await
    }

    async fn ping(&mut self) -> Result<(), ()> {
        Ok(())
    }

    async fn close(&mut self, code: u16) {
        if let Reading::Header(frames) = &mut self.reading {
            frames.stream.stop_sending(SESSION_GONE);
            frames.stream.reset(SESSION_GONE);
        }
        if let Reading::Body(stream, _) = &mut self.reading {
            stream.stop_sending(SESSION_GONE);
            stream.reset(SESSION_GONE);
        }
        self.reading = Reading::Idle;
        let sent = tokio::time::timeout(SEND_TIMEOUT, async {
            self.connect
                .send_data(close_capsule(u32::from(code)))
                .await
                .ok()?;
            self.connect.finish().await.ok()
        })
        .await;
        if !matches!(sent, Ok(Some(()))) {
            return;
        }
        // The client answers by finishing its side of the CONNECT stream. Waiting for it keeps the session (and a
        // draining generation's QUIC endpoint) open until the capsule has arrived.
        let _ = tokio::time::timeout(CLOSE_WAIT, async {
            while let Ok(Some(_)) = self.connect.recv_data().await {}
        })
        .await;
    }
}

/// The salvo extensions of a WebTransport CONNECT: the HTTP/3 connection and the CONNECT stream.
type ConnExtension = Arc<Mutex<Conn>>;
type StreamExtension = Arc<ConnectStream>;

/// Waits (within [`SETTINGS_WAIT`]) for the client's SETTINGS; whether they enable WebTransport and HTTP/3
/// datagrams, as a WebTransport session requires.
async fn client_speaks_webtransport(req: &mut Request) -> bool {
    let Some(conn) = req
        .extensions_mut()
        .get_mut::<ConnExtension>()
        .and_then(Arc::get_mut)
        .and_then(|conn| conn.get_mut().ok())
    else {
        return false;
    };
    let received = std::future::poll_fn(|cx| {
        loop {
            if let Cow::Borrowed(settings) = conn.settings() {
                return Poll::Ready(settings.enable_webtransport() && settings.enable_datagram());
            }
            match conn.inner.poll_control(cx) {
                Poll::Ready(Ok(_)) => {}
                Poll::Ready(Err(_)) => return Poll::Ready(false),
                Poll::Pending => return Poll::Pending,
            }
        }
    });
    tokio::time::timeout(SETTINGS_WAIT, received)
        .await
        .unwrap_or(false)
}

/// The gate's answer to a WebTransport CONNECT on a live app: checks the request, asks the app, and when it accepts,
/// answers `200` with `WT-Protocol` and runs the session until it closes. Any other answer goes to the client as
/// the CONNECT's response, and salvo keeps the connection.
pub(crate) async fn webtransport(
    endpoint: Arc<dyn LiveEndpoint>,
    call: PhpCall,
    req: &mut Request,
    res: &mut Response,
    settings: LiveSettings,
    drain: LiveDrain,
) {
    // A draining generation would close the session with `1012` at once: refuse it before the app's handshake.
    if drain.is_closing() {
        return crate::service::write(res, try_again());
    }
    if req.extensions().get::<StreamExtension>().is_none() {
        tracing::warn!(
            event = "live_upgrade_unavailable",
            "the connection cannot be upgraded"
        );
        return crate::service::write(
            res,
            text(StatusCode::INTERNAL_SERVER_ERROR, "upgrade unavailable"),
        );
    }
    if !client_speaks_webtransport(req).await {
        return crate::service::write(
            res,
            text(StatusCode::BAD_REQUEST, "webtransport is not enabled"),
        );
    }
    let offered = offered_protocols(req.headers());
    let app_offered: Vec<String> = app_protocols(offered.iter().map(String::as_str))
        .into_iter()
        .map(str::to_string)
        .collect();
    let request = LiveRequest {
        kind: LiveKind::WebTransport,
        uri: req.uri().clone(),
        version: req.version(),
        headers: relay_headers(req.headers(), LiveKind::WebTransport, &offered),
        local_port: req.local_addr().clone().into_std().map(|addr| addr.port()),
    };
    let (protocol, headers) = match endpoint.handshake(&call, &request, &app_offered).await {
        Handshake::Refused(answer) => return crate::service::write(res, answer),
        Handshake::Accepted { protocol, headers } => (protocol, headers),
    };
    let Some(protocol) = sf_string(&protocol) else {
        return crate::service::write(res, text(StatusCode::BAD_GATEWAY, "bad gateway"));
    };
    // The drain may have begun while the app answered the handshake. Its grace wait has then already counted the
    // sessions, so a session opened now would be cut when UDP is released: refuse it as before the handshake.
    if drain.is_closing() {
        return crate::service::write(res, try_again());
    }
    let mut answer = http::Response::new(());
    for (name, value) in &headers {
        answer.headers_mut().append(name.clone(), value.clone());
    }
    answer
        .headers_mut()
        .insert(HeaderName::from_static(PROTOCOL), protocol);
    // The one header Chrome checks before it opens the session.
    answer.headers_mut().insert(
        HeaderName::from_static("sec-webtransport-http3-draft"),
        HeaderValue::from_static("draft02"),
    );

    // From here salvo answers nothing on the CONNECT stream: it gets its connection back, and no stream.
    let Some(mut connect) = req
        .extensions_mut()
        .remove::<StreamExtension>()
        .and_then(Arc::into_inner)
    else {
        return crate::service::write(
            res,
            text(StatusCode::INTERNAL_SERVER_ERROR, "upgrade unavailable"),
        );
    };
    let Some(conn) = req.extensions_mut().remove::<ConnExtension>() else {
        return;
    };
    res.status_code(StatusCode::OK);
    let sent = tokio::time::timeout(SEND_TIMEOUT, connect.send_response(answer)).await;
    if matches!(sent, Ok(Ok(()))) {
        if let Some(ctrl) = req.extensions().get::<ConnCtrl>() {
            ctrl.relax_timeouts();
        }
        let session = WtSession::new(
            conn.clone(),
            connect,
            req.quinn_connection(),
            settings,
            &drain,
        );
        relay(session, endpoint, call, request, settings, drain).await;
    }
    req.extensions_mut().insert(conn);
}

/// The `503` a draining server answers to a new session, asking the client to retry in a second.
fn try_again() -> http::Response<Bytes> {
    let mut answer = text(StatusCode::SERVICE_UNAVAILABLE, "try again shortly");
    answer
        .headers_mut()
        .insert(header::RETRY_AFTER, HeaderValue::from_static("1"));
    answer
}

#[cfg(test)]
mod tests {
    use super::*;

    fn offered(values: &[&str]) -> Vec<String> {
        let mut headers = HeaderMap::new();
        for value in values {
            headers.append(AVAILABLE_PROTOCOLS, HeaderValue::from_str(value).unwrap());
        }
        offered_protocols(&headers)
    }

    #[test]
    fn available_protocols_are_structured_field_strings() {
        assert_eq!(offered(&[r#""ss-jsonrpc.v1""#]), ["ss-jsonrpc.v1"]);
        assert_eq!(
            offered(&[r#""ss-jsonrpc.v1", "bearer.abc.def.ghi""#]),
            ["ss-jsonrpc.v1", "bearer.abc.def.ghi"]
        );
        assert_eq!(
            offered(&[r#""a";q=1, b, ?1, 7, "c\"d""#, r#""e""#]),
            ["a", r#"c"d"#, "e"]
        );
        // A field that does not parse offers nothing; the other fields still count.
        assert_eq!(offered(&[r#""a", "#, r#""b""#]), ["b"]);
        assert!(offered(&[r#""unterminated"#]).is_empty());
        assert!(offered(&[r#""a" "b""#]).is_empty());
        assert!(offered(&[]).is_empty());
    }

    #[test]
    fn the_selected_protocol_is_a_structured_field_string() {
        assert_eq!(sf_string("ss-jsonrpc.v1").unwrap(), r#""ss-jsonrpc.v1""#);
        assert_eq!(sf_string(r#"a"b\c"#).unwrap(), r#""a\"b\\c""#);
        assert!(sf_string("caf\u{e9}").is_none());
    }

    #[test]
    fn a_close_capsule_carries_the_code() {
        let capsule = close_capsule(4401);
        assert_eq!(&capsule[..], &[0x68, 0x43, 0x04, 0x00, 0x00, 0x11, 0x31]);
        let mut data = BytesMut::from(&capsule[..]);
        assert!(closes_session(&mut data));
        assert!(data.is_empty());
    }

    #[test]
    fn capsules_are_read_whole() {
        // An unknown capsule, then half of a close.
        let mut data = BytesMut::from(&[0x21, 0x02, 0xaa, 0xbb, 0x68, 0x43, 0x04, 0x00][..]);
        assert!(!closes_session(&mut data));
        assert_eq!(&data[..], &[0x68, 0x43, 0x04, 0x00]);
        data.put_slice(&[0x00, 0x03, 0xf4]);
        assert!(closes_session(&mut data));
    }

    #[test]
    fn varints_round_trip() {
        for value in [
            0,
            63,
            64,
            16_383,
            16_384,
            1_073_741_823,
            1_073_741_824,
            CLOSE_SESSION,
        ] {
            let mut buf = BytesMut::new();
            put_varint(&mut buf, value);
            let mut data: &[u8] = &buf;
            assert_eq!(take_varint(&mut data), Some(value));
            assert!(data.is_empty());
        }
    }
}

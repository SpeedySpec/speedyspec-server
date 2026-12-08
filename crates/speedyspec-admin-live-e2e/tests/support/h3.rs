//! HTTP/3 clients for tests, adapted from `speedyspec-server/tests/support/h3.rs`: a kept-open connection for REST
//! requests, and a WebTransport session.

use std::net::SocketAddr;
use std::path::Path;
use std::sync::Arc;

use bytes::Buf;

fn rustls_pemfile(pem: &[u8]) -> Vec<rustls::pki_types::CertificateDer<'static>> {
    use rustls::pki_types::pem::PemObject;

    rustls::pki_types::CertificateDer::pem_slice_iter(pem)
        .map(Result::unwrap)
        .collect()
}

/// Opens an HTTP/3-capable QUIC connection to `addr` and keeps it open.
pub async fn open(addr: SocketAddr, ca_pem: &Path) -> (quinn::Endpoint, quinn::Connection) {
    let _ = rustls::crypto::ring::default_provider().install_default();
    let mut roots = rustls::RootCertStore::empty();
    for cert in rustls_pemfile(&std::fs::read(ca_pem).unwrap()) {
        roots.add(cert).unwrap();
    }
    let mut tls = rustls::ClientConfig::builder()
        .with_root_certificates(roots)
        .with_no_client_auth();
    tls.alpn_protocols = vec![b"h3".to_vec()];
    let quic = quinn::crypto::rustls::QuicClientConfig::try_from(tls).unwrap();
    let mut endpoint = quinn::Endpoint::client("127.0.0.1:0".parse().unwrap()).unwrap();
    endpoint.set_default_client_config(quinn::ClientConfig::new(Arc::new(quic)));
    let conn = endpoint.connect(addr, "localhost").unwrap().await.unwrap();
    (endpoint, conn)
}

/// REST over one kept-open HTTP/3 connection.
pub struct H3Rest {
    endpoint: quinn::Endpoint,
    send: h3::client::SendRequest<h3_quinn::OpenStreams, bytes::Bytes>,
    drive: tokio::task::JoinHandle<h3::error::ConnectionError>,
    port: u16,
}

impl H3Rest {
    pub async fn connect(addr: SocketAddr, ca_pem: &Path) -> H3Rest {
        let (endpoint, conn) = open(addr, ca_pem).await;
        let (mut driver, send) = h3::client::new(h3_quinn::Connection::new(conn))
            .await
            .unwrap();
        let drive =
            tokio::spawn(async move { std::future::poll_fn(|cx| driver.poll_close(cx)).await });
        H3Rest {
            endpoint,
            send,
            drive,
            port: addr.port(),
        }
    }

    /// One request on the connection: (status, body).
    pub async fn request(
        &mut self,
        method: http::Method,
        path: &str,
        body: Option<&[u8]>,
    ) -> (u16, Vec<u8>) {
        let mut request = http::Request::builder()
            .method(method)
            .uri(format!("https://localhost:{}{path}", self.port));
        if body.is_some() {
            request = request.header("content-type", "application/json");
        }
        let mut stream = self
            .send
            .send_request(request.body(()).unwrap())
            .await
            .unwrap();
        if let Some(body) = body {
            stream
                .send_data(bytes::Bytes::copy_from_slice(body))
                .await
                .unwrap();
        }
        // A server may answer before the request's end arrives and then stop the request stream with H3_NO_ERROR
        // (RFC 9114, section 4.1); the response still stands.
        match stream.finish().await {
            Ok(())
            | Err(h3::error::StreamError::RemoteTerminate {
                code: h3::error::Code::H3_NO_ERROR,
                ..
            }) => {}
            Err(e) => panic!("finish: {e:?}"),
        }
        let response = stream.recv_response().await.unwrap();
        let mut answer = Vec::new();
        while let Some(mut chunk) = stream.recv_data().await.unwrap() {
            answer.extend_from_slice(&chunk.copy_to_bytes(chunk.remaining()));
        }
        (response.status().as_u16(), answer)
    }

    pub fn end(self) {
        self.drive.abort();
        self.endpoint.close(0u32.into(), b"done");
    }
}

/// A WebTransport session over HTTP/3, as browsers open one (draft-ietf-webtrans-http3-02, the version h3 0.0.8 and
/// salvo speak): an extended CONNECT with `:protocol webtransport`, then one bidirectional stream per message.
///
/// h3's client has no WebTransport side: it cannot announce `SETTINGS_ENABLE_WEBTRANSPORT`, and opens no
/// WebTransport streams. [`WtQuic`] gives its control stream the settings a browser sends, and the session opens its
/// streams on the QUIC connection itself, each starting with the WebTransport stream header.
pub struct WtSession {
    pub status: u16,
    pub headers: http::HeaderMap,
    /// The CONNECT's answer body when it was refused (empty when accepted).
    pub body: Vec<u8>,
    endpoint: quinn::Endpoint,
    conn: quinn::Connection,
    connect: h3::client::RequestStream<h3_quinn::BidiStream<bytes::Bytes>, bytes::Bytes>,
    header: Vec<u8>,
    _send: h3::client::SendRequest<WtOpener, bytes::Bytes>,
    drive: tokio::task::JoinHandle<h3::error::ConnectionError>,
}

/// CLOSE_WEBTRANSPORT_SESSION (draft-ietf-webtrans-http3-02, section 5).
pub const CLOSE_SESSION_CAPSULE: u64 = 0x2843;

/// Opens a WebTransport session to `path`, offering `protocols` in `WT-Available-Protocols`, with `headers` added to
/// the CONNECT. `warm` is a path the connection GETs first, so the server's SETTINGS have arrived.
pub async fn wt_connect(
    addr: SocketAddr,
    ca_pem: &Path,
    warm: &str,
    path: &str,
    protocols: &[&str],
    headers: &[(&str, &str)],
) -> WtSession {
    let (endpoint, conn) = open(addr, ca_pem).await;
    let (mut driver, mut send) = h3::client::builder()
        .enable_extended_connect(true)
        .enable_datagram(true)
        .send_grease(false)
        .build(WtQuic::new(conn.clone()))
        .await
        .unwrap();
    let drive = tokio::spawn(async move { std::future::poll_fn(|cx| driver.poll_close(cx)).await });
    // The server's SETTINGS (extended CONNECT, WebTransport) must have arrived before the CONNECT: a first request
    // waits for them.
    let warm = http::Request::get(format!("https://localhost:{}{warm}", addr.port()))
        .body(())
        .unwrap();
    let mut warm = send.send_request(warm).await.unwrap();
    let _ = warm.finish().await;
    let _ = warm.recv_response().await.unwrap();
    while warm.recv_data().await.unwrap().is_some() {}

    let offered = protocols
        .iter()
        .map(|protocol| format!("\"{protocol}\""))
        .collect::<Vec<_>>()
        .join(", ");
    let mut request = http::Request::builder()
        .method(http::Method::CONNECT)
        .uri(format!("https://localhost:{}{}", addr.port(), path));
    if !protocols.is_empty() {
        request = request.header("wt-available-protocols", offered);
    }
    for (name, value) in headers {
        request = request.header(*name, *value);
    }
    let mut request = request.body(()).unwrap();
    request
        .extensions_mut()
        .insert(h3::ext::Protocol::WEB_TRANSPORT);
    let mut connect = send.send_request(request).await.unwrap();
    let response =
        tokio::time::timeout(std::time::Duration::from_secs(60), connect.recv_response())
            .await
            .expect("the CONNECT answered in time")
            .unwrap();
    // A refused CONNECT carries the app's answer as its body.
    let mut body = Vec::new();
    if response.status() != http::StatusCode::OK {
        while let Ok(Some(mut chunk)) = connect.recv_data().await {
            body.extend_from_slice(&chunk.copy_to_bytes(chunk.remaining()));
        }
    }
    let mut header = bytes::BytesMut::new();
    let mut buf =
        h3::quic::WriteBuf::<bytes::Bytes>::from(h3::stream::BidiStreamHeader::WebTransportBidi(
            h3::webtransport::SessionId::from(connect.id()),
        ));
    while buf.has_remaining() {
        let chunk = buf.chunk().to_vec();
        buf.advance(chunk.len());
        header.extend_from_slice(&chunk);
    }
    WtSession {
        status: response.status().as_u16(),
        headers: response.headers().clone(),
        body,
        endpoint,
        conn,
        connect,
        header: header.to_vec(),
        _send: send,
        drive,
    }
}

impl WtSession {
    /// Opens a bidirectional stream, writes `body` and finishes it; the stream's answer is read with [`Self::read`].
    pub async fn send(&self, body: &[u8]) -> quinn::RecvStream {
        let (mut send, recv) = self.conn.open_bi().await.unwrap();
        send.write_all(&self.header).await.unwrap();
        // The server may stop reading an oversized message: the write then fails, and the session closes.
        if send.write_all(body).await.is_ok() {
            let _ = send.finish();
        }
        recv
    }

    /// A stream's whole answer (empty when the server finished it without one), or `None` when it was reset.
    pub async fn read(recv: &mut quinn::RecvStream) -> Option<Vec<u8>> {
        tokio::time::timeout(
            std::time::Duration::from_secs(60),
            recv.read_to_end(4 * 1024 * 1024),
        )
        .await
        .expect("an answer in time")
        .ok()
    }

    /// Sends `body` on a new stream and reads its answer.
    pub async fn call(&self, body: &[u8]) -> Vec<u8> {
        let mut recv = self.send(body).await;
        Self::read(&mut recv)
            .await
            .expect("the stream was answered")
    }

    /// The application code of the CLOSE_WEBTRANSPORT_SESSION capsule that ends the session; the session's side of
    /// the CONNECT stream is then finished, as the draft asks. `None` when the stream ended without one.
    pub async fn closed(&mut self) -> Option<u32> {
        let mut data = Vec::new();
        loop {
            let chunk =
                tokio::time::timeout(std::time::Duration::from_secs(60), self.connect.recv_data())
                    .await
                    .expect("the session closed in time");
            match chunk {
                Ok(Some(mut chunk)) => {
                    data.extend_from_slice(&chunk.copy_to_bytes(chunk.remaining()))
                }
                Ok(None) | Err(_) => break,
            }
            if let Some(code) = close_capsule(&data) {
                let _ = self.connect.finish().await;
                return Some(code);
            }
        }
        close_capsule(&data)
    }

    /// Closes the QUIC connection.
    pub fn end(self) {
        self.drive.abort();
        self.conn.close(0u32.into(), b"done");
        self.endpoint.close(0u32.into(), b"done");
    }
}

/// The code of the first CLOSE_WEBTRANSPORT_SESSION capsule in `data` (type, length, a 32-bit code, a message).
fn close_capsule(mut data: &[u8]) -> Option<u32> {
    while !data.is_empty() {
        let kind = varint(&mut data)?;
        let length = usize::try_from(varint(&mut data)?).ok()?;
        if data.len() < length {
            return None;
        }
        let (value, rest) = data.split_at(length);
        if kind == CLOSE_SESSION_CAPSULE && length >= 4 {
            return Some(u32::from_be_bytes(value[..4].try_into().unwrap()));
        }
        data = rest;
    }
    None
}

/// A QUIC variable-length integer (RFC 9000, section 16).
fn varint(data: &mut &[u8]) -> Option<u64> {
    let first = *data.first()?;
    let length = 1usize << (first >> 6);
    if data.len() < length {
        return None;
    }
    let mut value = u64::from(first & 0x3f);
    for byte in &data[1..length] {
        value = (value << 8) | u64::from(*byte);
    }
    *data = &data[length..];
    Some(value)
}

/// An h3 client connection whose control stream announces what a browser's does: extended CONNECT, HTTP datagrams
/// and WebTransport. Everything else is h3-quinn's.
pub struct WtQuic {
    inner: h3_quinn::Connection,
    opened_uni: usize,
}

impl WtQuic {
    fn new(conn: quinn::Connection) -> WtQuic {
        WtQuic {
            inner: h3_quinn::Connection::new(conn),
            opened_uni: 0,
        }
    }
}

type Incoming = h3::quic::ConnectionErrorIncoming;
type StreamIncoming = h3::quic::StreamErrorIncoming;
type Polled<T, E> = std::task::Poll<Result<T, E>>;

impl h3::quic::Connection<bytes::Bytes> for WtQuic {
    type RecvStream = h3_quinn::RecvStream;
    type OpenStreams = WtOpener;

    fn poll_accept_recv(
        &mut self,
        cx: &mut std::task::Context<'_>,
    ) -> Polled<Self::RecvStream, Incoming> {
        h3::quic::Connection::<bytes::Bytes>::poll_accept_recv(&mut self.inner, cx)
    }

    fn poll_accept_bidi(
        &mut self,
        cx: &mut std::task::Context<'_>,
    ) -> Polled<Self::BidiStream, Incoming> {
        h3::quic::Connection::<bytes::Bytes>::poll_accept_bidi(&mut self.inner, cx)
    }

    fn opener(&self) -> WtOpener {
        WtOpener(h3::quic::Connection::<bytes::Bytes>::opener(&self.inner))
    }
}

impl h3::quic::OpenStreams<bytes::Bytes> for WtQuic {
    type BidiStream = h3_quinn::BidiStream<bytes::Bytes>;
    type SendStream = WtSend;

    fn poll_open_bidi(
        &mut self,
        cx: &mut std::task::Context<'_>,
    ) -> Polled<Self::BidiStream, StreamIncoming> {
        h3::quic::OpenStreams::<bytes::Bytes>::poll_open_bidi(&mut self.inner, cx)
    }

    fn poll_open_send(
        &mut self,
        cx: &mut std::task::Context<'_>,
    ) -> Polled<WtSend, StreamIncoming> {
        let stream = std::task::ready!(h3::quic::OpenStreams::<bytes::Bytes>::poll_open_send(
            &mut self.inner,
            cx
        ))?;
        // h3 opens its control stream first.
        self.opened_uni += 1;
        std::task::Poll::Ready(Ok(WtSend {
            inner: stream,
            control: self.opened_uni == 1,
        }))
    }

    fn close(&mut self, code: h3::error::Code, reason: &[u8]) {
        h3::quic::OpenStreams::<bytes::Bytes>::close(&mut self.inner, code, reason)
    }
}

/// The streams h3 opens after the connection is set up: its requests.
pub struct WtOpener(h3_quinn::OpenStreams);

impl h3::quic::OpenStreams<bytes::Bytes> for WtOpener {
    type BidiStream = h3_quinn::BidiStream<bytes::Bytes>;
    type SendStream = WtSend;

    fn poll_open_bidi(
        &mut self,
        cx: &mut std::task::Context<'_>,
    ) -> Polled<Self::BidiStream, StreamIncoming> {
        h3::quic::OpenStreams::<bytes::Bytes>::poll_open_bidi(&mut self.0, cx)
    }

    fn poll_open_send(
        &mut self,
        cx: &mut std::task::Context<'_>,
    ) -> Polled<WtSend, StreamIncoming> {
        let stream = std::task::ready!(h3::quic::OpenStreams::<bytes::Bytes>::poll_open_send(
            &mut self.0,
            cx
        ))?;
        std::task::Poll::Ready(Ok(WtSend {
            inner: stream,
            control: false,
        }))
    }

    fn close(&mut self, code: h3::error::Code, reason: &[u8]) {
        h3::quic::OpenStreams::<bytes::Bytes>::close(&mut self.0, code, reason)
    }
}

/// A unidirectional stream; on the control stream, h3's header and SETTINGS are replaced with a browser's.
pub struct WtSend {
    inner: h3_quinn::SendStream<bytes::Bytes>,
    control: bool,
}

impl h3::quic::SendStream<bytes::Bytes> for WtSend {
    fn poll_ready(&mut self, cx: &mut std::task::Context<'_>) -> Polled<(), StreamIncoming> {
        self.inner.poll_ready(cx)
    }

    fn send_data<T: Into<h3::quic::WriteBuf<bytes::Bytes>>>(
        &mut self,
        data: T,
    ) -> Result<(), StreamIncoming> {
        if std::mem::take(&mut self.control) {
            let mut settings = h3::proto::frame::Settings::default();
            for (id, value) in [
                (h3::proto::frame::SettingId::ENABLE_CONNECT_PROTOCOL, 1),
                (h3::proto::frame::SettingId::H3_DATAGRAM, 1),
                (h3::proto::frame::SettingId::ENABLE_WEBTRANSPORT, 1),
                (h3::proto::frame::SettingId::WEBTRANSPORT_MAX_SESSIONS, 1),
            ] {
                settings.insert(id, value).unwrap();
            }
            drop(data.into());
            return self
                .inner
                .send_data(h3::stream::UniStreamHeader::Control(settings));
        }
        self.inner.send_data(data)
    }

    fn poll_finish(&mut self, cx: &mut std::task::Context<'_>) -> Polled<(), StreamIncoming> {
        self.inner.poll_finish(cx)
    }

    fn reset(&mut self, reset_code: u64) {
        self.inner.reset(reset_code)
    }

    fn send_id(&self) -> h3::quic::StreamId {
        h3::quic::SendStream::<bytes::Bytes>::send_id(&self.inner)
    }
}

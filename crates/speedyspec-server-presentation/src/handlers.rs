//! What answers once a request has reached an app.

use std::sync::Arc;
use std::time::Instant;

use bytes::Bytes;
use http::{HeaderMap, HeaderValue, Method, Response, StatusCode, header};
use speedyspec_server_static::StaticSet;

/// How long clients are told to wait before retrying an app that cannot serve yet.
pub const RETRY_AFTER_SECONDS: &str = "30";

/// The live handler of one app.
#[derive(Clone, Debug)]
pub enum AppHandle {
    /// A static release, served from memory.
    Static(StaticApp),
    /// An app with no release installed yet.
    NotInstalled,
    /// A PHP app's live release: its endpoint answers the whole request, and `live` relays its live connections when
    /// the release declares `php.live` (docs/live-mounts.md).
    Php {
        endpoint: Arc<dyn PhpEndpoint>,
        live: Option<Arc<dyn LiveEndpoint>>,
    },
}

impl AppHandle {
    pub fn respond(
        &self,
        method: &Method,
        mount_prefix: &str,
        rel_path: &str,
        query: Option<&str>,
        headers: &HeaderMap,
    ) -> Response<Bytes> {
        match self {
            AppHandle::Static(app) => app.respond(method, mount_prefix, rel_path, query, headers),
            // The gate hands PHP requests to the endpoint; nothing else reaches here for one.
            AppHandle::NotInstalled | AppHandle::Php { .. } => {
                let mut response = text(StatusCode::SERVICE_UNAVAILABLE, "service unavailable");
                response.headers_mut().insert(
                    header::RETRY_AFTER,
                    HeaderValue::from_static(RETRY_AFTER_SECONDS),
                );
                response
            }
        }
    }
}

/// What a PHP app's live release answers with. It gets the request itself, so the request and response bodies
/// stream instead of being buffered.
#[salvo::async_trait]
pub trait PhpEndpoint: Send + Sync + std::fmt::Debug {
    async fn serve(&self, call: PhpCall, req: &mut salvo::Request, res: &mut salvo::Response);
}

/// What relays a live app's connections (docs/live-mounts.md). The handshake and every message are ordinary requests
/// to the app, through its normal workers; the app decides.
#[salvo::async_trait]
pub trait LiveEndpoint: Send + Sync + std::fmt::Debug {
    /// Asks the app whether it takes the connection: a `GET` of the upgrade's URI with `request.headers` (the relay
    /// headers). `offered` is the app protocols the client offered, credentials removed.
    async fn handshake(
        &self,
        call: &PhpCall,
        request: &LiveRequest,
        offered: &[String],
    ) -> Handshake;
    /// Relays one message: a `POST` of `body` (JSON) to the upgrade's URI with the relay headers.
    async fn frame(&self, call: &PhpCall, request: &LiveRequest, body: Bytes) -> FrameAnswer;
}

/// The kind of a live connection, as `X-SS-Live` names it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LiveKind {
    WebSocket,
    WebTransport,
}

impl LiveKind {
    pub fn as_str(self) -> &'static str {
        match self {
            LiveKind::WebSocket => "websocket",
            LiveKind::WebTransport => "webtransport",
        }
    }
}

/// What every relay request of one live connection is built from: the upgrade as the client sent it, with the relay
/// headers in place of the client's own. A plain copy, so the connection outlives the upgrade request.
#[derive(Clone)]
pub struct LiveRequest {
    pub kind: LiveKind,
    /// The upgrade's URI: every relay request goes to its path and query.
    pub uri: http::Uri,
    pub version: http::Version,
    /// The relay headers ([`crate::live_session::relay_headers`]).
    pub headers: HeaderMap,
    /// The local port the client connected to.
    pub local_port: Option<u16>,
}

/// Shows header names only: the relay headers carry the client's credentials.
impl std::fmt::Debug for LiveRequest {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LiveRequest")
            .field("kind", &self.kind)
            .field("uri", &self.uri.path())
            .field("version", &self.version)
            .field("headers", &self.headers.keys().collect::<Vec<_>>())
            .field("local_port", &self.local_port)
            .finish()
    }
}

/// The app's decision on a handshake.
#[derive(Debug)]
pub enum Handshake {
    /// Upgrade, selecting `protocol`, with the answer's end-to-end `headers` on the upgrade response.
    Accepted {
        protocol: String,
        headers: HeaderMap,
    },
    /// No connection: this answer goes to the client as the refused upgrade's response.
    Refused(Response<Bytes>),
}

/// What the server does with the app's answer to one message.
#[derive(Debug, PartialEq, Eq)]
pub enum FrameAnswer {
    /// Send the body back as one message.
    Reply(Bytes),
    /// Send nothing.
    Nothing,
    /// Close the connection with this code.
    Close(u16),
}

/// Where a PHP request is going, as the gate resolved it.
#[derive(Clone, Debug)]
pub struct PhpCall {
    /// The mount's path (`/` or `/blog/`).
    pub mount_prefix: String,
    /// The normalized path below the mount, without its leading `/`.
    pub rel_path: String,
    pub origin: crate::RequestOrigin,
}

/// A live static release, and what is left of the one before it.
#[derive(Clone, Debug)]
pub struct StaticApp {
    pub current: Arc<StaticSet>,
    pub fallback: Option<Fallback>,
}

/// The previous release's immutable files, served for paths the current release lacks until `until`, so pages
/// loaded before a switch can still fetch their hashed assets.
#[derive(Clone, Debug)]
pub struct Fallback {
    pub set: Arc<StaticSet>,
    pub until: Instant,
}

impl StaticApp {
    fn respond(
        &self,
        method: &Method,
        mount_prefix: &str,
        rel_path: &str,
        query: Option<&str>,
        headers: &HeaderMap,
    ) -> Response<Bytes> {
        let response = self
            .current
            .respond(method, mount_prefix, rel_path, query, headers);
        if response.status() == StatusCode::NOT_FOUND
            && let Some(fallback) = &self.fallback
            && Instant::now() < fallback.until
            && fallback.set.file(rel_path).is_some()
        {
            return fallback
                .set
                .respond(method, mount_prefix, rel_path, query, headers);
        }
        response
    }
}

/// A plain-text response.
pub fn text(status: StatusCode, body: &'static str) -> Response<Bytes> {
    let mut response = Response::new(Bytes::from_static(body.as_bytes()));
    *response.status_mut() = status;
    response.headers_mut().insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("text/plain; charset=utf-8"),
    );
    response
}

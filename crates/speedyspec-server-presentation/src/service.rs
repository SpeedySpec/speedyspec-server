//! The one Salvo handler every request goes through: normalize, find the mount, check access, dispatch.

use std::net::{IpAddr, Ipv4Addr};
use std::sync::Arc;

use bytes::Bytes;
use http::header::{CACHE_CONTROL, HOST, LOCATION};
use http::{HeaderValue, StatusCode};
use ipnet::IpNet;
use salvo::http::ResBody;
use salvo::http::uri::Scheme;
use salvo::{Depot, FlowCtrl, Handler, Request, Response, Router, async_trait};
use speedyspec_server_domain::{
    Access, AccessCheck, AccessDecision, AccessRequest, AppId, MountTable,
};

use std::collections::HashMap;

use speedyspec_server_gate::{MaintenanceSet, is_internal};

use crate::forwarded::{ForwardedHeaders, origin};
use crate::handlers::{AppHandle, LiveEndpoint, LiveKind, PhpCall, PhpEndpoint, text};
use crate::live::LiveApps;
use crate::live_session::{LiveDrain, LiveSettings, Upgrade, upgrade_of};
use crate::path::normalize;
use speedyspec_server_static::encode_path;

/// Everything a request needs to be answered.
pub struct ServeState {
    pub mounts: MountTable,
    /// Shared with the release runtimes, which swap handles when a release goes live.
    pub apps: Arc<LiveApps>,
    pub access: Arc<dyn AccessCheck>,
    pub trusted_proxies: Vec<IpNet>,
    /// Which proxy headers trusted proxies set.
    pub forwarded_headers: ForwardedHeaders,
    /// Every app's maintenance sources.
    pub maintenance: Arc<MaintenanceSet>,
    /// The static app whose maintenance page each app shows.
    pub maintenance_pages: HashMap<AppId, AppId>,
    /// The gate app: while it fails its health checks, every gated mount is in maintenance (nothing behind the gate
    /// works without it).
    pub gate_app: Option<AppId>,
    /// The limits of live connections.
    pub live: LiveSettings,
}

impl ServeState {
    /// The live handle of an app. Kept behind one function so swappable handles stay a local change.
    pub fn handle(&self, app: &AppId) -> Option<Arc<AppHandle>> {
        self.apps.get(app)
    }
}

/// A router that sends every request, whatever its path, through the gate.
pub fn build_router(state: Arc<ServeState>) -> Router {
    let gate = Gate { state };
    Router::new()
        .goal(gate.clone())
        .push(Router::with_path("{**rest}").goal(gate))
}

#[derive(Clone)]
struct Gate {
    state: Arc<ServeState>,
}

#[async_trait]
impl Handler for Gate {
    async fn handle(
        &self,
        req: &mut Request,
        depot: &mut Depot,
        res: &mut Response,
        ctrl: &mut FlowCtrl,
    ) {
        let gated = match self.answer(req).await {
            Answer::Done(answer) => {
                write(res, answer);
                false
            }
            Answer::Php(endpoint, call, gated) => {
                endpoint.serve(call, req, res).await;
                gated
            }
            Answer::Live(endpoint, call, gated, kind) => {
                // A server without a draining signal (a test service) never closes its live connections itself.
                let drain = depot.get_typed::<LiveDrain>().cloned().unwrap_or_default();
                let settings = self.state.live;
                match kind {
                    LiveKind::WebSocket => {
                        crate::live_session::websocket(endpoint, call, req, res, settings, drain)
                            .await;
                    }
                    LiveKind::WebTransport => {
                        crate::live_webtransport::webtransport(
                            endpoint, call, req, res, settings, drain,
                        )
                        .await;
                    }
                }
                gated
            }
        };
        if gated {
            res.headers_mut()
                .insert(CACHE_CONTROL, HeaderValue::from_static(PRIVATE));
        }
        ctrl.skip_rest();
    }
}

/// What the gate decided. A PHP or live answer says whether its mount is gated (its response is then private).
enum Answer {
    Done(http::Response<Bytes>),
    Php(Arc<dyn PhpEndpoint>, PhpCall, bool),
    /// A WebSocket upgrade or a WebTransport CONNECT to a live app.
    Live(Arc<dyn LiveEndpoint>, PhpCall, bool, LiveKind),
}

/// `Cache-Control` of every gated response: no shared cache may keep it.
const PRIVATE: &str = "private, no-store";

/// A gated refusal: the same answer whether or not the path exists.
fn refusal(status: StatusCode, body: &'static str) -> http::Response<Bytes> {
    let mut response = text(status, body);
    response
        .headers_mut()
        .insert(CACHE_CONTROL, HeaderValue::from_static(PRIVATE));
    if status == StatusCode::SERVICE_UNAVAILABLE {
        response
            .headers_mut()
            .insert(http::header::RETRY_AFTER, HeaderValue::from_static("1"));
    }
    response
}

impl From<http::Response<Bytes>> for Answer {
    fn from(response: http::Response<Bytes>) -> Answer {
        Answer::Done(response)
    }
}

impl Gate {
    async fn answer(&self, req: &Request) -> Answer {
        let state = &self.state;
        let path = match normalize(req.uri().path()) {
            Ok(path) => path,
            Err(rejection) => {
                tracing::debug!(path = req.uri().path(), reason = %rejection, "rejected request path");
                return text(StatusCode::BAD_REQUEST, "bad request path").into();
            }
        };

        let peer = req
            .remote_addr()
            .clone()
            .into_std()
            .map_or(IpAddr::V4(Ipv4Addr::UNSPECIFIED), |a| a.ip());
        let tls = *req.scheme() == Scheme::HTTPS;
        let seen = match (req.headers().get(HOST), req.uri().authority()) {
            (None, Some(authority)) => {
                let mut headers = req.headers().clone();
                if let Ok(value) = HeaderValue::from_str(authority.as_str()) {
                    headers.insert(HOST, value);
                }
                origin(
                    peer,
                    &headers,
                    tls,
                    &state.trusted_proxies,
                    state.forwarded_headers,
                )
            }
            _ => origin(
                peer,
                req.headers(),
                tls,
                &state.trusted_proxies,
                state.forwarded_headers,
            ),
        };
        let query = req.uri().query();

        if !path.ends_with('/') {
            let with_slash = format!("{path}/");
            if state
                .mounts
                .resolve(&seen.host, &with_slash)
                .is_some_and(|mount| mount.path == with_slash)
            {
                let location = match query {
                    Some(query) => format!("{}?{query}", encode_path(&with_slash)),
                    None => encode_path(&with_slash),
                };
                let mut response = text(StatusCode::PERMANENT_REDIRECT, "moved");
                response.headers_mut().insert(
                    LOCATION,
                    HeaderValue::from_str(&location)
                        .expect("percent-encoded path and a query from a valid URI"),
                );
                return response.into();
            }
        }

        let Some(mount) = state.mounts.resolve(&seen.host, &path) else {
            return text(StatusCode::NOT_FOUND, "not found").into();
        };
        let rel_path = &path[mount.path.len()..];
        // The server's own paths are never a visitor's, whether or not the visitor could sign in.
        if is_internal(rel_path, &state.apps.internal_paths(&mount.app)) {
            return text(StatusCode::NOT_FOUND, "not found").into();
        }
        // Maintenance comes before sign-in: everyone gets it, and its page needs nothing else. Planned maintenance
        // (site, upgrade, operator) shows the page; failing health is an outage, not maintenance, so it answers a
        // plain server error (Jacob, 2026-11-20).
        let sources = state.maintenance.sources(&mount.app);
        let health = speedyspec_server_gate::MaintenanceSource::Health;
        if sources.iter().any(|source| *source != health) {
            return maintenance_answer(state, &mount.app).into();
        }
        let gate_unhealthy = mount.access == Access::SignedIn
            && state
                .gate_app
                .as_ref()
                .is_some_and(|gate| state.maintenance.sources(gate).contains(&health));
        if sources.contains(&health) || gate_unhealthy {
            return unhealthy_answer().into();
        }
        let gated = mount.access == Access::SignedIn;
        if gated {
            let request = AccessRequest {
                access: mount.access,
                app: &mount.app,
                rel_path,
                headers: req.headers(),
                client: seen.client,
            };
            match state.access.check(request).await {
                AccessDecision::Allowed(_) => {}
                AccessDecision::Denied => {
                    return refusal(StatusCode::UNAUTHORIZED, "sign-in required").into();
                }
                AccessDecision::Forbidden => {
                    return refusal(StatusCode::FORBIDDEN, "forbidden").into();
                }
                AccessDecision::Disabled => {
                    return refusal(StatusCode::NOT_FOUND, "not found").into();
                }
                AccessDecision::Busy => {
                    return refusal(StatusCode::SERVICE_UNAVAILABLE, "try again shortly").into();
                }
            }
        }
        let Some(handle) = state.handle(&mount.app) else {
            return text(StatusCode::SERVICE_UNAVAILABLE, "service unavailable").into();
        };

        // Upgrades are recognized only now, so a live connection passes every check a request on its mount does.
        let upgrade = upgrade_of(req);
        let live = match &*handle {
            AppHandle::Php { live, .. } => live.clone(),
            _ => None,
        };
        match (upgrade, live) {
            (Upgrade::WebSocketH1 | Upgrade::WebSocketH2 | Upgrade::WebTransport, Some(live)) => {
                let call = PhpCall {
                    mount_prefix: mount.path.clone(),
                    rel_path: rel_path.to_string(),
                    origin: seen,
                };
                let kind = if upgrade == Upgrade::WebTransport {
                    LiveKind::WebTransport
                } else {
                    LiveKind::WebSocket
                };
                return Answer::Live(live, call, gated, kind);
            }
            // An extended CONNECT (or any CONNECT) the app cannot take. An HTTP/1.1 upgrade to an app without
            // `live` is the plain GET it also is.
            (Upgrade::Connect, _) | (Upgrade::WebSocketH2 | Upgrade::WebTransport, None) => {
                let mut response = text(StatusCode::NOT_IMPLEMENTED, "not implemented");
                if gated {
                    response
                        .headers_mut()
                        .insert(CACHE_CONTROL, HeaderValue::from_static(PRIVATE));
                }
                return response.into();
            }
            (Upgrade::None | Upgrade::WebSocketH1, None) | (Upgrade::None, Some(_)) => {}
        }
        if let AppHandle::Php { endpoint, .. } = &*handle {
            let call = PhpCall {
                mount_prefix: mount.path.clone(),
                rel_path: rel_path.to_string(),
                origin: seen,
            };
            return Answer::Php(endpoint.clone(), call, gated);
        }
        let mut response =
            handle.respond(req.method(), &mount.path, rel_path, query, req.headers());
        if gated {
            response
                .headers_mut()
                .insert(CACHE_CONTROL, HeaderValue::from_static(PRIVATE));
        }
        response.into()
    }
}

/// What an app in maintenance answers: its maintenance page from memory, or a small JSON body, with 503.
fn maintenance_answer(state: &ServeState, app: &AppId) -> http::Response<Bytes> {
    let page = state
        .maintenance_pages
        .get(app)
        .and_then(|page_app| state.handle(page_app))
        .and_then(|handle| match &*handle {
            AppHandle::Static(static_app) => static_app.current.maintenance_page().cloned(),
            _ => None,
        });
    let (body, content_type) = match page {
        Some(page) => (page, "text/html; charset=utf-8"),
        None => (
            Bytes::from_static(br#"{"error":"maintenance"}"#),
            "application/json",
        ),
    };
    let mut response = http::Response::new(body);
    *response.status_mut() = StatusCode::SERVICE_UNAVAILABLE;
    let headers = response.headers_mut();
    headers.insert(
        http::header::CONTENT_TYPE,
        HeaderValue::from_static(content_type),
    );
    headers.insert(
        http::header::RETRY_AFTER,
        HeaderValue::from_static(crate::handlers::RETRY_AFTER_SECONDS),
    );
    headers.insert(CACHE_CONTROL, HeaderValue::from_static("no-store"));
    response
}

/// What an app failing its health checks answers: 503 with a plain body and no `Retry-After`, since an outage has no
/// expected end. It needs no PHP.
fn unhealthy_answer() -> http::Response<Bytes> {
    let mut response = text(StatusCode::SERVICE_UNAVAILABLE, "service unavailable");
    response
        .headers_mut()
        .insert(CACHE_CONTROL, HeaderValue::from_static("no-store"));
    response
}

pub(crate) fn write(res: &mut Response, answer: http::Response<Bytes>) {
    let (parts, body) = answer.into_parts();
    res.status_code(parts.status);
    // Appended, so a repeated header (an app's refused handshake with two `Set-Cookie`s) keeps every value.
    for (name, value) in &parts.headers {
        res.headers_mut().append(name.clone(), value.clone());
    }
    res.body(ResBody::Once(body));
}

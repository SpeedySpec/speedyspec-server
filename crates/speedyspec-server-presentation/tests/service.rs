use std::fs;
use std::path::Path;
use std::sync::Arc;

use salvo::http::uri::Scheme;
use salvo::http::{ReqBody, StatusCode};
use salvo::prelude::*;
use salvo::test::ResponseExt;
use speedyspec_server_domain::{
    Access, AccessCheck, AppId, HostMatch, Mount, MountTable, StaticSection,
};
use speedyspec_server_infra_access_dev::{DenySignedIn, DevAllowAll};
use std::time::{Duration, Instant};

use speedyspec_server_presentation::{
    AppHandle, Fallback, ForwardedHeaders, FrameAnswer, Handshake, LiveApps, LiveDrain,
    LiveEndpoint, LiveRequest, PhpCall, PhpEndpoint, ServeState, StaticApp, build_router,
};
use speedyspec_server_static::StaticSet;

fn static_app(set: Arc<StaticSet>) -> AppHandle {
    AppHandle::Static(StaticApp {
        current: set,
        fallback: None,
    })
}

const ADMIN_SECRET: &str = "admin secret page";

fn write(release: &Path, rel: &str, bytes: &[u8]) {
    let path = release.join("dist").join(rel);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, bytes).unwrap();
}

fn set(dir: &Path, files: &[(&str, &str)]) -> Arc<StaticSet> {
    for (rel, body) in files {
        write(dir, rel, body.as_bytes());
    }
    let section = StaticSection {
        root: "dist".to_string(),
        maintenance_page: None,
        access: Vec::new(),
        not_found: None,
        cache: Vec::new(),
    };
    Arc::new(StaticSet::build(dir, &section, u64::MAX).unwrap())
}

fn mount(path: &str, app: &str, access: Access) -> Mount {
    Mount {
        host: HostMatch::Any,
        path: path.to_string(),
        app: AppId::parse(app).unwrap(),
        access,
    }
}

fn service(access: Arc<dyn AccessCheck>) -> (tempfile::TempDir, Service) {
    let dir = tempfile::tempdir().unwrap();
    let public = set(
        &dir.path().join("public"),
        &[
            ("index.html", "public index"),
            ("admin/index.html", "not admin"),
        ],
    );
    let admin = set(
        &dir.path().join("admin"),
        &[
            ("index.html", ADMIN_SECRET),
            ("_astro/app.js", ADMIN_SECRET),
        ],
    );
    let mounts = MountTable::new(vec![
        mount("/", "site", Access::Public),
        mount("/admin/", "admin", Access::SignedIn),
        mount("/admin/api/", "admin-api", Access::SignedIn),
        mount("/blog/", "blog", Access::Public),
    ])
    .unwrap();
    let apps = [
        ("site", static_app(public)),
        ("admin", static_app(admin)),
        ("admin-api", AppHandle::NotInstalled),
        ("blog", AppHandle::NotInstalled),
    ]
    .into_iter()
    .map(|(id, handle)| (AppId::parse(id).unwrap(), handle))
    .collect();
    let live = Arc::new(LiveApps::new(apps));
    live.set_internal_paths(
        &AppId::parse("admin-api").unwrap(),
        vec!["/v1/gate/changes".to_string()],
    );
    let state = ServeState {
        mounts,
        apps: live,
        access,
        trusted_proxies: Vec::new(),
        forwarded_headers: ForwardedHeaders::XForwarded,
        maintenance: Default::default(),
        maintenance_pages: Default::default(),
        gate_app: None,
        live: Default::default(),
    };
    (dir, Service::new(build_router(Arc::new(state))))
}

/// Sends a request with the path exactly as given: no URL parser normalizes it first.
async fn raw(service: &Service, path: &str) -> Response {
    let request = http::Request::builder()
        .uri(path)
        .header("host", "example.com")
        .body(ReqBody::None)
        .unwrap();
    service
        .handle(Request::from_hyper(request, Scheme::HTTP))
        .await
}

async fn body(response: &mut Response) -> String {
    response.take_string().await.unwrap()
}

#[tokio::test]
async fn public_static_served() {
    let (_dir, service) = service(Arc::new(DenySignedIn));
    let mut response = raw(&service, "/").await;
    assert_eq!(response.status_code, Some(StatusCode::OK));
    assert_eq!(body(&mut response).await, "public index");
}

#[tokio::test]
async fn signed_in_denied() {
    let (_dir, service) = service(Arc::new(DenySignedIn));
    for path in ["/admin/", "/admin/_astro/app.js", "/admin/api/anything"] {
        let mut response = raw(&service, path).await;
        assert_eq!(
            response.status_code,
            Some(StatusCode::UNAUTHORIZED),
            "{path}"
        );
        assert_eq!(
            response.headers().get("cache-control").unwrap(),
            "private, no-store"
        );
        let text = body(&mut response).await;
        assert!(!text.contains(ADMIN_SECRET), "{path}: {text}");
        assert_eq!(text, "sign-in required");
    }
}

#[tokio::test]
async fn traversal_cannot_reach_admin_through_public() {
    let (_dir, service) = service(Arc::new(DenySignedIn));
    assert_eq!(
        raw(&service, "/x/../admin/").await.status_code,
        Some(StatusCode::UNAUTHORIZED)
    );
    assert_eq!(
        raw(&service, "/%61dmin/").await.status_code,
        Some(StatusCode::UNAUTHORIZED)
    );
    assert_eq!(
        raw(&service, "//admin/").await.status_code,
        Some(StatusCode::UNAUTHORIZED)
    );
    assert_eq!(
        raw(&service, "/admin%2Findex.html").await.status_code,
        Some(StatusCode::BAD_REQUEST)
    );
    assert_eq!(
        raw(&service, "/a%00b").await.status_code,
        Some(StatusCode::BAD_REQUEST)
    );
    assert_eq!(
        raw(&service, "/../admin/").await.status_code,
        Some(StatusCode::BAD_REQUEST)
    );
}

#[tokio::test]
async fn mount_root_redirect() {
    let (_dir, service) = service(Arc::new(DenySignedIn));
    let response = raw(&service, "/admin?a=1").await;
    assert_eq!(response.status_code, Some(StatusCode::PERMANENT_REDIRECT));
    assert_eq!(response.headers().get("location").unwrap(), "/admin/?a=1");
}

#[tokio::test]
async fn signed_in_served_when_allowed() {
    let (_dir, service) = service(Arc::new(DevAllowAll));
    let mut response = raw(&service, "/admin/").await;
    assert_eq!(response.status_code, Some(StatusCode::OK));
    assert_eq!(body(&mut response).await, ADMIN_SECRET);
}

#[tokio::test]
async fn php_placeholder() {
    let (_dir, service) = service(Arc::new(DenySignedIn));
    let response = raw(&service, "/blog/").await;
    assert_eq!(response.status_code, Some(StatusCode::SERVICE_UNAVAILABLE));
    assert_eq!(response.headers().get("retry-after").unwrap(), "30");
}

#[tokio::test]
async fn head_and_conditional_pass_through() {
    let (_dir, service) = service(Arc::new(DenySignedIn));
    let request = http::Request::builder()
        .method("HEAD")
        .uri("/")
        .header("host", "example.com")
        .body(ReqBody::None)
        .unwrap();
    let mut response = service
        .handle(Request::from_hyper(request, Scheme::HTTP))
        .await;
    assert_eq!(response.status_code, Some(StatusCode::OK));
    assert_eq!(response.headers().get("content-length").unwrap(), "12");
    assert_eq!(body(&mut response).await, "");
}

#[tokio::test]
async fn no_mount() {
    let dir = tempfile::tempdir().unwrap();
    let admin = set(dir.path(), &[("index.html", "x")]);
    let mounts = MountTable::new(vec![mount("/admin/", "admin", Access::Public)]).unwrap();
    let apps = [(AppId::parse("admin").unwrap(), static_app(admin))]
        .into_iter()
        .collect();
    let state = ServeState {
        mounts,
        apps: Arc::new(LiveApps::new(apps)),
        access: Arc::new(DenySignedIn),
        trusted_proxies: Vec::new(),
        forwarded_headers: ForwardedHeaders::XForwarded,
        maintenance: Default::default(),
        maintenance_pages: Default::default(),
        gate_app: None,
        live: Default::default(),
    };
    let service = Service::new(build_router(Arc::new(state)));
    assert_eq!(
        raw(&service, "/x").await.status_code,
        Some(StatusCode::NOT_FOUND)
    );
}

#[tokio::test]
async fn mount_redirect_location_is_percent_encoded() {
    let dir = tempfile::tempdir().unwrap();
    let menu = set(dir.path(), &[("index.html", "x")]);
    let mounts = MountTable::new(vec![mount("/menü/", "menu", Access::Public)]).unwrap();
    let apps = [(AppId::parse("menu").unwrap(), static_app(menu))]
        .into_iter()
        .collect();
    let state = ServeState {
        mounts,
        apps: Arc::new(LiveApps::new(apps)),
        access: Arc::new(DenySignedIn),
        trusted_proxies: Vec::new(),
        forwarded_headers: ForwardedHeaders::XForwarded,
        maintenance: Default::default(),
        maintenance_pages: Default::default(),
        gate_app: None,
        live: Default::default(),
    };
    let service = Service::new(build_router(Arc::new(state)));
    let response = raw(&service, "/men%C3%BC").await;
    assert_eq!(response.status_code, Some(StatusCode::PERMANENT_REDIRECT));
    assert_eq!(response.headers().get("location").unwrap(), "/men%C3%BC/");
}

fn with_fallback(current: Arc<StaticSet>, old: Arc<StaticSet>, until: Instant) -> Service {
    let mounts = MountTable::new(vec![mount("/", "site", Access::Public)]).unwrap();
    let handle = AppHandle::Static(StaticApp {
        current,
        fallback: Some(Fallback {
            set: Arc::new(old.immutable_only()),
            until,
        }),
    });
    let apps = [(AppId::parse("site").unwrap(), handle)]
        .into_iter()
        .collect();
    let state = ServeState {
        mounts,
        apps: Arc::new(LiveApps::new(apps)),
        access: Arc::new(DenySignedIn),
        trusted_proxies: Vec::new(),
        forwarded_headers: ForwardedHeaders::XForwarded,
        maintenance: Default::default(),
        maintenance_pages: Default::default(),
        gate_app: None,
        live: Default::default(),
    };
    Service::new(build_router(Arc::new(state)))
}

fn immutable_set(dir: &Path, files: &[(&str, &str)]) -> Arc<StaticSet> {
    for (rel, body) in files {
        write(dir, rel, body.as_bytes());
    }
    let section = StaticSection {
        root: "dist".to_string(),
        maintenance_page: None,
        access: Vec::new(),
        not_found: None,
        cache: vec![speedyspec_server_domain::CacheRule {
            pattern: "_astro/**".to_string(),
            cache_control: "public, max-age=31536000, immutable".to_string(),
        }],
    };
    Arc::new(StaticSet::build(dir, &section, u64::MAX).unwrap())
}

#[tokio::test]
async fn fallback_serves_old_hashed_asset_during_grace() {
    let dir = tempfile::tempdir().unwrap();
    let old = immutable_set(
        &dir.path().join("a"),
        &[("index.html", "old"), ("_astro/old.js", "old js")],
    );
    let new = immutable_set(
        &dir.path().join("b"),
        &[("index.html", "new"), ("_astro/new.js", "new js")],
    );
    let service = with_fallback(new, old, Instant::now() + Duration::from_secs(60));
    let mut response = raw(&service, "/_astro/old.js").await;
    assert_eq!(response.status_code, Some(StatusCode::OK));
    assert_eq!(body(&mut response).await, "old js");
    assert_eq!(body(&mut raw(&service, "/").await).await, "new");
}

#[tokio::test]
async fn fallback_ignored_after_grace() {
    let dir = tempfile::tempdir().unwrap();
    let old = immutable_set(&dir.path().join("a"), &[("_astro/old.js", "old js")]);
    let new = immutable_set(&dir.path().join("b"), &[("index.html", "new")]);
    let service = with_fallback(new, old, Instant::now() - Duration::from_secs(1));
    assert_eq!(
        raw(&service, "/_astro/old.js").await.status_code,
        Some(StatusCode::NOT_FOUND)
    );
}

#[tokio::test]
async fn fallback_never_serves_html() {
    let dir = tempfile::tempdir().unwrap();
    let old = immutable_set(&dir.path().join("a"), &[("old.html", "old page")]);
    let new = immutable_set(&dir.path().join("b"), &[("index.html", "new")]);
    let service = with_fallback(new, old, Instant::now() + Duration::from_secs(60));
    assert_eq!(
        raw(&service, "/old.html").await.status_code,
        Some(StatusCode::NOT_FOUND)
    );
}

/// An access check that always answers `decision`, counting its calls.
struct Fixed(
    speedyspec_server_domain::AccessDecision,
    std::sync::atomic::AtomicUsize,
);

impl AccessCheck for Fixed {
    fn check<'a>(
        &'a self,
        _request: speedyspec_server_domain::AccessRequest<'a>,
    ) -> std::pin::Pin<
        Box<dyn std::future::Future<Output = speedyspec_server_domain::AccessDecision> + Send + 'a>,
    > {
        self.1.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        let decision = self.0.clone();
        Box::pin(async move { decision })
    }
}

fn fixed(decision: speedyspec_server_domain::AccessDecision) -> Arc<Fixed> {
    Arc::new(Fixed(decision, Default::default()))
}

#[tokio::test]
async fn decisions_map_to_status_codes() {
    use speedyspec_server_domain::AccessDecision;
    for (decision, status) in [
        (AccessDecision::Denied, StatusCode::UNAUTHORIZED),
        (AccessDecision::Forbidden, StatusCode::FORBIDDEN),
        (AccessDecision::Disabled, StatusCode::NOT_FOUND),
        (AccessDecision::Busy, StatusCode::SERVICE_UNAVAILABLE),
    ] {
        let (_dir, service) = service(fixed(decision.clone()));
        let response = raw(&service, "/admin/").await;
        assert_eq!(response.status_code, Some(status), "{decision:?}");
        assert_eq!(
            response.headers().get("cache-control").unwrap(),
            "private, no-store"
        );
        if status == StatusCode::SERVICE_UNAVAILABLE {
            assert_eq!(response.headers().get("retry-after").unwrap(), "1");
        }
    }
}

#[tokio::test]
async fn gated_success_is_not_cacheable() {
    let allowed = speedyspec_server_domain::AccessDecision::Allowed(
        speedyspec_server_domain::Identity::anonymous(),
    );
    let (_dir, service) = service(fixed(allowed));
    let mut response = raw(&service, "/admin/_astro/app.js").await;
    assert_eq!(response.status_code, Some(StatusCode::OK));
    assert_eq!(
        response.headers().get("cache-control").unwrap(),
        "private, no-store"
    );
    assert_eq!(body(&mut response).await, ADMIN_SECRET);
}

#[tokio::test]
async fn internal_path_variants_get_404() {
    let check = fixed(speedyspec_server_domain::AccessDecision::Allowed(
        speedyspec_server_domain::Identity::anonymous(),
    ));
    let (_dir, service) = service(check.clone());
    for path in [
        "/admin/api/v1/gate/changes",
        "/admin/api/v1/gate//changes",
        "/admin/api/v1/gate/%63hanges",
        "/admin/api/v1/gate/./changes",
        "/admin/api/v1/gate/changes/",
    ] {
        assert_eq!(
            raw(&service, path).await.status_code,
            Some(StatusCode::NOT_FOUND),
            "{path}"
        );
    }
    assert_eq!(
        check.1.load(std::sync::atomic::Ordering::SeqCst),
        0,
        "the access check was never asked"
    );
}

#[tokio::test]
async fn missing_and_existing_paths_get_the_same_401() {
    let (_dir, service) = service(Arc::new(DenySignedIn));
    let mut existing = raw(&service, "/admin/_astro/app.js").await;
    let mut missing = raw(&service, "/admin/_astro/missing.js").await;
    assert_eq!(existing.status_code, missing.status_code);
    assert_eq!(body(&mut existing).await, body(&mut missing).await);
}

/// A PHP app that counts what reached it: plain requests answer 200 "php", every handshake is refused with 401.
#[derive(Debug, Default)]
struct CountingApp {
    served: std::sync::atomic::AtomicUsize,
    handshakes: std::sync::atomic::AtomicUsize,
}

#[salvo::async_trait]
impl PhpEndpoint for CountingApp {
    async fn serve(&self, _call: PhpCall, _req: &mut Request, res: &mut Response) {
        self.served
            .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        res.status_code(StatusCode::OK);
        res.render("php");
    }
}

#[salvo::async_trait]
impl LiveEndpoint for CountingApp {
    async fn handshake(
        &self,
        _call: &PhpCall,
        _request: &LiveRequest,
        _offered: &[String],
    ) -> Handshake {
        self.handshakes
            .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        let mut refused = http::Response::new(bytes::Bytes::from_static(b"{}"));
        *refused.status_mut() = StatusCode::UNAUTHORIZED;
        Handshake::Refused(refused)
    }

    async fn frame(
        &self,
        _call: &PhpCall,
        _request: &LiveRequest,
        _body: bytes::Bytes,
    ) -> FrameAnswer {
        FrameAnswer::Nothing
    }
}

/// A static app at `/`, and PHP apps at `/live/` (live, public), `/gated/` (live, signed-in) and `/plain/` (no live).
fn live_service(app: Arc<CountingApp>) -> (tempfile::TempDir, Service) {
    let (dir, router) = live_router(app);
    (dir, Service::new(router))
}

/// The router of [`live_service`].
fn live_router(app: Arc<CountingApp>) -> (tempfile::TempDir, Router) {
    let dir = tempfile::tempdir().unwrap();
    let public = set(
        &dir.path().join("public"),
        &[("index.html", "public index")],
    );
    let mounts = MountTable::new(vec![
        mount("/", "site", Access::Public),
        mount("/live/", "live", Access::Public),
        mount("/gated/", "gated", Access::SignedIn),
        mount("/plain/", "plain", Access::Public),
    ])
    .unwrap();
    let php = |live: bool| AppHandle::Php {
        endpoint: app.clone(),
        live: live.then(|| app.clone() as Arc<dyn LiveEndpoint>),
    };
    let apps = [
        ("site", static_app(public)),
        ("live", php(true)),
        ("gated", php(true)),
        ("plain", php(false)),
    ]
    .into_iter()
    .map(|(id, handle)| (AppId::parse(id).unwrap(), handle))
    .collect();
    let state = ServeState {
        mounts,
        apps: Arc::new(LiveApps::new(apps)),
        access: Arc::new(DenySignedIn),
        trusted_proxies: Vec::new(),
        forwarded_headers: ForwardedHeaders::XForwarded,
        maintenance: Default::default(),
        maintenance_pages: Default::default(),
        gate_app: None,
        live: Default::default(),
    };
    (dir, build_router(Arc::new(state)))
}

/// An HTTP/1.1 WebSocket upgrade request.
fn ws_upgrade(path: &str, version: Option<&str>) -> Request {
    let mut builder = http::Request::builder()
        .uri(path)
        .header("host", "example.com")
        .header("connection", "Upgrade")
        .header("upgrade", "websocket")
        .header("sec-websocket-key", "dGhlIHNhbXBsZSBub25jZQ==")
        .header("sec-websocket-protocol", "ss-jsonrpc.v1");
    if let Some(version) = version {
        builder = builder.header("sec-websocket-version", version);
    }
    Request::from_hyper(builder.body(ReqBody::None).unwrap(), Scheme::HTTP)
}

/// An HTTP/2 extended CONNECT with `:protocol` `protocol`.
fn extended_connect(path: &str, protocol: &'static str) -> Request {
    let mut request = http::Request::builder()
        .method(http::Method::CONNECT)
        .version(http::Version::HTTP_2)
        .uri(format!("http://example.com{path}"))
        .header("sec-websocket-version", "13")
        .body(ReqBody::None)
        .unwrap();
    request
        .extensions_mut()
        .insert(salvo::hyper::ext::Protocol::from_static(protocol));
    Request::from_hyper(request, Scheme::HTTP)
}

fn count(counter: &std::sync::atomic::AtomicUsize) -> usize {
    counter.load(std::sync::atomic::Ordering::SeqCst)
}

#[tokio::test]
async fn an_upgrade_to_an_app_without_live_is_a_plain_get() {
    let app = Arc::new(CountingApp::default());
    let (_dir, service) = live_service(app.clone());
    let mut response = service.handle(ws_upgrade("/plain/", Some("13"))).await;
    assert_eq!(response.status_code, Some(StatusCode::OK));
    assert_eq!(body(&mut response).await, "php");
    let mut response = service.handle(ws_upgrade("/", Some("13"))).await;
    assert_eq!(response.status_code, Some(StatusCode::OK));
    assert_eq!(body(&mut response).await, "public index");
    assert_eq!(count(&app.handshakes), 0);
}

#[tokio::test]
async fn a_connect_to_an_app_without_live_answers_501() {
    let app = Arc::new(CountingApp::default());
    let (_dir, service) = live_service(app.clone());
    for path in ["/plain/", "/"] {
        let response = service.handle(extended_connect(path, "websocket")).await;
        assert_eq!(
            response.status_code,
            Some(StatusCode::NOT_IMPLEMENTED),
            "{path}"
        );
    }
    // WebTransport is not served yet, even on a live app.
    let response = service
        .handle(extended_connect("/live/", "webtransport"))
        .await;
    assert_eq!(response.status_code, Some(StatusCode::NOT_IMPLEMENTED));
    assert_eq!(count(&app.served) + count(&app.handshakes), 0);
}

#[tokio::test]
async fn the_access_check_runs_before_any_handshake() {
    let app = Arc::new(CountingApp::default());
    let (_dir, service) = live_service(app.clone());
    let response = service.handle(ws_upgrade("/gated/", Some("13"))).await;
    assert_eq!(response.status_code, Some(StatusCode::UNAUTHORIZED));
    let response = service
        .handle(extended_connect("/gated/", "websocket"))
        .await;
    assert_eq!(response.status_code, Some(StatusCode::UNAUTHORIZED));
    assert_eq!(count(&app.handshakes), 0);
}

#[tokio::test]
async fn a_bad_websocket_handshake_never_reaches_the_app() {
    let app = Arc::new(CountingApp::default());
    let (_dir, service) = live_service(app.clone());
    for version in [None, Some("8")] {
        let response = service.handle(ws_upgrade("/live/", version)).await;
        assert_eq!(response.status_code, Some(StatusCode::BAD_REQUEST));
        assert_eq!(
            response.headers().get("sec-websocket-version").unwrap(),
            "13"
        );
    }
    assert_eq!(count(&app.handshakes) + count(&app.served), 0);
}

#[tokio::test]
async fn a_draining_server_refuses_upgrades_before_the_handshake() {
    let app = Arc::new(CountingApp::default());
    let (_dir, router) = live_router(app.clone());
    let drain = LiveDrain::default();
    drain.close_all();
    let service = Service::new(Router::new().hoop(drain).push(router));
    for request in [
        ws_upgrade("/live/", Some("13")),
        extended_connect("/live/", "websocket"),
    ] {
        let response = service.handle(request).await;
        assert_eq!(response.status_code, Some(StatusCode::SERVICE_UNAVAILABLE));
        assert_eq!(response.headers().get("retry-after").unwrap(), "1");
    }
    assert_eq!(count(&app.handshakes), 0);
}

//! The admin API's live transports in the worker (Composition Root for `/live`): each resolved JSON-RPC call is
//! dispatched through the REST server, as WordPress's `serve_batch_request_v1` runs each request of a batch.
//!
//! Patterns: Adapter ([`RestLiveDispatch`] adapts the REST server to the live contracts' [`LiveDispatch`] port: a call
//! becomes a `RestRequest`, its `RestResponse` a [`LiveOutcome`]); Ports and Adapters (the frame run in
//! `speedyspec-transport-live` depends only on the port). The REST service owns the admin routes it serves, so it is
//! built after the routes are registered: [`RestSlot`] binds it late, set where the service is built
//! (`ports::transport_areas`), never through a global.

use std::cell::{OnceCell, RefCell};
use std::rc::Rc;

use speedyspec_admin_contracts::{AdminCall, AdminOrigins, Registrar, RouteRegistry};
use speedyspec_admin_php::{AdminHandshake, SessionLiveGuard, wordpress_max_batch};
use speedyspec_container::Container;
use speedyspec_live_contracts::{LiveDispatch, LiveOutcome, ResolvedCall};
use speedyspec_operation_contracts::{Category, OperationError, Value};
use speedyspec_rest_contracts::{RestRequest, SharedRequest, header_key};
use speedyspec_rest_php::RestService;
use speedyspec_transport_live::{CallResolver, FrameRun};

/// The REST service, once `transport_areas` has built it.
pub type RestSlot = Rc<OnceCell<Rc<RestService>>>;

/// Frame headers that describe the frame's own body, not a call's.
const FRAME_BODY_HEADERS: [&str; 2] = ["content_length", "content_type"];

/// Runs a resolved call through the REST server ([`speedyspec_rest::RestServer::dispatch_batched`]): the route's
/// `rest_pre_dispatch` to `_fields`, under the frame's caller. The frame's request already authenticated, so nothing
/// authenticates again; a PHP exception, `wp_die()` or `exit` in a handler is handled as for any REST request.
pub struct RestLiveDispatch {
    service: RestSlot,
}

impl RestLiveDispatch {
    /// A dispatch through the service `service` holds when a call runs.
    pub fn new(service: RestSlot) -> Self {
        RestLiveDispatch { service }
    }
}

/// The REST request for `call`: its method and path, its query, its body as a JSON object, and the frame's headers
/// (so `X-SS-Live`, `Authorization`, `X-SS-Admin-Base` and `Origin` reach hooks and handlers) except the ones that
/// describe the frame's body.
fn rest_request(call: &ResolvedCall, frame: &AdminCall) -> RestRequest {
    let mut request = RestRequest::new(call.method, &call.path);
    request.query_params = call
        .query
        .iter()
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect();
    for (name, values) in &frame.headers {
        if !FRAME_BODY_HEADERS.contains(&name.as_str()) {
            request.headers.insert(name.clone(), values.clone());
        }
    }
    if let Some(Value::Map(body)) = &call.body {
        request.json_params = body.clone();
        request.json_body = true;
        request.body = speedyspec_rest::encode::json_text(&Value::Map(body.clone())).into_bytes();
        request.headers.insert(
            header_key("Content-Type"),
            vec!["application/json".to_owned()],
        );
    }
    request
}

fn unavailable(error: &OperationError) -> LiveOutcome {
    LiveOutcome {
        status: 500,
        body: speedyspec_rest::errors::error_response(error).data,
    }
}

impl LiveDispatch for RestLiveDispatch {
    fn dispatch(&self, call: &ResolvedCall, frame: &AdminCall) -> LiveOutcome {
        let Some(service) = self.service.get() else {
            return unavailable(&OperationError::new(
                "rest_unavailable",
                Category::Internal,
                "the REST service is not available",
            ));
        };
        let server = match service.server() {
            Ok(server) => server,
            Err(error) => return unavailable(&error),
        };
        let shared: SharedRequest = Rc::new(RefCell::new(rest_request(call, frame)));
        let response = server.dispatch_batched(shared, &service.caller());
        LiveOutcome {
            status: response.status,
            body: response.data,
        }
    }
}

/// `scheme://host[:port]` of `url`, or `None` when it has no scheme.
fn origin_of(url: &str) -> Option<String> {
    let (scheme, rest) = url.split_once("://")?;
    let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    Some(format!("{scheme}://{}", &rest[..end]))
}

/// The site's own origin: that of WordPress's `home_url( '/' )`, empty when it cannot be read.
fn site_origin() -> String {
    use speedyspec_php_ext::Value as PhpValue;
    match speedyspec_php::call(
        &PhpValue::Str("home_url".to_owned()),
        &[PhpValue::Str("/".to_owned())],
    ) {
        Ok(PhpValue::Str(url)) => origin_of(&url).unwrap_or_default(),
        _ => String::new(),
    }
}

/// The live routes (`GET` and `POST /live`) for the admin API app: calls resolve against `routes` (a call's
/// `params.site` may name `hub`, the hub's installation id), run through the REST service in `service`, and are
/// re-checked through the users contracts in `container`; the handshake allows the site's own origin and `origins`.
pub fn live_registrar(
    container: &Rc<Container>,
    routes: Rc<dyn RouteRegistry>,
    hub: Option<String>,
    service: RestSlot,
    origins: AdminOrigins,
) -> Registrar {
    let container = container.clone();
    let dispatch: Rc<dyn LiveDispatch> = Rc::new(RestLiveDispatch::new(service));
    let run = Rc::new(move || FrameRun {
        resolver: CallResolver::new(routes.clone()).with_hub(hub.clone()),
        dispatch: dispatch.clone(),
        guard: Rc::new(SessionLiveGuard::new(container.clone())),
        max_batch: Rc::new(wordpress_max_batch),
    });
    let handshake = AdminHandshake::new(Rc::new(origins), Rc::new(site_origin));
    speedyspec_transport_live::live_registrar(run, Rc::new(handshake))
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use speedyspec_admin_contracts::RouteName;
    use speedyspec_rest_contracts::RestMethod;

    use super::*;

    #[test]
    fn origin_is_scheme_and_authority() {
        assert_eq!(
            origin_of("https://Example.com:8443/blog/?x#y").as_deref(),
            Some("https://Example.com:8443")
        );
        assert_eq!(
            origin_of("http://localhost/").as_deref(),
            Some("http://localhost")
        );
        assert_eq!(origin_of("/relative"), None);
    }

    fn frame() -> AdminCall {
        let headers = [
            ("x_ss_live", "1"),
            ("authorization", "Bearer t"),
            ("content_type", "application/json"),
            ("content_length", "999"),
        ];
        AdminCall {
            route: RouteName::new("ss-admin-api/live-frame").unwrap(),
            method: RestMethod::Post,
            path_params: BTreeMap::new(),
            query: BTreeMap::new(),
            body: Value::Null,
            user: None,
            headers: headers
                .iter()
                .map(|(k, v)| ((*k).to_owned(), vec![(*v).to_owned()]))
                .collect(),
            raw_body: b"[...]".to_vec(),
        }
    }

    #[test]
    fn request_carries_the_call_and_the_frame_headers() {
        let call = ResolvedCall {
            route: RouteName::new("ss-admin-api/translations").unwrap(),
            method: RestMethod::Get,
            path: "/ss-admin-api/v1/translations".to_owned(),
            query: BTreeMap::from([("domain".to_owned(), Value::from("wp-admin-site"))]),
            body: None,
        };
        let request = rest_request(&call, &frame());
        assert_eq!(request.path, "/ss-admin-api/v1/translations");
        assert_eq!(
            request.query_params.get("domain"),
            Some(&Value::from("wp-admin-site"))
        );
        assert_eq!(request.header("X-SS-Live"), Some("1"));
        assert_eq!(request.header("Authorization"), Some("Bearer t"));
        assert_eq!(request.header("Content-Length"), None);
        assert_eq!(request.header("Content-Type"), None);
        assert!(!request.json_body && request.body.is_empty());
    }

    #[test]
    fn request_body_is_json() {
        let call = ResolvedCall {
            route: RouteName::new("ss-admin-api/settings-update").unwrap(),
            method: RestMethod::Post,
            path: "/ss-admin-api/v1/settings".to_owned(),
            query: BTreeMap::new(),
            body: Some(Value::map([("blogname", Value::from("Hi"))])),
        };
        let request = rest_request(&call, &frame());
        assert!(request.json_body);
        assert_eq!(
            request.json_params.get("blogname"),
            Some(&Value::from("Hi"))
        );
        assert_eq!(request.body, br#"{"blogname":"Hi"}"#);
        assert_eq!(request.header("Content-Type"), Some("application/json"));
    }

    #[test]
    fn an_unbound_service_answers_500() {
        let call = ResolvedCall {
            route: RouteName::new("ss-admin-api/router").unwrap(),
            method: RestMethod::Get,
            path: "/ss-admin-api/v1/router".to_owned(),
            query: BTreeMap::new(),
            body: None,
        };
        let outcome = RestLiveDispatch::new(Rc::default()).dispatch(&call, &frame());
        assert_eq!(outcome.status, 500);
        assert_eq!(
            outcome.body.get("code"),
            Some(&Value::from("rest_unavailable"))
        );
    }
}

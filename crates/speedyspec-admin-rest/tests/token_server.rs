//! API token requests through the whole REST server: every route in `ss-admin-api/v1` is held to the token's scopes,
//! including one the admin route registry does not know (a plugin's `register_rest_route()` under the namespace,
//! served by the operation route table), and a token request never embeds (Ruling P53: tokens never authenticate
//! `wp/v2`, R10, so no linked resource is fetched as the token's user). Without a token both behave as before.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use speedyspec_admin::MemoryRouteRegistry;
use speedyspec_admin_contracts::{AdminRoute, RouteHandler, RouteName, RouteRegistry};
use speedyspec_admin_rest::{AdminRestRoutes, bind_operation_routes};
use speedyspec_container::Container;
use speedyspec_http::{Message, Method, Response, ServerRequestFactory};
use speedyspec_http_message::{HttpResponse, HttpServerRequest, MessageFactory};
use speedyspec_operation::{Operation, Registries, S};
use speedyspec_operation_contracts::{
    Caller, Category, Identity, OperationError, RawInput, RawOutput, Value,
};
use speedyspec_operation_dispatch::{OperationHandler, bind_handler};
use speedyspec_rest::{NoRestHooks, RestServer, RestTransport};
use speedyspec_rest_contracts::{RestBinding, RestLink, RestMethod, RestResponse};
use speedyspec_transport::{MemoryBindingStore, TransportRegistry};
use speedyspec_transport_contracts::{Authenticator, BindingStore};
use speedyspec_wp_tokens_contracts::{BlogScope, TokenAccess, TokenScope};

struct Everyone;
impl Identity for Everyone {
    fn can(&self, _: Option<u64>, _: &str, _: &[Value]) -> bool {
        true
    }
}

struct Auth;
impl Authenticator<HttpServerRequest> for Auth {
    fn authenticate(&self, _: &HttpServerRequest) -> Result<Caller, OperationError> {
        Ok(Caller::new(Some(7), "rest", Rc::new(Everyone)))
    }
}

/// A neutral handler answering `respond()` and counting its calls.
struct Answers {
    calls: Rc<Cell<u32>>,
    respond: fn() -> Value,
}

impl OperationHandler for Answers {
    fn handle(
        &self,
        _: Box<dyn std::any::Any>,
        _: &Caller,
    ) -> Result<Box<dyn std::any::Any>, OperationError> {
        Err(OperationError::new(
            "handler_not_neutral",
            Category::Internal,
            "neutral only",
        ))
    }
    fn neutral(&self) -> bool {
        true
    }
    fn handle_neutral(&self, _: &Value, _: &Caller) -> Result<Value, OperationError> {
        self.calls.set(self.calls.get() + 1);
        Ok((self.respond)())
    }
}

/// `settings/general`'s answer: data with an embeddable link to a `wp/v2` resource, as a full response.
fn general_with_link() -> Value {
    let body = Value::map([("ok", Value::Bool(true))]);
    let mut response = RestResponse::ok(body.clone());
    response.links.push(RestLink {
        rel: "author".into(),
        href: "http://x.test/wp-json/wp/v2/thing".into(),
        embeddable: true,
    });
    speedyspec_rest::answer(response);
    body
}

const GENERAL: &str = "ss-admin-api/settings-general";
const LEGACY: &str = "acme/legacy";
const THING: &str = "acme/thing";

struct World {
    server: RestServer,
    token: Rc<RefCell<Option<Vec<TokenScope>>>>,
    legacy_calls: Rc<Cell<u32>>,
    thing_calls: Rc<Cell<u32>>,
}

fn world() -> World {
    let routes = Rc::new(MemoryRouteRegistry::new());
    routes
        .register(AdminRoute {
            name: RouteName::new(GENERAL).unwrap(),
            route: "/settings/general".into(),
            methods: vec![RestMethod::Get],
            handler: RouteHandler::Operation(GENERAL.into()),
            capability: None,
            hooks: vec![],
        })
        .unwrap();
    let r = Registries::new();
    for name in [GENERAL, LEGACY, THING] {
        r.register_operation(
            Operation::query(name)
                .input::<RawInput>(S::object([]))
                .output::<RawOutput>(S::any())
                .public()
                .build()
                .unwrap(),
        )
        .unwrap();
    }
    r.close().unwrap();
    let r = Rc::new(r);
    let container = Rc::new(Container::new());
    let general_calls = Rc::new(Cell::new(0));
    let legacy_calls = Rc::new(Cell::new(0));
    let thing_calls = Rc::new(Cell::new(0));
    for (name, calls, respond) in [
        (GENERAL, general_calls, general_with_link as fn() -> Value),
        (LEGACY, legacy_calls.clone(), || {
            Value::map([("legacy", Value::Bool(true))])
        }),
        (THING, thing_calls.clone(), || {
            Value::map([("id", Value::Int(1))])
        }),
    ] {
        let handler: Rc<dyn OperationHandler> = Rc::new(Answers { calls, respond });
        bind_handler(&container, name, move |_, _| Ok(handler.clone()));
    }
    let bindings = Rc::new(MemoryBindingStore::new());
    bind_operation_routes(routes.as_ref(), bindings.as_ref(), true);
    // A plugin's route under the admin namespace, and a `wp/v2` resource: neither is an admin route.
    for (operation, namespace, route) in [
        (LEGACY, "ss-admin-api/v1", "/legacy"),
        (THING, "wp/v2", "/thing"),
    ] {
        let binding = RestBinding {
            namespace: namespace.into(),
            route: route.into(),
            methods: vec![RestMethod::Get],
        };
        bindings.bind(operation, speedyspec_rest::REST, binding.to_value());
    }
    let transports = TransportRegistry::new(bindings);
    transports
        .install(Rc::new(RestTransport::new(r.clone())))
        .unwrap();
    let exposure = Rc::new(transports.expose(&r).unwrap());
    let token: Rc<RefCell<Option<Vec<TokenScope>>>> = Rc::new(RefCell::new(None));
    let scopes = token.clone();
    let registry: Rc<dyn RouteRegistry> = routes;
    let server = RestServer::new(
        container,
        r,
        exposure,
        Rc::new(NoRestHooks),
        Rc::new(Auth),
        "http://x.test/wp-json",
    )
    .with_native_routes(Rc::new(
        AdminRestRoutes::new(registry, true)
            .with_token_scopes(Rc::new(move || scopes.borrow().clone())),
    ));
    World {
        server,
        token,
        legacy_calls,
        thing_calls,
    }
}

impl World {
    fn get(&self, path: &str) -> HttpResponse {
        let request = MessageFactory
            .create_server_request(Method::Get, &format!("http://x.test/wp-json{path}"), vec![])
            .unwrap();
        self.server.serve(&request).expect("a REST request")
    }

    fn as_token(&self, routes: &[&str]) {
        *self.token.borrow_mut() = Some(vec![
            TokenScope::new(
                routes.iter().map(|r| (*r).to_owned()).collect(),
                TokenAccess::Write,
                BlogScope::All,
            )
            .unwrap(),
        ]);
    }
}

fn json_of(response: &HttpResponse) -> serde_json::Value {
    let body = response.body().borrow_mut().read_all().unwrap();
    serde_json::from_slice(&body).unwrap_or(serde_json::Value::Null)
}

#[test]
fn a_route_under_the_namespace_that_is_not_an_admin_route_is_refused_to_a_token() {
    let w = world();
    // Without a token: served as before.
    let response = w.get("/ss-admin-api/v1/legacy");
    assert_eq!(response.status().as_u16(), 200);
    assert_eq!(json_of(&response), serde_json::json!({"legacy": true}));
    assert_eq!(w.legacy_calls.get(), 1);
    // With any token, even one whose patterns cover everything: no admin route is named, so no scope can allow it.
    for routes in [&["ss-admin-api/settings-*"][..], &["*"][..]] {
        w.as_token(routes);
        for path in [
            "/ss-admin-api/v1/legacy",
            "/SS-Admin-API/v1/legacy",
            "/ss-admin-api/v1/nothing-here",
        ] {
            let response = w.get(path);
            assert_eq!(response.status().as_u16(), 403, "{routes:?} {path}");
            assert_eq!(json_of(&response)["code"], "ss_admin_token_scope");
        }
    }
    assert_eq!(
        w.legacy_calls.get(),
        1,
        "the legacy route never ran for a token"
    );
}

#[test]
fn the_namespace_index_stays_open_to_a_token() {
    let w = world();
    w.as_token(&["ss-admin-api/settings-*"]);
    let response = w.get("/ss-admin-api/v1");
    assert_eq!(response.status().as_u16(), 200);
    assert_eq!(json_of(&response)["namespace"], "ss-admin-api/v1");
}

#[test]
fn a_token_request_never_embeds() {
    let w = world();
    // Without a token, `_embed` fetches the linked resource.
    let plain = json_of(&w.get("/ss-admin-api/v1/settings/general?_embed=1"));
    assert_eq!(plain["_embedded"]["author"][0]["id"], 1, "{plain}");
    assert_eq!(w.thing_calls.get(), 1);
    // With a token, the answer carries its links and nothing embedded, and the resource is never fetched.
    w.as_token(&["ss-admin-api/settings-*"]);
    for query in ["?_embed=1", "?_embed", "?_embed=author"] {
        let token = json_of(&w.get(&format!("/ss-admin-api/v1/settings/general{query}")));
        assert_eq!(token["ok"], true, "{query}: {token}");
        assert!(token.get("_embedded").is_none(), "{query}: {token}");
        assert_eq!(
            token["_links"]["author"][0]["href"],
            "http://x.test/wp-json/wp/v2/thing"
        );
    }
    assert_eq!(w.thing_calls.get(), 1, "no wp/v2 fetch as the token's user");
}

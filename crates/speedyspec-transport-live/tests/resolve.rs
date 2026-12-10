use std::collections::BTreeMap;
use std::rc::Rc;

use speedyspec_admin::MemoryRouteRegistry;
use speedyspec_admin_contracts::{
    AdminCall, AdminError, AdminReply, AdminRoute, PlainRouteHandler, RouteHandler, RouteName,
    RouteRegistry,
};
use speedyspec_live_contracts::{LiveParams, RpcCall, RpcError, RpcId, codes};
use speedyspec_operation_contracts::Value;
use speedyspec_rest_contracts::RestMethod;
use speedyspec_transport_live::CallResolver;

struct Nop;
impl PlainRouteHandler for Nop {
    fn handle(&self, _: &AdminCall) -> Result<AdminReply, AdminError> {
        Ok(AdminReply::ok(Value::Null))
    }
}

fn route(name: &str, pattern: &str, methods: Vec<RestMethod>) -> AdminRoute {
    AdminRoute {
        name: RouteName::new(name).unwrap(),
        route: pattern.into(),
        methods,
        handler: RouteHandler::Plain(Rc::new(Nop)),
        capability: None,
        hooks: Vec::new(),
    }
}

fn resolver() -> CallResolver {
    resolver_with(Vec::new())
}

fn resolver_with(extra: Vec<AdminRoute>) -> CallResolver {
    let routes = MemoryRouteRegistry::new();
    for r in extra.into_iter().chain([
        route(
            "ss-admin-api/session",
            "/session",
            vec![RestMethod::Get, RestMethod::Delete],
        ),
        route(
            "ss-admin-api/settings-update",
            "/settings/(?P<page>[^/]+)",
            vec![RestMethod::Post],
        ),
        route(
            "ss-admin-api/term",
            "/terms/(?P<id>\\d+)",
            vec![RestMethod::Get],
        ),
        route("ss-admin-api/live", "/live", vec![RestMethod::Get]),
        route("ss-admin-api/live-frame", "/live", vec![RestMethod::Post]),
    ]) {
        routes.register(r).unwrap();
    }
    CallResolver::new(Rc::new(routes))
}

fn call(method: &str, params: LiveParams) -> RpcCall {
    RpcCall {
        id: Some(RpcId::Number(1)),
        method: method.into(),
        params,
    }
}

fn path(pairs: &[(&str, &str)]) -> LiveParams {
    LiveParams {
        path: pairs
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect::<BTreeMap<_, _>>(),
        ..LiveParams::default()
    }
}

fn reason(err: &RpcError) -> Option<&str> {
    match err.data.as_ref()?.get("reason")? {
        Value::String(s) => Some(s),
        _ => None,
    }
}

#[test]
fn a_single_method_route_needs_no_method() {
    let resolved = resolver()
        .resolve(&call(
            "ss-admin-api/settings-update",
            path(&[("page", "general")]),
        ))
        .unwrap();
    assert_eq!(resolved.method, RestMethod::Post);
    assert_eq!(resolved.path, "/ss-admin-api/v1/settings/general");
    assert_eq!(resolved.route.as_str(), "ss-admin-api/settings-update");
}

#[test]
fn a_route_with_several_methods_needs_one() {
    let err = resolver()
        .resolve(&call("ss-admin-api/session", LiveParams::default()))
        .unwrap_err();
    assert_eq!(err.code, codes::INVALID_PARAMS);
    assert_eq!(reason(&err), Some("method"));
    let params = LiveParams {
        method: Some(RestMethod::Delete),
        ..LiveParams::default()
    };
    let resolved = resolver()
        .resolve(&call("ss-admin-api/session", params))
        .unwrap();
    assert_eq!(resolved.method, RestMethod::Delete);
    assert_eq!(resolved.path, "/ss-admin-api/v1/session");
}

#[test]
fn a_method_the_route_does_not_take_is_invalid() {
    let params = LiveParams {
        method: Some(RestMethod::Delete),
        ..path(&[("page", "x")])
    };
    let err = resolver()
        .resolve(&call("ss-admin-api/settings-update", params))
        .unwrap_err();
    assert_eq!(err.code, codes::INVALID_PARAMS);
}

#[test]
fn unknown_routes_and_the_live_routes_are_not_found() {
    for name in [
        "ss-admin-api/nope",
        "ss-admin-api/live",
        "ss-admin-api/live-frame",
        "not a route",
    ] {
        let err = resolver()
            .resolve(&call(name, LiveParams::default()))
            .unwrap_err();
        assert_eq!(err.code, codes::METHOD_NOT_FOUND, "{name}");
    }
}

#[test]
fn bad_path_values_are_refused() {
    for (route_name, key, value) in [
        ("ss-admin-api/term", "id", "abc"),
        ("ss-admin-api/settings-update", "page", "a/b"),
        ("ss-admin-api/settings-update", "page", "%2e%2e"),
        ("ss-admin-api/settings-update", "page", ""),
        ("ss-admin-api/settings-update", "page", "a?b"),
        ("ss-admin-api/settings-update", "page", "a#b"),
    ] {
        let err = resolver()
            .resolve(&call(route_name, path(&[(key, value)])))
            .unwrap_err();
        assert_eq!(err.code, codes::INVALID_PARAMS, "{value}");
        assert_eq!(reason(&err), Some("path"), "{value}");
    }
}

#[test]
fn a_missing_path_name_is_refused() {
    let err = resolver()
        .resolve(&call("ss-admin-api/term", LiveParams::default()))
        .unwrap_err();
    assert_eq!(reason(&err), Some("path"));
}

#[test]
fn a_numeric_path_parameter_resolves() {
    let resolved = resolver()
        .resolve(&call("ss-admin-api/term", path(&[("id", "12")])))
        .unwrap();
    assert_eq!(resolved.path, "/ss-admin-api/v1/terms/12");
}

#[test]
fn query_and_body_ride_along() {
    let mut params = path(&[("page", "general")]);
    params.query.insert("a".into(), Value::from("1"));
    params.body = Some(Value::map([("k", Value::from("v"))]));
    let resolved = resolver()
        .resolve(&call("ss-admin-api/settings-update", params))
        .unwrap();
    assert_eq!(resolved.query.get("a"), Some(&Value::from("1")));
    assert_eq!(
        resolved.body.as_ref().and_then(|b| b.get("k")),
        Some(&Value::from("v"))
    );
}

const HUB: &str = "0b4f3c1e-7a52-4d0e-9a7b-5d8e2f61c9a4";

fn session_on(site: Option<&str>) -> RpcCall {
    call(
        "ss-admin-api/session",
        LiveParams {
            method: Some(RestMethod::Get),
            site: site.map(str::to_owned),
            ..LiveParams::default()
        },
    )
}

#[test]
fn another_site_is_refused_until_members_route_live() {
    let err = resolver()
        .with_hub(Some(HUB.into()))
        .resolve(&session_on(Some("2")))
        .unwrap_err();
    assert_eq!(err.code, codes::INVALID_PARAMS);
    assert_eq!(reason(&err), Some("site"));
}

#[test]
fn the_hub_and_no_site_are_accepted() {
    let resolver = resolver().with_hub(Some(HUB.into()));
    for site in [None, Some(HUB)] {
        let resolved = resolver.resolve(&session_on(site)).unwrap();
        assert_eq!(resolved.path, "/ss-admin-api/v1/session", "{site:?}");
    }
}

#[test]
fn without_a_hub_id_any_named_site_is_refused() {
    let err = resolver().resolve(&session_on(Some(HUB))).unwrap_err();
    assert_eq!(reason(&err), Some("site"));
    assert!(resolver().resolve(&session_on(None)).is_ok());
}

fn get(name: &str, pattern: &str) -> AdminRoute {
    route(name, pattern, vec![RestMethod::Get])
}

#[test]
fn a_nested_group_is_filled_whole() {
    let r = resolver_with(vec![get("ss-admin-api/nested", "/n/(?P<x>(a|b))")]);
    let resolved = r
        .resolve(&call("ss-admin-api/nested", path(&[("x", "a")])))
        .unwrap();
    assert_eq!(resolved.path, "/ss-admin-api/v1/n/a");
    let err = r
        .resolve(&call("ss-admin-api/nested", path(&[("x", "c")])))
        .unwrap_err();
    assert_eq!(reason(&err), Some("path"));
}

#[test]
fn a_class_holding_a_paren_does_not_end_the_group() {
    let r = resolver_with(vec![get("ss-admin-api/class", "/c/(?P<x>[^)]+)/tail")]);
    let resolved = r
        .resolve(&call("ss-admin-api/class", path(&[("x", "a")])))
        .unwrap();
    assert_eq!(resolved.path, "/ss-admin-api/v1/c/a/tail");
    let err = r
        .resolve(&call("ss-admin-api/class", path(&[("x", "a)")])))
        .unwrap_err();
    assert_eq!(reason(&err), Some("path"));
}

#[test]
fn an_escaped_paren_is_a_literal_in_the_path() {
    let r = resolver_with(vec![get("ss-admin-api/escaped", "/e\\(x\\)/(?P<x>\\d+)")]);
    let resolved = r
        .resolve(&call("ss-admin-api/escaped", path(&[("x", "5")])))
        .unwrap();
    assert_eq!(resolved.path, "/ss-admin-api/v1/e(x)/5");
}

#[test]
fn an_overlapping_earlier_route_refuses_the_call() {
    let r = resolver_with(vec![
        get("ss-admin-api/general", "/settings-x/general"),
        get("ss-admin-api/page", "/settings-x/(?P<page>[^/]+)"),
    ]);
    let err = r
        .resolve(&call("ss-admin-api/page", path(&[("page", "general")])))
        .unwrap_err();
    assert_eq!(err.code, codes::INVALID_PARAMS);
    assert_eq!(reason(&err), Some("path"));
    let resolved = r
        .resolve(&call("ss-admin-api/page", path(&[("page", "other")])))
        .unwrap();
    assert_eq!(resolved.route.as_str(), "ss-admin-api/page");
}

//! The admin router: routes under ss-admin-api/v1 match by method and pattern, case-insensitively and with an
//! optional trailing slash; re-registering a name replaces the route; bad patterns are refused.

use std::rc::Rc;

use speedyspec_admin::{AdminRouter, MemoryRouteRegistry};
use speedyspec_admin_contracts::{
    AdminCall, AdminError, AdminReply, AdminRoute, PlainRouteHandler, RouteHandler, RouteName,
    RouteRegistry,
};
use speedyspec_operation_contracts::Value;
use speedyspec_rest_contracts::RestMethod;

struct Nothing;
impl PlainRouteHandler for Nothing {
    fn handle(&self, _: &AdminCall) -> Result<AdminReply, AdminError> {
        Ok(AdminReply::ok(Value::Null))
    }
}

fn route(name: &str, pattern: &str, methods: &[RestMethod]) -> AdminRoute {
    AdminRoute {
        name: RouteName::new(name).unwrap(),
        route: pattern.into(),
        methods: methods.to_vec(),
        handler: RouteHandler::Plain(Rc::new(Nothing)),
        capability: None,
        hooks: vec![],
    }
}

fn router(routes: &[AdminRoute]) -> (Rc<MemoryRouteRegistry>, AdminRouter) {
    let registry = Rc::new(MemoryRouteRegistry::new());
    for r in routes {
        registry.register(r.clone()).unwrap();
    }
    let router = AdminRouter::new(registry.clone());
    (registry, router)
}

#[test]
fn matches_with_params() {
    let (_, router) = router(&[route(
        "ss-admin-api/term",
        r"/terms/(?P<id>\d+)",
        &[RestMethod::Get],
    )]);
    let found = router
        .find(RestMethod::Get, "/ss-admin-api/v1/terms/12")
        .unwrap();
    assert_eq!(found.route.name.as_str(), "ss-admin-api/term");
    assert_eq!(found.path_params.get("id"), Some(&Value::from("12")));
}

#[test]
fn rejects_non_digit() {
    let (_, router) = router(&[route(
        "ss-admin-api/term",
        r"/terms/(?P<id>\d+)",
        &[RestMethod::Get],
    )]);
    assert!(
        router
            .find(RestMethod::Get, "/ss-admin-api/v1/terms/abc")
            .is_none()
    );
}

#[test]
fn case_insensitive_and_trailing_slash() {
    let (_, router) = router(&[route(
        "ss-admin-api/term",
        r"/terms/(?P<id>\d+)",
        &[RestMethod::Get],
    )]);
    assert!(
        router
            .find(RestMethod::Get, "/SS-ADMIN-API/v1/terms/12/")
            .is_some()
    );
}

#[test]
fn method_mismatch_is_none() {
    let (_, router) = router(&[route(
        "ss-admin-api/term",
        r"/terms/(?P<id>\d+)",
        &[RestMethod::Get],
    )]);
    assert!(
        router
            .find(RestMethod::Post, "/ss-admin-api/v1/terms/12")
            .is_none()
    );
}

#[test]
fn head_matches_get() {
    let (_, router) = router(&[route("ss-admin-api/router", "/router", &[RestMethod::Get])]);
    assert!(
        router
            .find(RestMethod::Head, "/ss-admin-api/v1/router")
            .is_some()
    );
}

#[test]
fn re_register_replaces() {
    let (registry, router) = router(&[route("ss-admin-api/x", "/a", &[RestMethod::Get])]);
    assert!(router.find(RestMethod::Get, "/ss-admin-api/v1/a").is_some());
    registry
        .register(route("ss-admin-api/x", "/b", &[RestMethod::Get]))
        .unwrap();
    assert!(router.find(RestMethod::Get, "/ss-admin-api/v1/a").is_none());
    assert!(router.find(RestMethod::Get, "/ss-admin-api/v1/b").is_some());
    assert_eq!(registry.routes().len(), 1);
}

#[test]
fn unregister_removes() {
    let (registry, router) = router(&[route("ss-admin-api/x", "/a", &[RestMethod::Get])]);
    assert!(registry.unregister(&RouteName::new("ss-admin-api/x").unwrap()));
    assert!(router.find(RestMethod::Get, "/ss-admin-api/v1/a").is_none());
}

#[test]
fn bad_regex_refused() {
    let registry = MemoryRouteRegistry::new();
    let err = registry
        .register(route("ss-admin-api/x", "/(", &[RestMethod::Get]))
        .unwrap_err();
    assert!(matches!(err, AdminError::InvalidRoute(_)), "{err:?}");
    let err = registry
        .register(route("ss-admin-api/y", "no-slash", &[RestMethod::Get]))
        .unwrap_err();
    assert!(matches!(err, AdminError::InvalidRoute(_)), "{err:?}");
}

#[test]
fn other_namespace_ignored() {
    let (_, router) = router(&[route(
        "ss-admin-api/term",
        r"/terms/(?P<id>\d+)",
        &[RestMethod::Get],
    )]);
    assert!(router.find(RestMethod::Get, "/wp/v2/terms/12").is_none());
    assert!(
        router
            .find(RestMethod::Get, "/wp-admin/v1/terms/12")
            .is_none()
    );
}

#[test]
fn generation_bumps() {
    let registry = MemoryRouteRegistry::new();
    let start = registry.generation();
    registry
        .register(route("ss-admin-api/x", "/a", &[RestMethod::Get]))
        .unwrap();
    assert!(registry.generation() > start);
}

#[test]
fn digit_class_is_ascii() {
    let (_, router) = router(&[route(
        "ss-admin-api/term",
        r"/terms/(?P<id>\d+)",
        &[RestMethod::Get],
    )]);
    assert!(
        router
            .find(RestMethod::Get, "/ss-admin-api/v1/terms/\u{661}\u{662}")
            .is_none()
    );
    assert!(
        router
            .find(RestMethod::Get, "/ss-admin-api/v1/terms/12")
            .is_some()
    );
}

#[test]
fn word_class_is_ascii() {
    let (_, router) = router(&[route(
        "ss-admin-api/word",
        r"/words/(?P<w>\w+)",
        &[RestMethod::Get],
    )]);
    assert!(
        router
            .find(RestMethod::Get, "/ss-admin-api/v1/words/caf\u{e9}")
            .is_none()
    );
    assert!(
        router
            .find(RestMethod::Get, "/ss-admin-api/v1/words/cafe_1")
            .is_some()
    );
}

#[test]
fn case_fold_is_ascii() {
    let (_, router) = router(&[
        route(
            "ss-admin-api/terms",
            r"/terms/(?P<id>\d+)",
            &[RestMethod::Get],
        ),
        route("ss-admin-api/kilo", "/kilo", &[RestMethod::Get]),
    ]);
    assert!(
        router
            .find(RestMethod::Get, "/SS-ADMIN-API/v1/TERMS/12")
            .is_some()
    );
    assert!(
        router
            .find(RestMethod::Get, "/ss-admin-api/v1/KILO")
            .is_some()
    );
    // U+212A KELVIN SIGN folds to `k` under Unicode case folding, not under PCRE's ASCII folding.
    assert!(
        router
            .find(RestMethod::Get, "/ss-admin-api/v1/\u{212a}ilo")
            .is_none()
    );
    // U+017F LATIN SMALL LETTER LONG S folds to `s`.
    assert!(
        router
            .find(RestMethod::Get, "/ss-admin-api/v1/term\u{17f}/12")
            .is_none()
    );
}

#[test]
fn non_slash_class_routes_compile() {
    let (registry, router) = router(&[route(
        "ss-admin-api/screen",
        "/screens/(?P<page>[^/]+)",
        &[RestMethod::Get],
    )]);
    assert_eq!(registry.routes().len(), 1);
    let found = router
        .find(RestMethod::Get, "/ss-admin-api/v1/screens/edit.php")
        .unwrap();
    assert_eq!(
        found.path_params.get("page"),
        Some(&Value::from("edit.php"))
    );
    assert!(
        router
            .find(RestMethod::Get, "/ss-admin-api/v1/screens/a/b")
            .is_none()
    );
}

#[test]
fn multibyte_segments_are_captured_whole() {
    let (_, router) = router(&[route(
        "ss-admin-api/screen",
        "/screens/(?P<page>[^/]+)",
        &[RestMethod::Get],
    )]);
    let found = router
        .find(RestMethod::Get, "/ss-admin-api/v1/screens/caf\u{e9}")
        .unwrap();
    assert_eq!(
        found.path_params.get("page"),
        Some(&Value::from("caf\u{e9}"))
    );
}

//! Every Dashboard route's start: its arguments, then `check_dashboard()` (or Quick Draft's check), as the reference's
//! `test_logged_out_is_401`, `test_capability_of_each_context`, `test_no_network_or_user_admin_on_a_single_site` and
//! `test_unregistered_dashboard_is_404`. And `_wp_admin_dashboard_path()`.

mod support;

use std::rc::Rc;

use speedyspec_admin::{MemoryPageRegistry, MemoryRouteRegistry};
use speedyspec_admin_contracts::{
    AdminError, AdminPath, AdminReply, PageCapabilityFilter, PageRegistry, RouteHandler,
    RouteRegistry,
};
use speedyspec_admin_dashboard::text::dashboard_path;
use speedyspec_admin_dashboard::{
    DASHBOARD, EVENTS, NEWS, QUICK_DRAFT, dashboard_operations, dashboard_registrar,
};
use speedyspec_operation_contracts::Value;
use speedyspec_rest_contracts::RestMethod;
use support::fakes::{World, call, dashboard_page, post_type, s};

/// A world with the site Dashboard registered (`read`), and on a multisite the network (`manage_network`) and user
/// (`exist`) ones, as core registers them; `post` registered with its own capabilities.
fn world(multisite: bool, caps: &[&str]) -> Rc<World> {
    let world = World::with_types();
    world.multisite.set(multisite);
    world.identity.allow(caps);
    for (path, cap) in [
        ("index.php", "read"),
        ("network/index.php", "manage_network"),
        ("user/index.php", "exist"),
    ] {
        world
            .pages
            .register(dashboard_page(path, cap, None))
            .unwrap();
    }
    world.bind(&["dashboard", "community-events", "feeds", "happy-checks"]);
    Rc::new(world)
}

/// The five route-method pairs: the route's name and method.
const PAIRS: [(&str, RestMethod); 5] = [
    (DASHBOARD, RestMethod::Get),
    (QUICK_DRAFT, RestMethod::Post),
    (EVENTS, RestMethod::Get),
    (EVENTS, RestMethod::Post),
    (NEWS, RestMethod::Get),
];

/// Runs `name` by `method` with `query` and `body`, as `user`: an operation's handler from
/// [`dashboard_operations`], the plain route's from the registrar.
fn run(
    world: &Rc<World>,
    name: &str,
    method: RestMethod,
    query: &[(&str, Value)],
    body: Value,
    user: Option<u64>,
) -> Result<AdminReply, AdminError> {
    let (pages, routes) = (MemoryPageRegistry::new(), MemoryRouteRegistry::new());
    dashboard_registrar(world.factory())(&pages, &routes);
    let route = routes
        .routes()
        .into_iter()
        .find(|r| r.name.as_str() == name && r.methods.contains(&method))
        .unwrap_or_else(|| panic!("the route {name} {method:?}"));
    let handler = match route.handler {
        RouteHandler::Plain(handler) => handler,
        RouteHandler::Operation(_) => {
            dashboard_operations(world.factory())
                .into_iter()
                .find(|o| o.spec.name.as_str() == name)
                .unwrap_or_else(|| panic!("the operation {name}"))
                .handler
        }
    };
    let mut request = call(body, query, &[]);
    request.method = method;
    request.user = user;
    handler.handle(&request)
}

/// The body each pair needs to pass its arguments: a search names a city.
fn body(name: &str, method: RestMethod) -> Value {
    if name == EVENTS && method == RestMethod::Post {
        Value::map([("location", s("Paris"))])
    } else {
        Value::map(Vec::<(&str, Value)>::new())
    }
}

/// `name` by `method` in `context`, as user 1.
fn run_in(
    world: &Rc<World>,
    name: &str,
    method: RestMethod,
    context: Option<&str>,
) -> Result<AdminReply, AdminError> {
    let query: Vec<(&str, Value)> = context.map(|c| ("context", s(c))).into_iter().collect();
    run(world, name, method, &query, body(name, method), Some(1))
}

fn assert_error(result: Result<AdminReply, AdminError>, code: &str, message: &str, status: u16) {
    match result {
        Err(AdminError::Handler {
            code: got,
            message: said,
            status: was,
        }) => {
            assert_eq!((got.as_str(), said.as_str(), was), (code, message, status));
        }
        other => panic!("expected {code}, got {other:?}"),
    }
}

/// The permission check passed: the Dashboard and `dashboard/events` answer their data, Quick Draft 501 `posts` (the
/// post query is not bound here).
fn assert_passed(result: Result<AdminReply, AdminError>) {
    match result {
        Ok(reply) => assert_eq!(reply.status, 200),
        Err(AdminError::Unavailable { area }) => {
            assert!(area == "dashboard" || area == "posts", "{area}")
        }
        other => panic!("expected the check to pass, got {other:?}"),
    }
}

fn forbidden(result: Result<AdminReply, AdminError>) {
    assert_error(
        result,
        "rest_forbidden",
        "Sorry, you are not allowed to access this page.",
        403,
    );
}

fn not_found(result: Result<AdminReply, AdminError>) {
    assert_error(
        result,
        "rest_admin_page_not_found",
        "The admin page does not exist.",
        404,
    );
}

#[test]
fn signed_out_401_every_endpoint() {
    for (name, method) in PAIRS {
        let world = world(true, &["read", "edit_posts"]);
        let result = run(&world, name, method, &[], body(name, method), None);
        assert_error(
            result,
            "rest_not_logged_in",
            "You are not currently logged in.",
            401,
        );
        assert!(world.identity.checked().is_empty(), "{name} {method:?}");
        assert!(
            world.dashboard_calls.borrow().is_empty(),
            "{name} {method:?}: {:?}",
            world.dashboard_calls.borrow()
        );
        assert_eq!(world.fired(), ["define_admin_context"], "{name} {method:?}");
    }
}

#[test]
fn no_role_user_site_403() {
    for (name, method) in PAIRS {
        let world = world(false, &[]);
        forbidden(run_in(&world, name, method, None));
    }
}

#[test]
fn subscriber_site_passes() {
    for (name, method) in [
        (DASHBOARD, RestMethod::Get),
        (EVENTS, RestMethod::Get),
        (EVENTS, RestMethod::Post),
        (NEWS, RestMethod::Get),
    ] {
        let world = world(false, &["read"]);
        assert_passed(run_in(&world, name, method, Some("site")));
        // The Dashboard's parts check their own capabilities after the route's.
        let checked = world.identity.checked();
        if name == DASHBOARD {
            assert_eq!(checked.first().map(String::as_str), Some("read"));
        } else {
            assert_eq!(checked, ["read"], "{name} {method:?}");
        }
        // The Dashboard sets its screen up once the check passed.
        if name == DASHBOARD {
            assert!(
                world
                    .dashboard_calls
                    .borrow()
                    .contains(&"setup.set_up:site".to_owned())
            );
        }
    }
}

#[test]
fn network_single_site_404() {
    let world = world(false, &["read", "manage_network", "exist"]);
    not_found(run_in(&world, DASHBOARD, RestMethod::Get, Some("network")));
    assert!(world.identity.checked().is_empty());
}

#[test]
fn user_single_site_404() {
    let world = world(false, &["read", "manage_network", "exist"]);
    not_found(run_in(&world, NEWS, RestMethod::Get, Some("user")));
    assert!(world.identity.checked().is_empty());
}

#[test]
fn network_multisite_without_manage_network_403() {
    let world = world(true, &["read", "exist"]);
    forbidden(run_in(&world, DASHBOARD, RestMethod::Get, Some("network")));
    assert_eq!(world.identity.checked(), ["manage_network"]);
}

#[test]
fn user_multisite_exist_passes() {
    let world = world(true, &["exist"]);
    assert_passed(run_in(&world, EVENTS, RestMethod::Get, Some("user")));
    assert_eq!(world.identity.checked(), ["exist"]);
}

#[test]
fn unregistered_index_404() {
    let world = world(false, &["read"]);
    world
        .pages
        .unregister(&AdminPath::new("index.php").unwrap());
    not_found(run_in(&world, DASHBOARD, RestMethod::Get, None));
    assert!(world.identity.checked().is_empty());
}

#[test]
fn capability_callback_used() {
    let world = world(false, &["read"]);
    *world.helpers.page_capability.borrow_mut() = Some("edit_posts".to_owned());
    forbidden(run_in(&world, DASHBOARD, RestMethod::Get, None));
    assert_eq!(world.identity.checked(), ["edit_posts"]);
}

/// The page's own `capability_callback` decides when the helpers answer through it.
#[test]
fn page_capability_filter_decides() {
    struct Editors;
    impl PageCapabilityFilter for Editors {
        fn capability(&self, _: &str) -> String {
            "edit_posts".to_owned()
        }
    }
    let world = world(false, &["read"]);
    world
        .pages
        .register(dashboard_page("index.php", "read", Some(Rc::new(Editors))))
        .unwrap();
    forbidden(run_in(&world, NEWS, RestMethod::Get, None));
    assert_eq!(world.identity.checked(), ["edit_posts"]);
}

#[test]
fn context_acme_400_before_401() {
    for (name, method) in PAIRS {
        if name == QUICK_DRAFT {
            continue;
        }
        let world = world(true, &[]);
        let reply = run(
            &world,
            name,
            method,
            &[("context", s("acme"))],
            body(name, method),
            None,
        )
        .unwrap_or_else(|e| panic!("{name} {method:?}: {e:?}"));
        assert_eq!(reply.status, 400);
        let body = &reply.body;
        assert_eq!(body.get("code"), Some(&s("rest_invalid_param")));
        assert_eq!(
            body.get("message"),
            Some(&s("Invalid parameter(s): context"))
        );
        let data = body.get("data").unwrap();
        assert_eq!(
            data.get("params").and_then(|p| p.get("context")),
            Some(&s("context is not one of site, network, and user."))
        );
        assert_eq!(
            data.get("details")
                .and_then(|d| d.get("context"))
                .and_then(|c| c.get("code")),
            Some(&s("rest_not_in_enum"))
        );
        assert!(world.identity.checked().is_empty());
    }
}

#[test]
fn search_without_location_400() {
    let world = world(false, &["read"]);
    let reply = run(
        &world,
        EVENTS,
        RestMethod::Post,
        &[],
        Value::map(Vec::<(&str, Value)>::new()),
        None,
    )
    .unwrap();
    assert_eq!(reply.status, 400);
    assert_eq!(
        reply.body.get("code"),
        Some(&s("rest_missing_callback_param"))
    );
    assert_eq!(
        reply.body.get("message"),
        Some(&s("Missing parameter(s): location"))
    );
}

#[test]
fn quick_draft_negative_post_id_400() {
    let world = world(false, &["read", "edit_posts"]);
    let reply = run(
        &world,
        QUICK_DRAFT,
        RestMethod::Post,
        &[],
        Value::map([("postId", Value::Int(-1))]),
        Some(1),
    )
    .unwrap();
    assert_eq!(reply.status, 400);
    let detail = reply
        .body
        .get("data")
        .and_then(|d| d.get("details"))
        .and_then(|d| d.get("postId"))
        .cloned()
        .unwrap();
    assert_eq!(detail.get("code"), Some(&s("rest_out_of_bounds")));
    assert_eq!(
        detail.get("message"),
        Some(&s("postId must be greater than or equal to 0"))
    );
}

#[test]
fn quick_draft_ignores_context_arg() {
    let world = world(false, &["read", "edit_posts"]);
    assert_passed(run_in(
        &world,
        QUICK_DRAFT,
        RestMethod::Post,
        Some("network"),
    ));
    assert_eq!(world.identity.checked(), ["read", "edit_posts"]);
    // The flags still read the raw context.
    assert_eq!(
        *world.helpers.admin_contexts.borrow(),
        [Some("network".to_owned())]
    );
}

#[test]
fn quick_draft_subscriber_403_rest_cannot_create() {
    let world = world(false, &["read"]);
    assert_error(
        run_in(&world, QUICK_DRAFT, RestMethod::Post, None),
        "rest_cannot_create",
        "Sorry, you are not allowed to create posts as this user.",
        403,
    );
    assert_eq!(world.identity.checked(), ["read", "edit_posts"]);
}

/// The `post` type's own `create_posts` is asked, not `edit_posts`.
#[test]
fn quick_draft_asks_the_type_create_posts() {
    let world = World::with_types();
    world.identity.allow(&["read", "create_posts_cap"]);
    world
        .pages
        .register(dashboard_page("index.php", "read", None))
        .unwrap();
    let mut post = post_type("post", "edit_posts");
    post.caps
        .insert("create_posts".to_owned(), "create_posts_cap".to_owned());
    world.helpers.types.borrow_mut()[0] = post;
    let world = Rc::new(world);
    assert_passed(run_in(&world, QUICK_DRAFT, RestMethod::Post, None));
    assert_eq!(world.identity.checked(), ["read", "create_posts_cap"]);
}

/// The admin context flags are set first, from the raw context: the query's, or a form body's over it; a JSON
/// body's is not read (it is not in `$_POST`).
#[test]
fn admin_context_flags_read_the_raw_context() {
    let world = world(true, &["read", "manage_network"]);
    run_in(&world, NEWS, RestMethod::Get, Some("network")).unwrap();
    run_in(&world, DASHBOARD, RestMethod::Get, None).unwrap();
    let json = Value::map([("context", s("user")), ("location", s("Paris"))]);
    run(
        &world,
        EVENTS,
        RestMethod::Post,
        &[("context", s("network"))],
        json.clone(),
        Some(1),
    )
    .unwrap_err();
    let (pages, routes) = (MemoryPageRegistry::new(), MemoryRouteRegistry::new());
    dashboard_registrar(world.factory())(&pages, &routes);
    let RouteHandler::Plain(events) = routes
        .routes()
        .into_iter()
        .find(|r| r.name.as_str() == EVENTS)
        .unwrap()
        .handler
    else {
        panic!("events is plain");
    };
    let mut form = call(json, &[("context", s("network"))], &[]);
    form.headers.insert(
        "content_type".to_owned(),
        vec!["application/x-www-form-urlencoded".to_owned()],
    );
    events.handle(&form).unwrap_err();
    assert_eq!(
        *world.helpers.admin_contexts.borrow(),
        [
            Some("network".to_owned()),
            None,
            Some("network".to_owned()),
            Some("user".to_owned()),
        ]
    );
    assert_eq!(
        world.fired().first().map(String::as_str),
        Some("define_admin_context")
    );
}

#[test]
fn dashboard_path_strips_admin_bases() {
    let world = World::default();
    let h = world.helpers.as_ref();
    let admin = "https://example.test/wp-admin/";
    assert_eq!(
        dashboard_path(h, false, &format!("{admin}edit.php")),
        "edit.php"
    );
    assert_eq!(
        dashboard_path(h, true, &format!("{admin}network/sites.php")),
        "network/sites.php"
    );
    assert_eq!(
        dashboard_path(h, true, &format!("{admin}user/profile.php")),
        "user/profile.php"
    );
    // On a single site, the network admin is no base of its own.
    assert_eq!(
        dashboard_path(h, false, &format!("{admin}network/sites.php")),
        "network/sites.php"
    );
    assert_eq!(dashboard_path(h, true, "edit.php"), "edit.php");
    assert_eq!(
        dashboard_path(h, true, "https://elsewhere.test/wp-admin/edit.php"),
        "https://elsewhere.test/wp-admin/edit.php"
    );
}

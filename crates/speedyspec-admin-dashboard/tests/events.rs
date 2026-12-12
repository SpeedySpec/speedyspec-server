//! `dashboard/events`, `GET` (on load) and `POST` (a search): the reference's
//! `test_events_on_load_use_the_cache_and_update_the_ip`, `test_events_on_load_without_a_cache` and
//! `test_events_search`, with the community events, the user option and the metadata as fakes; the view's shape
//! (`_wp_admin_dashboard_events_view()`); and the route with its area unbound or signed out.

mod support;

use std::rc::Rc;

use chrono::{TimeZone, Utc};
use speedyspec_admin::{MemoryPageRegistry, MemoryRouteRegistry};
use speedyspec_admin_content::php_value;
use speedyspec_admin_contracts::{
    AdminError, AdminReply, PageRegistry, RouteHandler, RouteRegistry,
};
use speedyspec_admin_dashboard::events::events_view;
use speedyspec_admin_dashboard::{EVENTS, dashboard_registrar};
use speedyspec_operation_contracts::Value;
use speedyspec_rest_contracts::RestMethod;
use speedyspec_wp_dashboard_contracts::EventsError;
use speedyspec_wp_hooks_contracts::HookValue;
use support::fakes::{FakeOptions, World, call, dashboard_page, s};

const SAVED: &str = "community-events-location";

/// A signed-in site with the Dashboard registered (`read`), the user allowed to read it, the community events bound
/// and the time format `g:i a`.
fn world() -> Rc<World> {
    let world = World::with_types();
    world.identity.allow(&["read"]);
    world
        .pages
        .register(dashboard_page("index.php", "read", None))
        .unwrap();
    world.bind(&["community-events"]);
    world
        .options
        .values
        .borrow_mut()
        .insert("time_format".to_owned(), HookValue::Str("g:i a".to_owned()));
    Rc::new(world)
}

fn run(
    world: &Rc<World>,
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
        .find(|r| r.name.as_str() == EVENTS)
        .expect("the events route");
    let RouteHandler::Plain(handler) = route.handler else {
        panic!("events is a plain route");
    };
    let mut request = call(body, query, &[]);
    request.method = method;
    request.user = user;
    handler.handle(&request)
}

/// `GET dashboard/events?timezone=…`, as user 1.
fn load(world: &Rc<World>, timezone: Option<&str>) -> Value {
    let query: Vec<(&str, Value)> = timezone.map(|t| ("timezone", s(t))).into_iter().collect();
    let reply = run(world, RestMethod::Get, &query, empty(), Some(1)).expect("a view");
    assert_eq!(reply.status, 200);
    reply.body
}

/// `POST dashboard/events` with `body` (JSON), as user 1.
fn search(world: &Rc<World>, body: Value) -> Result<AdminReply, AdminError> {
    run(world, RestMethod::Post, &[], body, Some(1))
}

fn empty() -> Value {
    Value::map(Vec::<(&str, Value)>::new())
}

fn at(y: i32, m: u32, d: u32, h: u32) -> i64 {
    Utc.with_ymd_and_hms(y, m, d, h, 0, 0).unwrap().timestamp()
}

/// An event as `WP_Community_Events` answers it (its title already decoded).
fn event(kind: &str, start: i64, end: i64) -> Value {
    Value::map([
        ("type", s(kind)),
        ("title", s("Event & more")),
        ("url", s("https://example.org/event")),
        ("start_unix_timestamp", Value::Int(start)),
        ("end_unix_timestamp", Value::Int(end)),
        (
            "location",
            Value::map([("location", s("Chicago, IL, USA")), ("country", s("US"))]),
        ),
    ])
}

fn ip(address: &str) -> Value {
    Value::map([("ip", s(address))])
}

fn calls(world: &World) -> Vec<String> {
    world.dashboard_calls.borrow().clone()
}

fn meta_updates(world: &World) -> Vec<(String, u64, String, Value)> {
    world
        .meta
        .updates
        .borrow()
        .iter()
        .map(|(t, id, key, _)| (t.clone(), *id, key.clone(), Value::Null))
        .collect()
}

#[test]
fn load_cache_hit_updates_ip() {
    let world = world();
    world
        .helpers
        .user_option_values
        .borrow_mut()
        .insert(SAVED.to_owned(), ip("198.51.100.0"));
    *world.community_events.ip.borrow_mut() = Some("203.0.113.0".to_owned());
    *world.community_events.cached.borrow_mut() = Some(Value::map([
        ("location", ip("203.0.113.0")),
        (
            "events",
            Value::List(vec![event(
                "meetup",
                at(2031, 3, 4, 18),
                at(2031, 3, 4, 20),
            )]),
        ),
    ]));

    let view = load(&world, Some("America/Chicago"));

    assert_eq!(
        calls(&world),
        ["events.client_ip", "events.cached_events"],
        "the cache answers"
    );
    let updates = world.meta.updates.borrow();
    assert_eq!(updates.len(), 1);
    assert_eq!(
        (updates[0].0.as_str(), updates[0].1, updates[0].2.as_str()),
        ("user", 1, SAVED)
    );
    assert_eq!(updates[0].3, php_value(&ip("203.0.113.0")));
    assert_eq!(
        world.community_events.cache_asked.borrow()[0],
        (1, ip("203.0.113.0")),
        "the cache is read for the updated location"
    );
    assert_eq!(view.get("initiatedBy"), Some(&s("app")));
    assert_eq!(view.get("message"), Some(&s("near-you")));
    assert_eq!(view.get("results"), Some(&s("list")));
    assert_eq!(view.get("formOpen"), Some(&Value::Bool(false)));
    assert_eq!(view.get("moreEvents"), Some(&Value::Bool(true)));
    let Some(Value::List(events)) = view.get("events") else {
        panic!("{view:?}");
    };
    assert_eq!(
        events[0],
        Value::map([
            ("type", s("meetup")),
            ("typeLabel", s("Meetup")),
            ("title", s("Event & more")),
            ("url", s("https://example.org/event")),
            ("city", s("Chicago, IL, USA")),
            ("date", s("Tuesday, Mar 4, 2031")),
            ("time", s("12:00 pm")),
            (
                "timeZone",
                Value::map([("abbreviation", s("CST")), ("offset", s("-6"))]),
            ),
        ])
    );
}

/// The same address, or none known: nothing is written before the cache is read.
#[test]
fn load_same_ip_writes_nothing() {
    let world = world();
    world
        .helpers
        .user_option_values
        .borrow_mut()
        .insert(SAVED.to_owned(), ip("203.0.113.0"));
    *world.community_events.ip.borrow_mut() = Some("203.0.113.0".to_owned());
    *world.community_events.cached.borrow_mut() = Some(Value::map([
        ("location", ip("203.0.113.0")),
        ("events", Value::List(Vec::new())),
    ]));
    let view = load(&world, None);
    assert!(meta_updates(&world).is_empty());
    assert_eq!(view.get("results"), Some(&s("none")));
    assert_eq!(view.get("moreEvents"), Some(&Value::Bool(false)));
}

/// `_wp_admin_dashboard_format_events()` reads `wp_timezone()` (its `timezone_string` and `gmt_offset` option
/// hooks) before `get_option( 'time_format' )`.
#[test]
fn site_zone_read_before_time_format() {
    let world = World::with_types();
    world.identity.allow(&["read"]);
    world
        .pages
        .register(dashboard_page("index.php", "read", None))
        .unwrap();
    world.bind(&["community-events"]);
    let mut world = world;
    world.options = Rc::new(FakeOptions {
        journal: world.journal.clone(),
        ..FakeOptions::default()
    });
    let world = Rc::new(world);
    load(&world, Some("Asia/Tokyo"));
    let fired = world.fired();
    let at = |entry: &str| {
        fired
            .iter()
            .position(|e| e == entry)
            .unwrap_or_else(|| panic!("{entry}: {fired:?}"))
    };
    assert!(
        at("site_timezone") < at("get_option:time_format"),
        "{fired:?}"
    );
}

#[test]
fn load_without_cache_requests_and_saves() {
    let world = world();
    *world.community_events.ip.borrow_mut() = Some("203.0.113.0".to_owned());
    *world.community_events.response.borrow_mut() = Some(Ok(Value::map([
        ("location", ip("203.0.113.0")),
        (
            "events",
            Value::List(vec![event(
                "wordcamp",
                at(2031, 1, 15, 9),
                at(2031, 1, 17, 18),
            )]),
        ),
    ])));

    let view = load(&world, Some("Asia/Tokyo"));

    assert_eq!(
        calls(&world),
        ["events.client_ip", "events.cached_events", "events.events"]
    );
    assert_eq!(
        *world.community_events.asked.borrow(),
        [(
            1,
            Value::Bool(false),
            String::new(),
            "Asia/Tokyo".to_owned()
        )]
    );
    let updates = world.meta.updates.borrow();
    assert_eq!(updates.len(), 1, "the new address is saved");
    assert_eq!(updates[0].3, php_value(&ip("203.0.113.0")));
    let Some(Value::List(events)) = view.get("events") else {
        panic!("{view:?}");
    };
    assert_eq!(events[0].get("date"), Some(&s("January 15–18, 2031")));
    assert_eq!(events[0].get("typeLabel"), Some(&s("WordCamp")));
    assert_eq!(events[0].get("time"), Some(&Value::Null));
    assert_eq!(
        events[0].get("timeZone"),
        Some(&Value::map([
            ("abbreviation", s("GMT+9")),
            ("offset", s("+9")),
        ]))
    );
}

/// A cache that is not an array with both `location` and `events` is not used.
#[test]
fn load_partial_cache_requests() {
    let world = world();
    *world.community_events.cached.borrow_mut() =
        Some(Value::map([("events", Value::List(vec![]))]));
    load(&world, None);
    assert_eq!(world.community_events.asked.borrow().len(), 1);
}

#[test]
fn load_no_location_available_is_enter_city() {
    let world = world();
    *world.community_events.response.borrow_mut() = Some(Ok(Value::map([
        ("location", Value::List(Vec::new())),
        ("events", Value::List(Vec::new())),
        ("error", s("no_location_available")),
    ])));
    let view = load(&world, None);
    assert_eq!(view.get("message"), Some(&s("enter-city")));
    assert_eq!(view.get("unknownCity"), Some(&Value::Null));
    assert_eq!(view.get("error"), Some(&Value::Bool(false)));
    assert_eq!(view.get("formOpen"), Some(&Value::Bool(true)));
    assert!(meta_updates(&world).is_empty());
}

#[test]
fn search_trims_and_saves() {
    let world = world();
    let location = Value::map([
        ("description", s("Chicago")),
        ("latitude", s("41.8")),
        ("longitude", s("-87.6")),
        ("country", s("US")),
    ]);
    *world.community_events.response.borrow_mut() = Some(Ok(Value::map([
        ("location", location.clone()),
        (
            "events",
            Value::List(vec![
                event("wordcamp", at(2031, 1, 30, 15), at(2031, 2, 2, 18)),
                event("meetup", at(2031, 1, 10, 18), at(2031, 1, 10, 20)),
                event("meetup", at(2031, 1, 11, 18), at(2031, 1, 11, 20)),
            ]),
        ),
    ])));

    let reply = search(
        &world,
        Value::map([("location", s("  Chicago ")), ("timezone", s("Not/A_Zone"))]),
    )
    .unwrap();
    let view = reply.body;

    assert_eq!(calls(&world), ["events.events"], "no IP check on a search");
    assert_eq!(world.community_events.asked.borrow()[0].2, "Chicago");
    assert_eq!(world.community_events.asked.borrow()[0].3, "Not/A_Zone");
    let updates = world.meta.updates.borrow();
    assert_eq!(updates.len(), 1);
    assert_eq!(updates[0].3, php_value(&location));
    assert_eq!(view.get("initiatedBy"), Some(&s("user")));
    assert_eq!(view.get("message"), Some(&s("near-city")));
    assert_eq!(view.get("location"), Some(&s("Chicago")));
    assert_eq!(view.get("formOpen"), Some(&Value::Bool(false)));
    assert_eq!(view.get("moreEvents"), Some(&Value::Bool(false)));
    let Some(Value::List(events)) = view.get("events") else {
        panic!("{view:?}");
    };
    assert_eq!(
        events[0].get("date"),
        Some(&s("January 30 – February 2, 2031")),
        "an unknown time zone is the site's"
    );
    assert_eq!(
        events[1].get("timeZone").and_then(|z| z.get("offset")),
        Some(&s("+0"))
    );
}

#[test]
fn search_unknown_city() {
    let world = world();
    *world.community_events.response.borrow_mut() = Some(Ok(Value::map([
        ("location", Value::List(Vec::new())),
        ("events", Value::List(Vec::new())),
        ("error", s("no_location_available")),
    ])));
    let view = search(&world, Value::map([("location", s("Chicago"))]))
        .unwrap()
        .body;
    assert_eq!(view.get("unknownCity"), Some(&s("Chicago")));
    assert_eq!(view.get("message"), Some(&Value::Null));
    assert_eq!(view.get("error"), Some(&Value::Bool(false)));
}

#[test]
fn search_api_failure_error_true() {
    let world = world();
    *world.community_events.response.borrow_mut() = Some(Err(EventsError::Failed {
        code: "http_failure".to_owned(),
        message: "Down".to_owned(),
    }));
    let view = search(&world, Value::map([("location", s("Paris"))]))
        .unwrap()
        .body;
    assert_eq!(view.get("error"), Some(&Value::Bool(true)));
    assert_eq!(view.get("message"), Some(&Value::Null));
    assert!(meta_updates(&world).is_empty());
}

/// An API failure on load is silent: the form asks for a city.
#[test]
fn load_api_failure_is_enter_city() {
    let world = world();
    *world.community_events.response.borrow_mut() = Some(Err(EventsError::Failed {
        code: "http_failure".to_owned(),
        message: "Down".to_owned(),
    }));
    let view = load(&world, None);
    assert_eq!(view.get("error"), Some(&Value::Bool(false)));
    assert_eq!(view.get("message"), Some(&s("enter-city")));
}

#[test]
fn search_blank_400_message() {
    let world = world();
    match search(&world, Value::map([("location", s(" \t\n "))])) {
        Err(AdminError::Handler {
            code,
            message,
            status,
        }) => assert_eq!(
            (code.as_str(), message.as_str(), status),
            (
                "rest_invalid_param",
                "Enter your closest city to find nearby events.",
                400
            )
        ),
        other => panic!("{other:?}"),
    }
    assert!(calls(&world).is_empty());
    assert_eq!(
        world.identity.checked(),
        ["read"],
        "after the permission check"
    );
}

#[test]
fn search_missing_location_400_missing_param() {
    let world = world();
    let reply = search(&world, empty()).unwrap();
    assert_eq!(reply.status, 400);
    assert_eq!(
        reply.body.get("code"),
        Some(&s("rest_missing_callback_param"))
    );
    assert!(calls(&world).is_empty());
}

/// The view's keys, in `_wp_admin_dashboard_events_view()`'s order (Review Focus 2).
#[test]
fn events_view_key_order() {
    let view = events_view(&empty(), "app", Vec::new()).to_value();
    let Value::Map(map) = &view else {
        panic!("{view:?}");
    };
    assert_eq!(
        map.keys().map(String::as_str).collect::<Vec<_>>(),
        [
            "initiatedBy",
            "location",
            "message",
            "results",
            "events",
            "moreEvents",
            "unknownCity",
            "error",
            "formOpen"
        ]
    );
    assert_eq!(
        view,
        Value::map([
            ("initiatedBy", s("app")),
            ("location", Value::Null),
            ("message", s("enter-city")),
            ("results", Value::Null),
            ("events", Value::List(Vec::new())),
            ("moreEvents", Value::Bool(false)),
            ("unknownCity", Value::Null),
            ("error", Value::Bool(false)),
            ("formOpen", Value::Bool(true)),
        ])
    );
}

/// `_wp_admin_dashboard_events_view()`'s branches: a description without an address is `near-city`; a latitude
/// closes the form; an error is shown only for a search.
#[test]
fn events_view_branches() {
    let located = Value::map([(
        "location",
        Value::map([("description", s("Paris")), ("latitude", s("48.8"))]),
    )]);
    let view = events_view(&located, "user", vec![s("e")]);
    assert_eq!(view.message, Some("near-city"));
    assert_eq!(view.location.as_deref(), Some("Paris"));
    assert_eq!(view.results, Some("list"));
    assert!(view.more_events);
    assert!(!view.form_open);

    let address_only = Value::map([("location", ip("203.0.113.0"))]);
    let view = events_view(&address_only, "app", Vec::new());
    assert_eq!(view.message, Some("near-you"));
    assert_eq!(view.location, None);
    assert_eq!(view.results, Some("none"));
    assert!(!view.form_open);

    let failed = Value::map([("error", Value::Bool(true))]);
    assert!(events_view(&failed, "user", Vec::new()).error);
    assert!(!events_view(&failed, "app", Vec::new()).error);
    let three = vec![s("a"), s("b"), s("c")];
    assert!(!events_view(&located, "user", three).more_events);
}

#[test]
fn get_unbound_enter_city_unavailable() {
    let world = world();
    world.unbind("community-events");
    let body = load(&world, Some("Asia/Tokyo"));
    assert_eq!(body.get("message"), Some(&s("enter-city")));
    assert_eq!(body.get("formOpen"), Some(&Value::Bool(true)));
    assert_eq!(
        body.get("unavailable"),
        Some(&Value::List(vec![s("community-events")]))
    );
    let Value::Map(map) = &body else {
        panic!("{body:?}")
    };
    assert_eq!(map.keys().last().map(String::as_str), Some("unavailable"));
    assert!(calls(&world).is_empty());
    assert!(world.helpers.wp_dates.borrow().is_empty());
    assert!(meta_updates(&world).is_empty());
}

#[test]
fn post_unbound_501_after_permission() {
    let world = world();
    world.unbind("community-events");
    match search(&world, Value::map([("location", s("Paris"))])) {
        Err(AdminError::Unavailable { area }) => assert_eq!(area, "community-events"),
        other => panic!("{other:?}"),
    }
    assert_eq!(world.identity.checked(), ["read"]);
    assert!(meta_updates(&world).is_empty());
}

#[test]
fn signed_out_401_no_port_called() {
    for method in [RestMethod::Get, RestMethod::Post] {
        let world = world();
        let body = Value::map([("location", s("Paris"))]);
        match run(&world, method, &[], body, None) {
            Err(AdminError::Handler { code, status, .. }) => {
                assert_eq!((code.as_str(), status), ("rest_not_logged_in", 401))
            }
            other => panic!("{method:?}: {other:?}"),
        }
        assert!(calls(&world).is_empty(), "{method:?}");
        assert!(meta_updates(&world).is_empty(), "{method:?}");
        assert!(world.identity.checked().is_empty(), "{method:?}");
    }
}

//! The journal's HTTP-facing routes, called as plain handlers over a replay with in-memory ports.

mod support;

use std::collections::BTreeMap;
use std::rc::Rc;

use speedyspec_admin::{AdminRouter, MemoryPageRegistry, MemoryRouteRegistry};
use speedyspec_admin_contracts::{AdminCall, AdminReply, RouteHandler, RouteName, RouteRegistry};
use speedyspec_admin_journal::{ReplayFactory, journal_registrar};
use speedyspec_admin_journal_contracts::{EntryStatus, MAX_ENTRIES, StoredEntry};
use speedyspec_operation_contracts::Value;
use speedyspec_rest_contracts::RestMethod;

use support::*;

const JOURNAL: &str = "ss-admin-api/journal";
const RESOLVE: &str = "ss-admin-api/journal-resolve";
const DISCARD: &str = "ss-admin-api/journal-discard";
/// 2026-12-03T08:00:00Z, when the batches arrive (the route's clock).
const NOW: i64 = RECEIVED;

struct Routes {
    registry: Rc<MemoryRouteRegistry>,
}

impl Routes {
    fn new(factory: ReplayFactory) -> Routes {
        let registry = Rc::new(MemoryRouteRegistry::new());
        let registrar = journal_registrar(factory, Rc::new(|| NOW));
        registrar(&MemoryPageRegistry::new(), registry.as_ref());
        Routes { registry }
    }

    fn call(&self, name: &str, call: AdminCall) -> AdminReply {
        let route = self
            .registry
            .routes()
            .into_iter()
            .find(|r| r.name.as_str() == name)
            .expect("route registered");
        match route.handler {
            RouteHandler::Plain(handler) => handler.handle(&call).expect("plain reply"),
            RouteHandler::Operation(_) => panic!("journal routes are plain"),
        }
    }
}

fn admin_call(
    name: &str,
    method: RestMethod,
    user: Option<u64>,
    path: &[(&str, &str)],
    query: &[(&str, Value)],
    body: Value,
) -> AdminCall {
    AdminCall {
        route: RouteName::new(name).unwrap(),
        method,
        path_params: path.iter().map(|(k, v)| (k.to_string(), s(v))).collect(),
        query: query
            .iter()
            .map(|(k, v)| (k.to_string(), v.clone()))
            .collect(),
        body,
        user,
        headers: BTreeMap::new(),
        raw_body: Vec::new(),
    }
}

fn world_routes(w: &Rc<World>) -> Routes {
    let w = w.clone();
    Routes::new(Rc::new(move || Some(w.new_replay())))
}

fn post(routes: &Routes, user: u64, entries: Value) -> AdminReply {
    routes.call(
        JOURNAL,
        admin_call(
            JOURNAL,
            RestMethod::Post,
            Some(user),
            &[],
            &[],
            Value::map([("entries", entries)]),
        ),
    )
}

fn get(routes: &Routes, user: u64, query: &[(&str, Value)]) -> AdminReply {
    routes.call(
        JOURNAL,
        admin_call(
            JOURNAL,
            RestMethod::Get,
            Some(user),
            &[],
            query,
            Value::Null,
        ),
    )
}

fn post_to(routes: &Routes, name: &str, user: u64, id: &str, body: Value) -> AdminReply {
    routes.call(
        name,
        admin_call(name, RestMethod::Post, Some(user), &[("id", id)], &[], body),
    )
}

fn header<'a>(reply: &'a AdminReply, name: &str) -> Option<&'a str> {
    reply
        .headers
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case(name))
        .map(|(_, v)| v.as_str())
}

fn text<'a>(value: &'a Value, key: &str) -> &'a str {
    match value.get(key) {
        Some(Value::String(text)) => text,
        other => panic!("{key} is not a string: {other:?}"),
    }
}

fn list(value: &Value) -> &Vec<Value> {
    match value {
        Value::List(items) => items,
        other => panic!("not a list: {other:?}"),
    }
}

fn results(reply: &AdminReply) -> &Vec<Value> {
    assert_eq!(reply.status, 200, "{:?}", reply.body);
    list(reply.body.get("results").expect("results"))
}

/// The request JSON of a note entry.
fn entry_json(n: u32, title: &str, base_title: Option<&str>) -> Value {
    let mut fields = vec![
        ("id", s(id(n).as_str())),
        ("route", s(NOTE)),
        (
            "params",
            Value::map([
                ("path", Value::map([("id", s("7"))])),
                ("body", Value::map([("title", s(title))])),
            ]),
        ),
        ("createdAt", s("2026-12-03T07:59:00.000Z")),
        ("clientNow", s("2026-12-03T08:00:00.000Z")),
    ];
    if let Some(base) = base_title {
        fields.push((
            "base",
            Value::map([
                ("resource", s("note:7")),
                ("fields", Value::map([("title", s(base))])),
            ]),
        ));
    }
    Value::map(fields)
}

/// Holds entry `n` for review: its `title` conflicts.
fn hold(w: &Rc<World>, routes: &Routes, n: u32) {
    w.set_note(7, "Other", "one\ntwo\nthree\n");
    let reply = post(
        routes,
        ALICE,
        Value::List(vec![entry_json(n, "Mine", Some("Hello"))]),
    );
    assert_eq!(text(&results(&reply)[0], "status"), "needs-review");
}

fn error_code(reply: &AdminReply) -> &str {
    text(&reply.body, "code")
}

#[test]
fn post_answers_results_in_request_order() {
    let w = Rc::new(World::new());
    let routes = world_routes(&w);
    // Entry 2 was made earlier than entry 1, so it replays first; the answer stays in request order.
    let mut earlier = entry_json(2, "Second", None);
    if let Value::Map(map) = &mut earlier {
        map.insert("createdAt".into(), s("2026-12-03T07:50:00.000Z"));
    }
    let reply = post(
        &routes,
        ALICE,
        Value::List(vec![entry_json(1, "First", None), earlier]),
    );
    let out = results(&reply);
    assert_eq!(out.len(), 2);
    assert_eq!(text(&out[0], "id"), id(1).as_str());
    assert_eq!(text(&out[0], "status"), "applied");
    assert_eq!(text(&out[1], "id"), id(2).as_str());
    assert_eq!(text(&out[1], "status"), "applied");
    // Entry 2 was made first, so it ran first (both edit note 7; the last write wins).
    assert_eq!(w.note(7).title, "First");
    assert_eq!(w.note_route.runs.borrow().len(), 2);
    let order: Vec<String> = w
        .runner
        .calls
        .borrow()
        .iter()
        .filter_map(|c| match c.body.get("title") {
            Some(Value::String(t)) => Some(t.clone()),
            _ => None,
        })
        .collect();
    assert_eq!(order, vec!["Second".to_string(), "First".to_string()]);
}

#[test]
fn get_huge_page_is_empty() {
    let w = Rc::new(World::new());
    let routes = world_routes(&w);
    hold(&w, &routes, 1);
    for page in [Value::Int(u32::MAX as i64), Value::Int(1000)] {
        let reply = get(
            &routes,
            ALICE,
            &[("page", page), ("per_page", Value::Int(100))],
        );
        assert_eq!(reply.status, 200);
        assert_eq!(list(&reply.body).len(), 0);
        assert_eq!(header(&reply, "X-WP-Total"), Some("1"));
    }
}

#[test]
fn post_too_many_400() {
    let w = Rc::new(World::new());
    let routes = world_routes(&w);
    let entries = (0..=MAX_ENTRIES as u32)
        .map(|n| entry_json(n + 1, "x", None))
        .collect();
    let reply = post(&routes, ALICE, Value::List(entries));
    assert_eq!(reply.status, 400);
    assert_eq!(error_code(&reply), "ss_admin_journal_too_many");
    assert!(w.note_route.runs.borrow().is_empty());
}

#[test]
fn post_exactly_max_entries_runs() {
    let w = Rc::new(World::new());
    let routes = world_routes(&w);
    let entries = (0..MAX_ENTRIES as u32)
        .map(|n| entry_json(n + 1, "x", None))
        .collect();
    let reply = post(&routes, ALICE, Value::List(entries));
    assert_eq!(results(&reply).len(), MAX_ENTRIES);
}

#[test]
fn post_entries_not_list_400() {
    let w = Rc::new(World::new());
    let routes = world_routes(&w);
    for body in [
        Value::map([("entries", s("nope"))]),
        Value::map([("entries", Value::map([("a", s("b"))]))]),
        Value::map([("other", Value::List(vec![]))]),
    ] {
        let reply = routes.call(
            JOURNAL,
            admin_call(JOURNAL, RestMethod::Post, Some(ALICE), &[], &[], body),
        );
        assert_eq!(reply.status, 400);
        assert_eq!(error_code(&reply), "rest_invalid_param");
    }
}

#[test]
fn bad_entry_failed_others_run() {
    let w = Rc::new(World::new());
    let routes = world_routes(&w);
    let bad_route = Value::map([
        ("id", s(id(2).as_str())),
        ("route", s("not-admin/thing")),
        ("createdAt", s("2026-12-03T07:59:00.000Z")),
        ("clientNow", s("2026-12-03T08:00:00.000Z")),
    ]);
    let bad_time = Value::map([
        ("id", s(id(3).as_str())),
        ("route", s(NOTE)),
        ("createdAt", s("yesterday")),
        ("clientNow", s("2026-12-03T08:00:00.000Z")),
    ]);
    let no_id = Value::map([("route", s(NOTE))]);
    let reply = post(
        &routes,
        ALICE,
        Value::List(vec![
            entry_json(1, "Fine", None),
            bad_route,
            bad_time,
            no_id,
            s("garbage"),
            entry_json(5, "Also fine", None),
        ]),
    );
    let out = results(&reply);
    assert_eq!(out.len(), 6);
    assert_eq!(text(&out[0], "status"), "applied");
    assert_eq!(text(&out[1], "status"), "failed");
    assert_eq!(
        text(out[1].get("error").unwrap(), "code"),
        "ss_admin_journal_route"
    );
    assert_eq!(text(&out[1], "id"), id(2).as_str());
    assert_eq!(text(&out[2], "status"), "failed");
    assert_eq!(
        text(out[2].get("error").unwrap(), "code"),
        "ss_admin_journal_invalid"
    );
    assert_eq!(text(&out[2], "id"), id(3).as_str());
    assert_eq!(out[3].get("id"), Some(&Value::Null));
    assert_eq!(
        text(out[3].get("error").unwrap(), "code"),
        "ss_admin_journal_invalid"
    );
    assert_eq!(out[4].get("id"), Some(&Value::Null));
    assert_eq!(text(&out[5], "status"), "applied");
    // The bad ones are not stored; the good ones are.
    assert!(w.store.row(&id(2)).is_none());
    assert!(w.store.row(&id(3)).is_none());
    assert!(w.store.row(&id(1)).is_some());
    assert!(w.store.row(&id(5)).is_some());
    assert_eq!(w.note_route.runs.borrow().len(), 2);
}

#[test]
fn get_lists_held_only() {
    let w = Rc::new(World::new());
    let routes = world_routes(&w);
    post(
        &routes,
        ALICE,
        Value::List(vec![entry_json(1, "Clean", None)]),
    );
    hold(&w, &routes, 2);
    let reply = get(&routes, ALICE, &[]);
    assert_eq!(reply.status, 200);
    let items = list(&reply.body);
    assert_eq!(items.len(), 1);
    let item = &items[0];
    assert_eq!(text(item, "id"), id(2).as_str());
    assert_eq!(text(item, "route"), NOTE);
    assert_eq!(text(item, "status"), "needs-review");
    assert_eq!(text(item, "createdAt"), "2026-12-03T07:59:00.000Z");
    assert!(item.get("asOf").is_some());
    assert!(item.get("params").is_some());
    let diff = list(item.get("diff").expect("diff"));
    assert_eq!(text(&diff[0], "name"), "title");
    assert_eq!(header(&reply, "X-WP-Total"), Some("1"));
}

#[test]
fn get_status_filter() {
    let w = Rc::new(World::new());
    let routes = world_routes(&w);
    hold(&w, &routes, 1);
    // A refused entry: an unknown route inside ss-admin-api/ is refused (unavailable) and held.
    let mut refused = entry_json(2, "x", None);
    if let Value::Map(map) = &mut refused {
        map.insert("route".into(), s("ss-admin-api/later-route"));
    }
    let reply = post(&routes, ALICE, Value::List(vec![refused]));
    assert_eq!(text(&results(&reply)[0], "status"), "refused");

    let both = get(&routes, ALICE, &[]);
    assert_eq!(list(&both.body).len(), 2);
    let review = get(&routes, ALICE, &[("status", s("needs-review"))]);
    let review = list(&review.body);
    assert_eq!(review.len(), 1);
    assert_eq!(text(&review[0], "status"), "needs-review");
    let refused = get(&routes, ALICE, &[("status", s("refused"))]);
    let refused = list(&refused.body);
    assert_eq!(refused.len(), 1);
    assert_eq!(text(&refused[0], "status"), "refused");
    assert_eq!(
        text(refused[0].get("error").expect("error"), "code"),
        "ss_admin_unavailable"
    );
    let other = get(&routes, ALICE, &[("status", s("applied"))]);
    assert_eq!(other.status, 400);
    assert_eq!(error_code(&other), "rest_invalid_param");
}

#[test]
fn get_paging_headers() {
    let w = Rc::new(World::new());
    let routes = world_routes(&w);
    for n in 1..=5u32 {
        hold(&w, &routes, n);
    }
    let reply = get(
        &routes,
        ALICE,
        &[("per_page", Value::Int(2)), ("page", Value::Int(3))],
    );
    assert_eq!(list(&reply.body).len(), 1);
    assert_eq!(header(&reply, "X-WP-Total"), Some("5"));
    assert_eq!(header(&reply, "X-WP-TotalPages"), Some("3"));
    // Query strings arrive as text.
    let reply = get(&routes, ALICE, &[("per_page", s("2")), ("page", s("1"))]);
    assert_eq!(list(&reply.body).len(), 2);
    // Oldest first: ties on as-of time break by id.
    assert_eq!(text(&list(&reply.body)[0], "id"), id(1).as_str());
    // Defaults: 20 per page.
    let reply = get(&routes, ALICE, &[]);
    assert_eq!(list(&reply.body).len(), 5);
    assert_eq!(header(&reply, "X-WP-TotalPages"), Some("1"));
    for bad in [
        ("page", Value::Int(0)),
        ("per_page", Value::Int(0)),
        ("per_page", Value::Int(101)),
        ("page", s("abc")),
    ] {
        let reply = get(&routes, ALICE, &[bad]);
        assert_eq!(reply.status, 400);
        assert_eq!(error_code(&reply), "rest_invalid_param");
    }
    assert_eq!(
        get(&routes, ALICE, &[("per_page", Value::Int(100))]).status,
        200
    );
}

#[test]
fn get_other_users_hidden() {
    let w = Rc::new(World::new());
    let routes = world_routes(&w);
    hold(&w, &routes, 1);
    let reply = get(&routes, BOB, &[]);
    assert_eq!(list(&reply.body).len(), 0);
    assert_eq!(header(&reply, "X-WP-Total"), Some("0"));
    // Bob cannot resolve or discard Alice's entry either.
    let resolve = post_to(
        &routes,
        RESOLVE,
        BOB,
        id(1).as_str(),
        Value::map([("action", s("accept-merge"))]),
    );
    assert_eq!(resolve.status, 404);
    let discard = post_to(&routes, DISCARD, BOB, id(1).as_str(), Value::Null);
    assert_eq!(discard.status, 404);
    assert_eq!(
        w.store.row(&id(1)).unwrap().status,
        EntryStatus::NeedsReview
    );
}

#[test]
fn resolve_body_validation() {
    let w = Rc::new(World::new());
    let routes = world_routes(&w);
    hold(&w, &routes, 1);
    let uuid = id(1);
    for body in [
        Value::map(Vec::<(String, Value)>::new()),
        Value::Null,
        Value::map([
            ("action", s("accept-merge")),
            ("values", Value::map([("title", s("x"))])),
        ]),
        Value::map([("action", s("something-else"))]),
        Value::map([("values", s("not a map"))]),
    ] {
        let reply = post_to(&routes, RESOLVE, ALICE, uuid.as_str(), body);
        assert_eq!(reply.status, 400, "{:?}", reply.body);
        assert_eq!(error_code(&reply), "rest_invalid_param");
    }
    // accept-merge with a conflict left.
    let reply = post_to(
        &routes,
        RESOLVE,
        ALICE,
        uuid.as_str(),
        Value::map([("action", s("accept-merge"))]),
    );
    assert_eq!(reply.status, 409);
    assert_eq!(error_code(&reply), "ss_admin_journal_conflict");
    // values missing the conflicting field.
    let reply = post_to(
        &routes,
        RESOLVE,
        ALICE,
        uuid.as_str(),
        Value::map([("values", Value::map([("content", s("x"))]))]),
    );
    assert_eq!(reply.status, 400);
    assert_eq!(error_code(&reply), "ss_admin_journal_unresolved");
    let fields = list(
        reply
            .body
            .get("data")
            .unwrap()
            .get("fields")
            .expect("fields"),
    );
    assert_eq!(fields, &vec![s("title")]);
    // values naming the conflicting field settle it.
    let reply = post_to(
        &routes,
        RESOLVE,
        ALICE,
        uuid.as_str(),
        Value::map([("values", Value::map([("title", s("Chosen"))]))]),
    );
    assert_eq!(reply.status, 200, "{:?}", reply.body);
    assert_eq!(text(&reply.body, "status"), "merged");
    assert_eq!(w.note(7).title, "Chosen");
}

#[test]
fn resolve_route_path_id() {
    let w = Rc::new(World::new());
    let routes = world_routes(&w);
    // The path pattern captures `id` from the URL.
    let router = AdminRouter::new(routes.registry.clone());
    let uuid = id(9);
    let found = router
        .find(
            RestMethod::Post,
            &format!("/ss-admin-api/v1/journal/{}/resolve", uuid.as_str()),
        )
        .expect("resolve route matches");
    assert_eq!(found.route.name.as_str(), RESOLVE);
    assert_eq!(found.path_params.get("id"), Some(&s(uuid.as_str())));
    let found = router
        .find(
            RestMethod::Post,
            &format!("/ss-admin-api/v1/journal/{}/discard", uuid.as_str()),
        )
        .expect("discard route matches");
    assert_eq!(found.route.name.as_str(), DISCARD);

    // An id that is not an entry id is a 404; so is an unknown one.
    let reply = post_to(
        &routes,
        RESOLVE,
        ALICE,
        "not-a-uuid",
        Value::map([("action", s("accept-merge"))]),
    );
    assert_eq!(reply.status, 404);
    assert_eq!(error_code(&reply), "ss_admin_journal_not_found");
    let reply = post_to(
        &routes,
        RESOLVE,
        ALICE,
        uuid.as_str(),
        Value::map([("action", s("accept-merge"))]),
    );
    assert_eq!(reply.status, 404);
    assert_eq!(error_code(&reply), "ss_admin_journal_not_found");
}

#[test]
fn resolve_in_progress_409() {
    let w = Rc::new(World::new());
    let routes = world_routes(&w);
    hold(&w, &routes, 1);
    let mut row: StoredEntry = w.store.row(&id(1)).unwrap();
    row.status = EntryStatus::Applying;
    w.store.put(row);
    let reply = post_to(
        &routes,
        RESOLVE,
        ALICE,
        id(1).as_str(),
        Value::map([("values", Value::map([("title", s("x"))]))]),
    );
    assert_eq!(reply.status, 409);
    assert_eq!(error_code(&reply), "ss_admin_journal_in_progress");
}

#[test]
fn discard_route() {
    let w = Rc::new(World::new());
    let routes = world_routes(&w);
    hold(&w, &routes, 1);
    let reply = post_to(&routes, DISCARD, ALICE, id(1).as_str(), Value::Null);
    assert_eq!(reply.status, 200);
    assert_eq!(
        reply.body,
        Value::map([("id", s(id(1).as_str())), ("status", s("discarded"))])
    );
    assert_eq!(w.store.row(&id(1)).unwrap().status, EntryStatus::Discarded);
    assert_eq!(list(&get(&routes, ALICE, &[]).body).len(), 0);
    // Discarding again: no longer held.
    let again = post_to(&routes, DISCARD, ALICE, id(1).as_str(), Value::Null);
    assert_eq!(again.status, 404);
}

#[test]
fn store_unbound_unavailable() {
    let routes = Routes::new(Rc::new(|| None));
    let reply = get(&routes, ALICE, &[]);
    assert_eq!(reply.status, 200);
    assert_eq!(reply.body, Value::List(Vec::new()));
    assert_eq!(header(&reply, "X-SS-Admin-Unavailable"), Some("journal"));
    for reply in [
        post(&routes, ALICE, Value::List(vec![])),
        post_to(
            &routes,
            RESOLVE,
            ALICE,
            id(1).as_str(),
            Value::map([("action", s("accept-merge"))]),
        ),
        post_to(&routes, DISCARD, ALICE, id(1).as_str(), Value::Null),
    ] {
        assert_eq!(reply.status, 501);
        assert_eq!(error_code(&reply), "ss_admin_unavailable");
        assert_eq!(text(reply.body.get("data").unwrap(), "area"), "journal");
    }
}

#[test]
fn routes_require_sign_in() {
    let w = Rc::new(World::new());
    let routes = world_routes(&w);
    let registered = routes.registry.routes();
    assert_eq!(registered.len(), 3);
    for route in &registered {
        assert_eq!(
            route.capability.as_deref(),
            Some("read"),
            "{}",
            route.name.as_str()
        );
        assert!(matches!(route.handler, RouteHandler::Plain(_)));
    }
    let methods = |name: &str| {
        registered
            .iter()
            .find(|r| r.name.as_str() == name)
            .unwrap()
            .methods
            .clone()
    };
    assert_eq!(methods(JOURNAL), vec![RestMethod::Post, RestMethod::Get]);
    assert_eq!(methods(RESOLVE), vec![RestMethod::Post]);
    assert_eq!(methods(DISCARD), vec![RestMethod::Post]);
    // The handlers refuse a call with no user all the same.
    let reply = routes.call(
        JOURNAL,
        admin_call(JOURNAL, RestMethod::Get, None, &[], &[], Value::Null),
    );
    assert_eq!(reply.status, 401);
    assert_eq!(error_code(&reply), "rest_not_logged_in");
}

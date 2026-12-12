//! `POST links/bulk` (`bulk_items()` over `wp_admin_bulk_links()` in the `link-manager` screen, inside the
//! controller's `write()`): no action or no ids, the core delete, a plugin's action, where each answers, its hooks and
//! an unbound area.

mod support;

use std::rc::Rc;

use speedyspec_admin::{MemoryPageRegistry, MemoryRouteRegistry};
use speedyspec_admin_contracts::{
    AdminError, AdminReply, BulkActions, PlainRouteHandler, RouteHandler, RouteRegistry,
};
use speedyspec_admin_links::bulk::bulk_links;
use speedyspec_admin_links::{LINKS_BULK, links_operations, links_registrar};
use speedyspec_operation_contracts::Value;
use support::fakes::{ADMIN, BulkHandler, World, call, s};

/// A world where the user may manage links, with `links` bound.
fn world() -> Rc<World> {
    let world = World::default();
    world.identity.allow(&["manage_links"]);
    world.bind(&["links"]);
    Rc::new(world)
}

/// The same, with the links area unbound.
fn unbound() -> Rc<World> {
    let world = World::default();
    world.identity.allow(&["manage_links"]);
    Rc::new(world)
}

fn route(world: &Rc<World>) -> Rc<dyn PlainRouteHandler> {
    links_operations(world.factory())
        .into_iter()
        .find(|o| o.spec.name.as_str() == LINKS_BULK)
        .expect("the links-bulk operation")
        .handler
}

fn bulk(world: &Rc<World>, body: Vec<(&str, Value)>) -> Result<AdminReply, AdminError> {
    route(world).handle(&call(Value::map(body), &[], &[]))
}

fn ints(ids: &[i64]) -> Value {
    Value::List(ids.iter().map(|id| Value::Int(*id)).collect())
}

fn map(entries: &[(&str, Value)]) -> Value {
    Value::map(entries.iter().map(|(k, v)| (*k, v.clone())))
}

/// The answer's `redirect`, asserting a 200 with no `location`.
fn redirect_of(reply: Result<AdminReply, AdminError>) -> String {
    let reply = reply.expect("an answer");
    assert_eq!(reply.status, 200, "{:?}", reply.body);
    assert_eq!(reply.body.get("location"), Some(&Value::Null));
    match reply.body.get("redirect") {
        Some(Value::String(redirect)) => redirect.clone(),
        other => panic!("no redirect: {other:?}"),
    }
}

fn handler(error: AdminError) -> (String, u16, String) {
    match error {
        AdminError::Handler {
            code,
            message,
            status,
        } => (code, status, message),
        other => panic!("not a handler error: {other:?}"),
    }
}

fn deleted(world: &World) -> Vec<u64> {
    world
        .bookmark_writes
        .calls
        .borrow()
        .iter()
        .filter(|c| c.method == "delete")
        .map(|c| c.id)
        .collect()
}

#[test]
fn links_bulk_noop_keeps_list_query() {
    let list = map(&[
        ("orderby", s("name")),
        // The transient arguments are dropped.
        ("deleted", s("3")),
        ("_wpnonce", s("abc")),
    ]);
    for body in [
        vec![
            ("action", s("")),
            ("ids", ints(&[3])),
            ("list", list.clone()),
        ],
        vec![
            ("action", s("-1")),
            ("ids", ints(&[3])),
            ("list", list.clone()),
        ],
        vec![("action", s("delete")), ("list", list.clone())],
        vec![
            ("action", s("delete")),
            ("ids", ints(&[0])),
            ("list", list.clone()),
        ],
    ] {
        // No area is needed: nothing runs.
        let world = unbound();
        assert_eq!(
            redirect_of(bulk(&world, body)),
            "link-manager.php?orderby=name"
        );
        assert!(world.bulk.screens.borrow().is_empty());
        assert!(world.write_scope.used.borrow().is_empty());
        assert!(world.bookmark_writes.calls.borrow().is_empty());
    }
}

#[test]
fn links_bulk_noop_empty_list_is_bare_manager() {
    let world = unbound();
    assert_eq!(
        redirect_of(bulk(&world, vec![("action", s("-1"))])),
        "link-manager.php"
    );
}

#[test]
fn links_bulk_delete_counts_given() {
    let world = world();
    world
        .bookmarks
        .insert(support::fakes::bookmark(3, "W", "https://w.org/"));
    // Link 99 is missing; zeros are dropped before anything runs.
    let url = redirect_of(bulk(
        &world,
        vec![("action", s("delete")), ("ids", ints(&[3, 0, 99]))],
    ));
    assert_eq!(url, "link-manager.php?deleted=2");
    assert_eq!(deleted(&world), vec![3, 99]);
    assert_eq!(
        *world.write_scope.used.borrow(),
        vec!["run:link".to_owned()]
    );
    // The core delete runs in the screen without the plugins' filter.
    assert_eq!(world.bulk.screens.borrow().len(), 1);
    assert!(world.bulk.applied.borrow().is_empty());
}

#[test]
fn links_bulk_ids_as_strings_to_filter() {
    let world = world();
    let url = redirect_of(bulk(
        &world,
        vec![("action", s("export")), ("ids", ints(&[3, 0, 5]))],
    ));
    assert_eq!(url, "link-manager.php");
    assert_eq!(
        *world.bulk.applied.borrow(),
        vec![vec![
            s(&format!("{ADMIN}link-manager.php")),
            s("export"),
            Value::List(vec![s("3"), s("5")]),
        ]]
    );
    assert!(world.bookmark_writes.calls.borrow().is_empty());
}

#[test]
fn links_bulk_plugin_redirect_captured() {
    let world = world();
    *world.bulk.handler.borrow_mut() =
        BulkHandler::Redirect(format!("{ADMIN}admin.php?page=plugin"));
    let url = redirect_of(bulk(
        &world,
        vec![("action", s("export")), ("ids", ints(&[3]))],
    ));
    assert_eq!(url, "admin.php?page=plugin");
}

#[test]
fn links_bulk_plugin_answer_is_the_filtered_url() {
    let world = world();
    *world.bulk.handler.borrow_mut() =
        BulkHandler::Answer(s(&format!("{ADMIN}link-manager.php?exported=1")));
    let url = redirect_of(bulk(
        &world,
        vec![("action", s("export")), ("ids", ints(&[3]))],
    ));
    assert_eq!(url, "link-manager.php?exported=1");

    // `(string) false` is empty: the list.
    let world = self::world();
    *world.bulk.handler.borrow_mut() = BulkHandler::Answer(Value::Bool(false));
    let url = redirect_of(bulk(
        &world,
        vec![("action", s("export")), ("ids", ints(&[3]))],
    ));
    assert_eq!(url, "link-manager.php");
}

#[test]
fn links_bulk_plugin_throwing_handler_isolated_keeps_list() {
    let world = world();
    *world.bulk.handler.borrow_mut() = BulkHandler::Fails;
    let url = redirect_of(bulk(
        &world,
        vec![("action", s("export")), ("ids", ints(&[3]))],
    ));
    assert_eq!(url, "link-manager.php");
}

#[test]
fn links_bulk_plugin_wp_error_is_link_write_failed() {
    // `(string)` of the filter's `WP_Error` throws; the controller's `write()` catches it.
    let world = world();
    *world.bulk.handler.borrow_mut() = BulkHandler::Error(AdminError::Handler {
        code: "plugin_refused".to_owned(),
        message: "<b>No</b>".to_owned(),
        status: 400,
    });
    let (code, status, message) =
        handler(bulk(&world, vec![("action", s("export")), ("ids", ints(&[3]))]).unwrap_err());
    assert_eq!((code.as_str(), status), ("link_write_failed", 500));
    assert_eq!(
        message,
        "An error has occurred. Please reload the page and try again."
    );
}

#[test]
fn links_bulk_redirect_then_error_answers_the_error() {
    // The throw leaves `wp_admin_bulk_in_screen()` (try/finally, no catch): the captured redirect is lost.
    let world = world();
    *world.bulk.handler.borrow_mut() = BulkHandler::RedirectThenError(
        format!("{ADMIN}admin.php?page=plugin"),
        AdminError::Handler {
            code: "plugin_refused".to_owned(),
            message: "No".to_owned(),
            status: 400,
        },
    );
    let (code, status, _) =
        handler(bulk(&world, vec![("action", s("export")), ("ids", ints(&[3]))]).unwrap_err());
    assert_eq!((code.as_str(), status), ("link_write_failed", 500));
}

#[test]
fn links_bulk_plugin_runs_with_links_unbound() {
    let world = unbound();
    let url = redirect_of(bulk(
        &world,
        vec![("action", s("export")), ("ids", ints(&[3]))],
    ));
    assert_eq!(url, "link-manager.php");
    assert_eq!(world.bulk.screens.borrow().len(), 1);
    assert_eq!(world.bulk.applied.borrow().len(), 1);
}

#[test]
fn links_bulk_delete_unbound_501_nothing_run() {
    let world = unbound();
    let error = bulk(&world, vec![("action", s("delete")), ("ids", ints(&[3]))]).unwrap_err();
    assert!(
        matches!(&error, AdminError::Unavailable { area } if area == "links"),
        "{error:?}"
    );
    assert!(world.bulk.screens.borrow().is_empty());
    assert!(world.write_scope.used.borrow().is_empty());
}

#[test]
fn links_bulk_base_is_bare_manager() {
    let world = world();
    let url = redirect_of(bulk(
        &world,
        vec![
            ("action", s("delete")),
            ("ids", ints(&[3])),
            ("list", map(&[("orderby", s("name")), ("cat_id", s("2"))])),
        ],
    ));
    assert_eq!(url, "link-manager.php?deleted=1");
    // The screen is entered with the list's query.
    assert_eq!(
        world.bulk.screens.borrow()[0],
        (
            "link-manager".to_owned(),
            vec![
                ("orderby".to_owned(), "name".to_owned()),
                ("cat_id".to_owned(), "2".to_owned()),
            ],
            None,
        )
    );
}

#[test]
fn links_bulk_delete_port_failure_is_link_write_failed() {
    let world = world();
    world.bookmark_writes.fail.set(true);
    let (code, status, _) = handler(
        bulk(
            &world,
            vec![("action", s("delete")), ("ids", ints(&[3, 4]))],
        )
        .unwrap_err(),
    );
    assert_eq!((code.as_str(), status), ("link_write_failed", 500));
    // The batch stops at the failure.
    assert_eq!(deleted(&world), vec![3]);
}

#[test]
fn links_bulk_write_died_is_link_write_died() {
    let world = world();
    *world.write_scope.die.borrow_mut() = Some(("<p>Stopped</p>".to_owned(), 0));
    let (code, status, message) =
        handler(bulk(&world, vec![("action", s("delete")), ("ids", ints(&[3]))]).unwrap_err());
    assert_eq!((code.as_str(), status), ("link_write_died", 500));
    assert_eq!(message, "Stopped");
}

#[test]
fn links_bulk_hooks_in_order() {
    let world = world();
    redirect_of(bulk(
        &world,
        vec![("action", s("delete")), ("ids", ints(&[3]))],
    ));
    assert_eq!(
        world.journal.borrow().clone(),
        vec![
            "run:link:enter",
            "current_screen",
            "delete_link",
            "run:link:exit"
        ]
    );

    let world = self::world();
    redirect_of(bulk(
        &world,
        vec![("action", s("export")), ("ids", ints(&[3]))],
    ));
    assert_eq!(
        world.journal.borrow().clone(),
        vec![
            "run:link:enter",
            "current_screen",
            "handle_bulk_actions-link-manager",
            "run:link:exit",
        ]
    );
}

#[test]
fn links_bulk_signed_out_401_forbidden_403_before_anything() {
    let world = unbound();
    let mut c = call(
        Value::map([("action", s("delete")), ("ids", ints(&[3]))]),
        &[],
        &[],
    );
    c.user = None;
    let (code, status, _) = handler(route(&world).handle(&c).unwrap_err());
    assert_eq!((code.as_str(), status), ("rest_not_logged_in", 401));

    // The Link Manager off: nobody has `manage_links`.
    let world = Rc::new(World::default());
    world.bind(&["links"]);
    let (code, status, _) =
        handler(bulk(&world, vec![("action", s("delete")), ("ids", ints(&[3]))]).unwrap_err());
    assert_eq!((code.as_str(), status), ("link_forbidden", 403));
    assert!(world.bulk.screens.borrow().is_empty());
    assert!(world.bookmark_writes.calls.borrow().is_empty());
}

#[test]
fn links_bulk_missing_action_400() {
    let world = world();
    let reply = bulk(&world, vec![("ids", ints(&[3]))]).expect("the REST envelope");
    assert_eq!(reply.status, 400);
    assert_eq!(
        reply.body.get("code"),
        Some(&s("rest_missing_callback_param"))
    );
    assert!(world.bulk.screens.borrow().is_empty());
}

#[test]
fn bulk_links_rechecks_manage_links() {
    // `wp_admin_bulk_links()` asks again, in the screen, before it deletes anything.
    let world = Rc::new(World::default());
    world.bind(&["links"]);
    let p = world.factory()();
    let run = world
        .bulk
        .in_screen("link-manager", &[], None, &mut |handlers| {
            bulk_links(
                &p,
                Some(1),
                "delete",
                &["3".to_owned()],
                &format!("{ADMIN}link-manager.php"),
                handlers,
            )
        })
        .unwrap();
    let (code, status, _) = handler(run.result.unwrap_err());
    assert_eq!((code.as_str(), status), ("link_forbidden", 403));
    assert!(world.bookmark_writes.calls.borrow().is_empty());
}

#[test]
fn links_bulk_registered_as_operation_with_hooks() {
    let world = world();
    let (pages, routes) = (MemoryPageRegistry::new(), MemoryRouteRegistry::new());
    links_registrar(world.factory())(&pages, &routes);
    let route = routes
        .routes()
        .into_iter()
        .find(|r| r.name.as_str() == LINKS_BULK)
        .expect("the links-bulk route");
    assert_eq!(route.route, "/links/bulk");
    assert!(matches!(route.handler, RouteHandler::Operation(_)));
    assert_eq!(
        route.hooks,
        vec![
            "current_screen".to_owned(),
            "handle_bulk_actions-link-manager".to_owned(),
        ]
    );
}

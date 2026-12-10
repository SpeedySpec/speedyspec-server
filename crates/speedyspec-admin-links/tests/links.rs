//! The plain link routes: `POST links`, `POST` and `DELETE links/{id}`, `POST links/categories`.

mod support;

use std::rc::Rc;

use speedyspec_admin::{MemoryPageRegistry, MemoryRouteRegistry};
use speedyspec_admin_content::{FormValue, FormValues};
use speedyspec_admin_contracts::{AdminError, AdminReply, RouteHandler, RouteRegistry};
use speedyspec_admin_links::fields::{LINK_FIELDS, fields};
use speedyspec_admin_links::save::prepare_link;
use speedyspec_admin_links::{LINKS_CATEGORIES, LINKS_CREATE, LINKS_ITEM, links_registrar};
use speedyspec_operation_contracts::Value;
use speedyspec_php_serialize::{PhpKey, PhpValue};
use speedyspec_rest_contracts::RestMethod;
use support::fakes::{FakeHelpers, World, bookmark, call, s};

/// A world where the user may manage links (and the link categories, whose capabilities are all `manage_links`, as
/// WordPress registers `link_category`), with `links` and `terms` bound.
fn world() -> Rc<World> {
    let world = World::default();
    world.identity.allow(&["manage_links"]);
    world.bind(&["links", "terms"]);
    world
        .taxonomies
        .add_term_taxonomy("link_category", false, false, ["manage_links"; 4]);
    Rc::new(world)
}

/// The four plain route-method pairs: the route's name, the method and the path parameters.
const PAIRS: [(&str, RestMethod, bool); 4] = [
    (LINKS_CREATE, RestMethod::Post, false),
    (LINKS_ITEM, RestMethod::Post, true),
    (LINKS_ITEM, RestMethod::Delete, true),
    (LINKS_CATEGORIES, RestMethod::Post, false),
];

fn run(
    world: &Rc<World>,
    name: &str,
    method: RestMethod,
    body: Value,
    id: Option<&str>,
    user: Option<u64>,
) -> Result<AdminReply, AdminError> {
    let (pages, routes) = (MemoryPageRegistry::new(), MemoryRouteRegistry::new());
    links_registrar(world.factory())(&pages, &routes);
    let route = routes
        .routes()
        .into_iter()
        .find(|r| r.name.as_str() == name)
        .unwrap_or_else(|| panic!("the route {name}"));
    assert!(route.methods.contains(&method), "{name} {method:?}");
    let RouteHandler::Plain(handler) = route.handler else {
        panic!("{name} is a plain route");
    };
    let path: Vec<(&str, Value)> = id.map(|id| ("id", s(id))).into_iter().collect();
    let mut request = call(body, &[], &path);
    request.method = method;
    request.user = user;
    handler.handle(&request)
}

/// The body each pair needs to pass its arguments.
fn body(name: &str) -> Value {
    if name == LINKS_CATEGORIES {
        Value::map([("names", s("a"))])
    } else {
        Value::map([(
            "fields",
            Value::map([("link_url", s("https://w.org/")), ("link_name", s("W"))]),
        )])
    }
}

fn run_pair(
    world: &Rc<World>,
    pair: &(&str, RestMethod, bool),
    user: Option<u64>,
) -> Result<AdminReply, AdminError> {
    let (name, method, has_id) = pair;
    run(
        world,
        name,
        *method,
        body(name),
        has_id.then_some("5"),
        user,
    )
}

fn create(
    world: &Rc<World>,
    fields: Value,
    referer: Option<&str>,
) -> Result<AdminReply, AdminError> {
    let mut body = vec![("fields", fields)];
    if let Some(referer) = referer {
        body.push(("referer", s(referer)));
    }
    run(
        world,
        LINKS_CREATE,
        RestMethod::Post,
        Value::map(body),
        None,
        Some(1),
    )
}

fn categories(world: &Rc<World>, names: &str) -> Result<AdminReply, AdminError> {
    run(
        world,
        LINKS_CATEGORIES,
        RestMethod::Post,
        Value::map([("names", s(names))]),
        None,
        Some(1),
    )
}

fn ok(reply: Result<AdminReply, AdminError>) -> Value {
    let reply = reply.expect("an answer");
    assert_eq!(reply.status, 200, "{:?}", reply.body);
    reply.body
}

fn refused(reply: Result<AdminReply, AdminError>) -> (String, String, u16) {
    match reply {
        Err(AdminError::Handler {
            code,
            message,
            status,
        }) => (code, message, status),
        other => panic!("a refusal was expected: {other:?}"),
    }
}

fn unavailable(reply: Result<AdminReply, AdminError>) -> String {
    match reply {
        Err(AdminError::Unavailable { area }) => area,
        other => panic!("501 was expected: {other:?}"),
    }
}

fn target(redirect: &str) -> Value {
    Value::map([("redirect", s(redirect)), ("location", Value::Null)])
}

fn text(t: &str) -> PhpValue {
    PhpValue::Str(t.as_bytes().to_vec())
}

/// `$linkdata[ $key ]`.
fn field(linkdata: &PhpValue, key: &str) -> Option<PhpValue> {
    let PhpValue::Array(entries) = linkdata else {
        panic!("an array was expected: {linkdata:?}");
    };
    entries.iter().find_map(|(k, v)| match k {
        PhpKey::Str(k) if k == key.as_bytes() => Some(v.clone()),
        _ => None,
    })
}

fn keys(linkdata: &PhpValue) -> Vec<String> {
    let PhpValue::Array(entries) = linkdata else {
        panic!("an array was expected: {linkdata:?}");
    };
    entries
        .iter()
        .map(|(k, _)| match k {
            PhpKey::Str(k) => String::from_utf8_lossy(k).into_owned(),
            PhpKey::Int(i) => i.to_string(),
        })
        .collect()
}

fn no_port_called(world: &World) {
    assert!(world.bookmarks.calls.borrow().is_empty());
    assert!(world.bookmark_writes.calls.borrow().is_empty());
    assert!(world.term_writes.calls.borrow().is_empty());
    assert!(world.write_scope.used.borrow().is_empty());
}

const FORBIDDEN: &str = "Sorry, you are not allowed to edit the links for this site.";

#[test]
fn links_signed_out_401() {
    for pair in &PAIRS {
        let world = world();
        let (code, message, status) = refused(run_pair(&world, pair, None));
        assert_eq!(
            (code.as_str(), message.as_str(), status),
            (
                "rest_not_logged_in",
                "You are not currently logged in.",
                401
            ),
            "{pair:?}"
        );
        assert!(world.identity.checked().is_empty(), "{pair:?}");
        no_port_called(&world);
    }
}

#[test]
fn links_manager_off_403_no_port_called() {
    for pair in &PAIRS {
        let world = world();
        // `map_meta_cap()` maps `manage_links` to `do_not_allow` while the Link Manager is off.
        world.identity.allow(&[]);
        world.bookmarks.insert(bookmark(5, "W", "https://w.org/"));
        let (code, message, status) = refused(run_pair(&world, pair, Some(1)));
        assert_eq!(
            (code.as_str(), message.as_str(), status),
            ("link_forbidden", FORBIDDEN, 403),
            "{pair:?}"
        );
        assert_eq!(world.identity.checked(), ["manage_links"], "{pair:?}");
        no_port_called(&world);
    }
}

#[test]
fn create_added_true_redirect() {
    let world = world();
    let body = ok(create(
        &world,
        Value::map([("link_url", s("https://w.org/")), ("link_name", s("W"))]),
        None,
    ));
    assert_eq!(body, target("link-add.php?added=true"));
    assert_eq!(world.bookmark_writes.count("insert"), 1);
    assert_eq!(*world.write_scope.used.borrow(), ["run:link"]);
    // The route's check, then wp_admin_save_link()'s own.
    assert_eq!(world.identity.checked(), ["manage_links", "manage_links"]);
}

#[test]
fn create_without_url_no_added() {
    let world = world();
    let body = ok(create(&world, Value::map([("link_name", s("W"))]), None));
    assert_eq!(body, target("link-add.php"));
    assert_eq!(world.bookmark_writes.count("insert"), 1);
}

#[test]
fn create_referer_cases() {
    let cases = [
        ("", "link-add.php?added=true"),
        ("/wp-admin/link-manager.php", "link-manager.php?added=true"),
        ("link-manager.php", "link-manager.php?added=true"),
        ("//evil.example/", "link-add.php?added=true"),
    ];
    for (referer, redirect) in cases {
        let world = world();
        let body = ok(create(
            &world,
            Value::map([("link_url", s("https://w.org/"))]),
            Some(referer),
        ));
        assert_eq!(body, target(redirect), "{referer}");
    }
}

#[test]
fn create_prepare_escapes_and_visible_y() {
    let world = world();
    ok(create(
        &world,
        Value::map([
            ("link_name", s("<b>A&B</b>")),
            ("link_url", s("https://w.org/a b")),
            ("link_description", s("it's")),
            ("link_visible", s("maybe")),
            ("link_image", s("<i>")),
            ("link_rss", s("https://w.org/feed?a=1&b=2")),
        ]),
        None,
    ));
    let linkdata = world.bookmark_writes.linkdata(0);
    assert_eq!(
        keys(&linkdata),
        [
            "link_name",
            "link_url",
            "link_description",
            "link_visible",
            "link_image",
            "link_rss"
        ]
    );
    assert_eq!(
        field(&linkdata, "link_name"),
        Some(text("&lt;b&gt;A&amp;B&lt;/b&gt;"))
    );
    assert_eq!(
        field(&linkdata, "link_url"),
        Some(text("https://w.org/a%20b"))
    );
    // wp_slash() of the prepared fields.
    assert_eq!(field(&linkdata, "link_description"), Some(text("it\\'s")));
    assert_eq!(field(&linkdata, "link_visible"), Some(text("Y")));
    assert_eq!(field(&linkdata, "link_image"), Some(text("&lt;i&gt;")));
    assert_eq!(
        field(&linkdata, "link_rss"),
        Some(text("https://w.org/feed?a=1&#038;b=2"))
    );

    // Directly: `N` stays, the missing fields are added empty, and an edited link gets its id.
    let h = FakeHelpers::default();
    let mut given = FormValues::default();
    given
        .0
        .insert("link_visible".to_owned(), FormValue::Text("N".to_owned()));
    let prepared = prepare_link(&h, 7, given);
    let names: Vec<&str> = prepared.0.keys().map(String::as_str).collect();
    assert_eq!(
        names,
        [
            "link_visible",
            "link_url",
            "link_name",
            "link_image",
            "link_rss",
            "link_id"
        ]
    );
    assert_eq!(
        prepared.get("link_visible"),
        Some(&FormValue::Text("N".to_owned()))
    );
    assert_eq!(
        prepared.get("link_id"),
        Some(&FormValue::Text("7".to_owned()))
    );
    assert_eq!(
        prepare_link(&h, 0, FormValues::default()).get("link_id"),
        None
    );
}

#[test]
fn fields_drop_unknown_and_wrong_types() {
    assert_eq!(LINK_FIELDS.len(), 11);
    let got = fields(&Value::map([
        ("acme", s("x")),
        ("link_url", Value::List(vec![s("a")])),
        ("link_notes", Value::Null),
        ("link_rating", Value::Int(5)),
        ("link_visible", Value::Bool(true)),
        ("link_target", Value::Float(1.5)),
        ("link_name", s("A")),
        ("link_rel", Value::Bool(false)),
    ]));
    let pairs: Vec<(&str, &FormValue)> = got.0.iter().map(|(k, v)| (k.as_str(), v)).collect();
    let t = |v: &str| FormValue::Text(v.to_owned());
    assert_eq!(
        pairs,
        [
            ("link_name", &t("A")),
            ("link_target", &t("1.5")),
            ("link_visible", &t("1")),
            ("link_rel", &t("")),
            ("link_rating", &t("5")),
        ]
    );
    assert_eq!(fields(&Value::Null), FormValues::default());
    assert_eq!(fields(&Value::List(vec![s("a")])), FormValues::default());
}

#[test]
fn fields_link_category_list_of_strings() {
    let t = |v: &str| FormValue::Text(v.to_owned());
    let got = fields(&Value::map([(
        "link_category",
        Value::List(vec![
            Value::Int(2),
            s("3"),
            Value::Null,
            Value::List(vec![Value::Int(4)]),
            Value::Bool(true),
        ]),
    )]));
    assert_eq!(
        got.get("link_category"),
        Some(&FormValue::List(vec![t("2"), t("3"), t("1")]))
    );
    let keyed = fields(&Value::map([(
        "link_category",
        Value::map([("a", Value::Int(7))]),
    )]));
    assert_eq!(
        keyed.get("link_category"),
        Some(&FormValue::List(vec![t("7")]))
    );
    let scalar = fields(&Value::map([("link_category", s("2"))]));
    assert_eq!(scalar.get("link_category"), None);
}

#[test]
fn update_missing_404() {
    let world = world();
    let (code, message, status) = refused(run(
        &world,
        LINKS_ITEM,
        RestMethod::Post,
        body(LINKS_ITEM),
        Some("5"),
        Some(1),
    ));
    assert_eq!(
        (code.as_str(), message.as_str(), status),
        ("link_missing", "Link not found.", 404)
    );
    assert_eq!(*world.bookmarks.calls.borrow(), ["get:5"]);
    assert!(world.bookmark_writes.calls.borrow().is_empty());
    assert!(world.write_scope.used.borrow().is_empty());
}

#[test]
fn update_answers_link_manager() {
    let world = world();
    world.bookmarks.insert(bookmark(5, "W", "https://w.org/"));
    let body = ok(run(
        &world,
        LINKS_ITEM,
        RestMethod::Post,
        body(LINKS_ITEM),
        Some("5"),
        Some(1),
    ));
    assert_eq!(body, target("link-manager.php"));
    assert_eq!(world.bookmark_writes.count("update"), 1);
    assert_eq!(world.bookmark_writes.count("insert"), 0);
    let linkdata = world.bookmark_writes.linkdata(0);
    assert_eq!(field(&linkdata, "link_id"), Some(PhpValue::Int(5)));
    assert_eq!(*world.write_scope.used.borrow(), ["run:link"]);
}

#[test]
fn delete_no_existence_check() {
    let world = world();
    let body = ok(run(
        &world,
        LINKS_ITEM,
        RestMethod::Delete,
        Value::Null,
        Some("99"),
        Some(1),
    ));
    assert_eq!(body, target("link-manager.php"));
    assert!(world.bookmarks.calls.borrow().is_empty());
    let calls = world.bookmark_writes.calls.borrow();
    assert_eq!(calls.len(), 1);
    assert_eq!((calls[0].method, calls[0].id), ("delete", 99));
    assert_eq!(world.identity.checked(), ["manage_links", "manage_links"]);
}

#[test]
fn write_died_is_link_write_died_500() {
    for pair in &PAIRS {
        let world = world();
        world.bookmarks.insert(bookmark(5, "W", "https://w.org/"));
        *world.write_scope.die.borrow_mut() = Some(("<p>Plugin &amp; died.</p>".to_owned(), 200));
        let (code, message, status) = refused(run_pair(&world, pair, Some(1)));
        // The scope strips the tags; the route's one text pass decodes the entities.
        assert_eq!(
            (code.as_str(), message.as_str(), status),
            ("link_write_died", "Plugin & died.", 500),
            "{pair:?}"
        );
    }
}

#[test]
fn write_throw_is_link_write_failed() {
    let pairs = &PAIRS[..3];
    for pair in pairs {
        let world = world();
        world.bookmarks.insert(bookmark(5, "W", "https://w.org/"));
        world.bookmark_writes.fail.set(true);
        let (code, message, status) = refused(run_pair(&world, pair, Some(1)));
        assert_eq!(
            (code.as_str(), message.as_str(), status),
            (
                "link_write_failed",
                "An error has occurred. Please reload the page and try again.",
                500
            ),
            "{pair:?}"
        );
    }
    let world = world();
    *world.term_writes.answer.borrow_mut() = support::fakes::TermWriteAnswer::Failed;
    let (code, _, status) = refused(categories(&world, "a"));
    assert_eq!((code.as_str(), status), ("link_write_failed", 500));
}

#[test]
fn categories_comma_split_skip_empty() {
    let world = world();
    let body = ok(categories(&world, "a, ,b"));
    assert_eq!(
        body,
        Value::map([(
            "categories",
            Value::List(vec![
                Value::map([("id", Value::Int(101)), ("name", s("a"))]),
                Value::map([("id", Value::Int(102)), ("name", s("b"))]),
            ]),
        )])
    );
    let calls = world.term_writes.calls.borrow();
    let inserted: Vec<(&str, &str, &PhpValue)> = calls
        .iter()
        .map(|c| (c.name.as_str(), c.taxonomy.as_str(), &c.args))
        .collect();
    let none = PhpValue::Array(Vec::new());
    assert_eq!(
        inserted,
        [("a", "link_category", &none), ("b", "link_category", &none)]
    );
    assert_eq!(*world.write_scope.used.borrow(), ["run:link"]);
    assert_eq!(world.identity.checked(), ["manage_links", "manage_links"]);
}

#[test]
fn categories_duplicate_skipped() {
    let world = world();
    world.term_writes.existing.borrow_mut().push("a".to_owned());
    let body = ok(categories(&world, "a,b"));
    assert_eq!(
        body,
        Value::map([(
            "categories",
            Value::List(vec![Value::map([
                ("id", Value::Int(101)),
                ("name", s("b"))
            ])]),
        )])
    );
    assert_eq!(world.term_writes.count("insert"), 2);

    let world = self::world();
    world.term_writes.existing.borrow_mut().push("a".to_owned());
    let body = ok(categories(&world, "a"));
    assert_eq!(body, Value::map([("categories", Value::List(Vec::new()))]));
}

#[test]
fn categories_name_esc_html() {
    let world = world();
    let body = ok(categories(&world, " <b>x</b> "));
    assert_eq!(
        body,
        Value::map([(
            "categories",
            Value::List(vec![Value::map([
                ("id", Value::Int(101)),
                ("name", s("&lt;b&gt;x&lt;/b&gt;"))
            ])]),
        )])
    );
    // Passed as typed, trimmed, unslashed.
    assert_eq!(world.term_writes.calls.borrow()[0].name, "<b>x</b>");
}

#[test]
fn categories_term_forbidden_403() {
    // `link_category`'s `manage_terms` refused.
    let world = World::default();
    world.identity.allow(&["manage_links"]);
    world.bind(&["terms"]);
    world.taxonomies.add_term_taxonomy(
        "link_category",
        false,
        false,
        ["manage_link_categories"; 4],
    );
    let world = Rc::new(world);
    let (code, message, status) = refused(categories(&world, "a"));
    assert_eq!(
        (code.as_str(), message.as_str(), status),
        (
            "term_forbidden",
            "Sorry, you are not allowed to manage terms in this taxonomy.",
            403
        )
    );
    assert_eq!(
        world.identity.checked(),
        ["manage_links", "manage_link_categories"]
    );
    assert!(world.term_writes.calls.borrow().is_empty());

    // `link_category` not registered.
    let world = World::default();
    world.identity.allow(&["manage_links"]);
    world.bind(&["terms"]);
    let world = Rc::new(world);
    let (code, _, status) = refused(categories(&world, "a"));
    assert_eq!((code.as_str(), status), ("term_forbidden", 403));
    assert!(world.term_writes.calls.borrow().is_empty());
}

#[test]
fn links_unbound_501_after_403() {
    for pair in &PAIRS[..3] {
        let world = world();
        world.unbind("links");
        world.identity.allow(&[]);
        let (code, _, status) = refused(run_pair(&world, pair, Some(1)));
        assert_eq!((code.as_str(), status), ("link_forbidden", 403), "{pair:?}");

        world.identity.allow(&["manage_links"]);
        assert_eq!(
            unavailable(run_pair(&world, pair, Some(1))),
            "links",
            "{pair:?}"
        );
        no_port_called(&world);
    }
    // Add New Category needs no links area.
    let world = world();
    world.unbind("links");
    ok(categories(&world, "a"));
}

#[test]
fn categories_terms_unbound_501() {
    let world = world();
    world.unbind("terms");
    world.identity.allow(&[]);
    let (code, _, status) = refused(categories(&world, "a"));
    assert_eq!((code.as_str(), status), ("link_forbidden", 403));

    world.identity.allow(&["manage_links"]);
    assert_eq!(unavailable(categories(&world, "a")), "terms");
    // The registry alone: the term writes are still unbound.
    world.bind(&["taxonomies"]);
    assert_eq!(unavailable(categories(&world, "a")), "terms");
    no_port_called(&world);
}

#[test]
fn categories_names_required() {
    let world = world();
    let reply = run(
        &world,
        LINKS_CATEGORIES,
        RestMethod::Post,
        Value::map([("acme", s("a"))]),
        None,
        None,
    )
    .expect("the REST server's answer");
    // The arguments are checked before the permission callback.
    assert_eq!(reply.status, 400);
    assert_eq!(
        reply.body.get("code"),
        Some(&s("rest_missing_callback_param"))
    );
}

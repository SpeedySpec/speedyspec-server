//! `POST dashboard/quick-draft`: the reference's `test_quick_draft_*` (the fields saved, the empty notice, the post
//! checks), with the posts, the post editing facade, the hooks and the helpers as fakes; the drafts list, the next
//! auto-draft and the user option, and the route with its areas unbound.

mod support;

use std::rc::Rc;

use speedyspec_admin::{MemoryPageRegistry, MemoryRouteRegistry};
use speedyspec_admin_contracts::{
    AdminError, AdminReply, PageRegistry, RouteHandler, RouteRegistry,
};
use speedyspec_admin_dashboard::{QUICK_DRAFT, dashboard_operations, dashboard_registrar};
use speedyspec_operation_contracts::Value;
use speedyspec_php_serialize::{PhpKey, PhpValue};
use speedyspec_rest_contracts::RestMethod;
use speedyspec_wp_posts_contracts::{EditRefused, Post, PostId, PostStatusName, PostTypeName};
use support::fakes::{World, call, dashboard_page, s};

const OPTION: &str = "dashboard_quick_press_last_post_id";

/// The six keys `edit_post()` is given, in the reference's order.
const KEYS: [&str; 6] = [
    "post_ID",
    "post_type",
    "post_title",
    "content",
    "comment_status",
    "ping_status",
];

fn post(id: u64, post_type: &str, status: &str, author: u64) -> Post {
    Post {
        id: PostId(id),
        author,
        post_type: PostTypeName::new(post_type),
        status: PostStatusName::new(status),
        ..Post::default()
    }
}

/// User 1 on a site with the Dashboard registered (`read`), allowed to read it, create and edit posts; the post
/// areas bound; post 5 the user's Quick Draft auto-draft, kept in the user option; the facade writing the posts.
fn world() -> Rc<World> {
    let world = World::with_types();
    world.identity.allow(&["read", "edit_posts", "edit_post"]);
    world
        .pages
        .register(dashboard_page("index.php", "read", None))
        .unwrap();
    world.bind(&["post-query", "post-editing"]);
    world.posts.insert(post(5, "post", "auto-draft", 1));
    world
        .helpers
        .user_option_values
        .borrow_mut()
        .insert(OPTION.to_owned(), s("5"));
    *world.editing.posts.borrow_mut() = Some(world.posts.clone());
    Rc::new(world)
}

/// `POST dashboard/quick-draft` with `body`, as `user`.
fn run_as(world: &Rc<World>, body: Value, user: Option<u64>) -> Result<AdminReply, AdminError> {
    let (pages, routes) = (MemoryPageRegistry::new(), MemoryRouteRegistry::new());
    dashboard_registrar(world.factory())(&pages, &routes);
    let route = routes
        .routes()
        .into_iter()
        .find(|r| r.name.as_str() == QUICK_DRAFT)
        .expect("the quick draft route");
    assert_eq!(route.methods, [RestMethod::Post]);
    assert!(matches!(route.handler, RouteHandler::Operation(_)));
    assert_eq!(route.hooks, ["dashboard_recent_drafts_query_args"]);
    let handler = dashboard_operations(world.factory())
        .into_iter()
        .find(|o| o.spec.name.as_str() == QUICK_DRAFT)
        .expect("the quick draft operation")
        .handler;
    let mut request = call(body, &[], &[]);
    request.user = user;
    handler.handle(&request)
}

fn run(world: &Rc<World>, body: Value) -> Result<AdminReply, AdminError> {
    run_as(world, body, Some(1))
}

fn draft(title: &str, content: &str) -> Value {
    Value::map([("title", s(title)), ("content", s(content))])
}

/// The answer of a save that went through, as user 1.
fn saved(world: &Rc<World>, body: Value) -> Value {
    let reply = run(world, body).expect("the quick draft");
    assert_eq!(reply.status, 200);
    reply.body
}

fn text(value: &str) -> PhpValue {
    PhpValue::Str(value.as_bytes().to_vec())
}

fn edited(world: &World, name: &str) -> Option<PhpValue> {
    world.editing.field(0, name)
}

fn notice(kind: &str, message: &str) -> Value {
    Value::map([("type", s(kind)), ("message", s(message))])
}

fn assert_error(result: Result<AdminReply, AdminError>, code: &str, message: &str, status: u16) {
    match result {
        Err(AdminError::Handler {
            code: got,
            message: said,
            status: was,
        }) => assert_eq!((got.as_str(), said.as_str(), was), (code, message, status)),
        other => panic!("expected {code}, got {other:?}"),
    }
}

fn invalid_post(result: Result<AdminReply, AdminError>) {
    assert_error(
        result,
        "rest_quick_draft_invalid_post",
        "Unable to submit this form, please refresh and try again.",
        400,
    );
}

/// Nothing was saved, created or kept.
fn nothing_written(world: &World) {
    assert!(world.editing.edits.borrow().is_empty());
    assert!(world.editing.defaults.borrow().is_empty());
    assert!(world.helpers.updated_user_options.borrow().is_empty());
}

/// A `WP_Post` as `get_posts()` returns it, with the fields the drafts list reads.
fn draft_row(id: i64, content: &str) -> PhpValue {
    let key = |k: &str| PhpKey::Str(k.as_bytes().to_vec());
    PhpValue::Object {
        class: "WP_Post".to_owned(),
        properties: vec![
            (key("ID"), PhpValue::Int(id)),
            (key("post_content"), text(content)),
        ],
    }
}

#[test]
fn quick_draft_saves_fields() {
    let world = world();
    world.helpers.comment_statuses.borrow_mut().extend([
        ("comment".to_owned(), "closed".to_owned()),
        ("pingback".to_owned(), "open".to_owned()),
    ]);

    let answer = saved(
        &world,
        draft("Hello \"world\"", "It's one\nLine two\r\nLine 3\r"),
    );

    assert_eq!(world.editing.edits.borrow().len(), 1);
    assert_eq!(world.editing.keys(0), KEYS);
    assert_eq!(edited(&world, "post_ID"), Some(PhpValue::Int(5)));
    assert_eq!(edited(&world, "post_type"), Some(text("post")));
    assert_eq!(
        edited(&world, "post_title"),
        Some(text("Hello \\\"world\\\""))
    );
    assert_eq!(
        edited(&world, "content"),
        Some(text(
            "<!-- wp:paragraph -->It\\'s one<br />Line two<br />Line 3<!-- /wp:paragraph -->"
        ))
    );
    assert_eq!(edited(&world, "comment_status"), Some(text("closed")));
    assert_eq!(edited(&world, "ping_status"), Some(text("open")));
    // The user may edit the post: `edit_post` asked with its id.
    assert!(
        world
            .identity
            .checks
            .borrow()
            .contains(&("edit_post".to_owned(), vec![Value::Int(5)]))
    );

    // The key order of the answer, the success notice, and a new auto-draft kept for the next draft.
    match &answer {
        Value::Map(map) => assert_eq!(
            map.keys().map(String::as_str).collect::<Vec<_>>(),
            ["notice", "drafts", "postId"]
        ),
        other => panic!("{other:?}"),
    }
    assert_eq!(
        answer.get("notice"),
        Some(&notice("success", "Draft created successfully."))
    );
    assert_eq!(answer.get("postId"), Some(&Value::Int(100)));
    assert_eq!(
        *world.editing.defaults.borrow(),
        [("post".to_owned(), true)]
    );
    assert_eq!(
        *world.helpers.updated_user_options.borrow(),
        [(1, OPTION.to_owned(), Value::Int(100))]
    );
    assert_eq!(*world.helpers.post_id_globals.borrow(), [100]);
}

#[test]
fn quick_draft_title_only_spaces_kept() {
    let world = world();
    saved(&world, draft("  Title ", ""));
    assert_eq!(world.editing.keys(0), KEYS);
    assert_eq!(edited(&world, "post_title"), Some(text("  Title ")));
    assert_eq!(edited(&world, "content"), Some(text("")));
}

#[test]
fn quick_draft_existing_paragraph_not_rewrapped() {
    let world = world();
    let content = " <!-- wp:paragraph --><p>Hi</p>\n<!-- /wp:paragraph --> ";
    saved(&world, draft("Block", content));
    // The content as given, untrimmed (only slashed).
    assert_eq!(edited(&world, "content"), Some(text(content)));
}

#[test]
fn quick_draft_classic_editor_not_wrapped() {
    let world = world();
    world
        .helpers
        .classic_editor_types
        .borrow_mut()
        .push("post".to_owned());
    saved(&world, draft("Classic", " One\nTwo "));
    assert_eq!(edited(&world, "content"), Some(text(" One\nTwo ")));
}

#[test]
fn quick_draft_empty_is_200_notice() {
    for (title, content) in [("   ", "\n"), (" ", "0"), ("0", ""), ("", "")] {
        let world = world();
        let answer = saved(&world, draft(title, content));
        assert_eq!(
            answer.get("notice"),
            Some(&notice(
                "error",
                "Cannot create a draft post with empty title and content."
            )),
            "{title:?} {content:?}"
        );
        // The same auto-draft, untouched and reused; no save, no new auto-draft, no option written.
        assert_eq!(answer.get("postId"), Some(&Value::Int(5)));
        nothing_written(&world);
        assert_eq!(world.posts.posts.borrow()[&5].status.as_str(), "auto-draft");
        assert_eq!(*world.helpers.post_id_globals.borrow(), [5]);
        assert!(answer.get("drafts").is_some());
    }
}

#[test]
fn quick_draft_no_auto_draft_400() {
    let world = world();
    world.helpers.user_option_values.borrow_mut().clear();
    invalid_post(run(&world, draft("x", "")));
    nothing_written(&world);
    assert!(world.hooks.filters.borrow().is_empty());
}

#[test]
fn quick_draft_published_post_400() {
    let world = world();
    world.posts.insert(post(6, "post", "publish", 1));
    let mut body = draft("x", "");
    if let Value::Map(map) = &mut body {
        map.insert("postId".to_owned(), Value::Int(6));
    }
    invalid_post(run(&world, body));
    nothing_written(&world);
}

#[test]
fn quick_draft_other_users_auto_draft_400() {
    let world = world();
    world.posts.insert(post(7, "post", "auto-draft", 2));
    world.posts.insert(post(8, "page", "auto-draft", 1));
    for id in [7, 8, 404] {
        let mut body = draft("Mine", "");
        if let Value::Map(map) = &mut body {
            map.insert("postId".to_owned(), Value::Int(id));
        }
        invalid_post(run(&world, body));
    }
    nothing_written(&world);
    assert_eq!(world.posts.posts.borrow()[&7].status.as_str(), "auto-draft");
}

#[test]
fn quick_draft_post_id_negative_400_out_of_bounds() {
    let world = world();
    let reply = run(&world, Value::map([("postId", Value::Int(-1))])).unwrap();
    assert_eq!(reply.status, 400);
    assert_eq!(reply.body.get("code"), Some(&s("rest_invalid_param")));
    let detail = reply
        .body
        .get("data")
        .and_then(|d| d.get("details"))
        .and_then(|d| d.get("postId"))
        .cloned()
        .unwrap();
    assert_eq!(detail.get("code"), Some(&s("rest_out_of_bounds")));
    assert!(world.identity.checked().is_empty());
    nothing_written(&world);
}

#[test]
fn quick_draft_edit_refused_died_passes_status() {
    let world = world();
    *world.editing.refuse.borrow_mut() = Some(EditRefused::Died {
        message: "<b>Sorry</b>, you are not allowed to edit this item.".to_owned(),
        status: 409,
    });
    assert_error(
        run(&world, draft("x", "")),
        "wp_die",
        "<b>Sorry</b>, you are not allowed to edit this item.",
        409,
    );
    // No drafts list, no next auto-draft.
    assert!(world.hooks.filters.borrow().is_empty());
    assert!(world.editing.defaults.borrow().is_empty());

    let world = self::world();
    *world.editing.refuse.borrow_mut() = Some(EditRefused::Error {
        code: "acme_refused".to_owned(),
        message: "Refused &amp; kept".to_owned(),
        status: None,
    });
    assert_error(
        run(&world, draft("x", "")),
        "acme_refused",
        "Refused &amp; kept",
        500,
    );
}

#[test]
fn quick_draft_cannot_edit_403() {
    let world = world();
    world.identity.refused_ids.borrow_mut().push(5);
    assert_error(
        run(&world, draft("x", "")),
        "quick_draft_cannot_edit",
        "Sorry, you are not allowed to edit this post.",
        403,
    );
    nothing_written(&world);
}

#[test]
fn quick_draft_fires_no_admin_init() {
    let world = world();
    saved(&world, draft("Hello", ""));
    // Only the drafts list's filter: no menu, no `admin_init`, no `load-post.php`, no screen (the classic
    // environment fake panics when entered).
    assert_eq!(
        *world.hooks.filters.borrow(),
        ["dashboard_recent_drafts_query_args"]
    );
    assert!(world.helpers.applied.borrow().is_empty());
}

#[test]
fn drafts_three_of_four_view_all() {
    let world = world();
    for (id, title) in [
        (11, "One &amp; more"),
        (12, "Two"),
        (13, "Three"),
        (14, "Four"),
    ] {
        world
            .helpers
            .titles
            .borrow_mut()
            .insert(id, title.to_owned());
        world.helpers.edit_links.borrow_mut().insert(
            id,
            format!("https://example.test/wp-admin/post.php?post={id}&amp;action=edit"),
        );
    }
    *world.post_query.rows.borrow_mut() = vec![
        draft_row(
            11,
            "one two three four five six seven eight nine ten eleven",
        ),
        draft_row(12, ""),
        draft_row(13, "short"),
        draft_row(14, "never read"),
    ];

    let answer = saved(&world, draft("Hello", ""));
    let drafts = answer.get("drafts").expect("the drafts").clone();
    let first = Value::map([
        ("id", Value::Int(11)),
        ("title", s("One & more")),
        ("url", s("post.php?post=11&action=edit")),
        ("ariaLabel", s("Edit \u{201c}One & more\u{201d}")),
        ("date", s("F j, Y@11")),
        ("isoDate", s("c@11")),
        (
            "excerpt",
            s("one two three four five six seven eight nine ten\u{2026}"),
        ),
    ]);
    let items = match drafts.get("items") {
        Some(Value::List(items)) => items.clone(),
        other => panic!("{other:?}"),
    };
    assert_eq!(items.len(), 3);
    assert_eq!(items[0], first);
    match &items[0] {
        Value::Map(map) => assert_eq!(
            map.keys().map(String::as_str).collect::<Vec<_>>(),
            [
                "id",
                "title",
                "url",
                "ariaLabel",
                "date",
                "isoDate",
                "excerpt"
            ]
        ),
        other => panic!("{other:?}"),
    }
    assert_eq!(items[1].get("excerpt"), Some(&s("")));
    assert_eq!(items[2].get("id"), Some(&Value::Int(13)));
    assert_eq!(
        drafts.get("viewAll"),
        Some(&s("edit.php?post_status=draft"))
    );

    // Three or fewer: no "View all".
    let world = self::world();
    *world.post_query.rows.borrow_mut() =
        vec![draft_row(11, ""), draft_row(12, ""), draft_row(13, "")];
    let answer = saved(&world, draft("Hello", ""));
    let drafts = answer.get("drafts").unwrap();
    assert_eq!(drafts.get("viewAll"), Some(&Value::Null));
    match drafts {
        Value::Map(map) => assert_eq!(
            map.keys().map(String::as_str).collect::<Vec<_>>(),
            ["items", "viewAll"]
        ),
        other => panic!("{other:?}"),
    }

    // None: an empty list.
    let world = self::world();
    let answer = saved(&world, draft("Hello", ""));
    assert_eq!(
        answer.get("drafts").and_then(|d| d.get("items")),
        Some(&Value::List(Vec::new()))
    );
}

#[test]
fn drafts_filter_args_used() {
    let world = world();
    world.helpers.with_context.borrow_mut().insert(
        ("10".to_owned(), "draft_length".to_owned()),
        "2 words".to_owned(),
    );
    *world.post_query.rows.borrow_mut() = vec![draft_row(11, "one two three")];
    *world.hooks.respond.borrow_mut() = Some(Rc::new(|hook: &str, args: &[Value]| {
        (hook == "dashboard_recent_drafts_query_args").then(|| {
            let mut args = args[0].clone();
            if let Value::Map(map) = &mut args {
                map.insert("posts_per_page".to_owned(), Value::Int(10));
                map.insert("post_type".to_owned(), s("page"));
            }
            args
        })
    }));

    let answer = saved(&world, draft("Hello", ""));

    // The filter is given the reference's arguments, in order.
    let calls = world.hooks.calls.borrow();
    let (hook, args) = &calls[0];
    assert_eq!(hook, "dashboard_recent_drafts_query_args");
    assert_eq!(
        args[0],
        Value::map([
            ("post_type", s("post")),
            ("post_status", s("draft")),
            ("author", Value::Int(1)),
            ("posts_per_page", Value::Int(4)),
            ("orderby", s("modified")),
            ("order", s("DESC")),
        ])
    );
    // What it answered is what `get_posts()` is given.
    assert_eq!(
        world.post_query.arg(0, "posts_per_page"),
        Some(PhpValue::Int(10))
    );
    assert_eq!(world.post_query.arg(0, "post_type"), Some(text("page")));
    assert_eq!(world.post_query.arg(0, "author"), Some(PhpValue::Int(1)));
    // `(int) _x( '10', 'draft_length' )`: "2 words" is 2.
    assert_eq!(
        answer
            .get("drafts")
            .and_then(|d| d.get("items"))
            .and_then(|i| match i {
                Value::List(items) => items.first().cloned(),
                _ => None,
            })
            .and_then(|item| item.get("excerpt").cloned()),
        Some(s("one two\u{2026}"))
    );
}

#[test]
fn super_admin_not_member_no_option_write() {
    // No option yet: the auto-draft is named by `postId`; the next one is created and, for a user of the site, kept.
    for member in [false, true] {
        let world = world();
        world.helpers.user_option_values.borrow_mut().clear();
        if !member {
            world.helpers.not_members.borrow_mut().push(1);
        }
        let answer = saved(
            &world,
            Value::map([("title", s("Hello")), ("postId", Value::Int(5))]),
        );
        assert_eq!(answer.get("postId"), Some(&Value::Int(100)));
        assert_eq!(world.editing.defaults.borrow().len(), 1);
        let written = world.helpers.updated_user_options.borrow().clone();
        if member {
            assert_eq!(written, [(1, OPTION.to_owned(), Value::Int(100))]);
        } else {
            assert!(written.is_empty());
        }
        assert_eq!(*world.helpers.post_id_globals.borrow(), [100]);
    }
}

#[test]
fn post_editing_unbound_501_nothing_written() {
    // Signed out and not allowed come first.
    let world = world();
    world.unbind("post-editing");
    assert_error(
        run_as(&world, draft("x", ""), None),
        "rest_not_logged_in",
        "You are not currently logged in.",
        401,
    );
    world.identity.allow(&["read"]);
    assert_error(
        run(&world, draft("x", "")),
        "rest_cannot_create",
        "Sorry, you are not allowed to create posts as this user.",
        403,
    );

    for (unbound, area) in [("post-editing", "post-editing"), ("post-query", "posts")] {
        let world = self::world();
        world.unbind(unbound);
        match run(&world, draft("x", "")) {
            Err(AdminError::Unavailable { area: got }) => assert_eq!(got, area),
            other => panic!("{other:?}"),
        }
        nothing_written(&world);
        assert_eq!(world.posts.reads.get(), 0);
        assert!(world.hooks.filters.borrow().is_empty());
        assert!(world.helpers.post_id_globals.borrow().is_empty());
    }
}

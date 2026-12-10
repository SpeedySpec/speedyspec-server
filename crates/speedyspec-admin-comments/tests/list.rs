//! `GET comments` (`get_items()` over `wp_admin_get_comments_list()`): the permission, the frame Rust builds (query,
//! title, heading, messages, error, no-items text, reply form, hotkeys, menu counts), the list mode, the parts the
//! `edit-comments` table builds, and the unbound areas.

mod support;

use std::rc::Rc;

use speedyspec_admin::{MemoryPageRegistry, MemoryRouteRegistry};
use speedyspec_admin_comments::list::{
    heading_post, list_messages, list_query, list_title, store_list_mode,
};
use speedyspec_admin_comments::{COMMENTS_LIST, comments_operations, comments_registrar};
use speedyspec_admin_content::ScalarQuery;
use speedyspec_admin_contracts::{
    AdminError, AdminReply, PlainRouteHandler, RouteName, RouteRegistry,
};
use speedyspec_operation_contracts::Value;
use speedyspec_rest_contracts::RestMethod;
use speedyspec_wp_comments_contracts::CommentCounts;
use speedyspec_wp_list_tables_contracts::{ListPart, ListTable};
use support::fakes::{World, call, comment, s};

/// The answer's keys, in the reference's order.
const KEYS: [&str; 21] = [
    "query",
    "title",
    "heading",
    "messages",
    "error",
    "columns",
    "caption",
    "classes",
    "views",
    "viewsHtml",
    "bulkActions",
    "filters",
    "search",
    "pagination",
    "items",
    "extra",
    "noItems",
    "replyForm",
    "hotkeys",
    "screenOptions",
    "menuCounts",
];

/// The parts the `edit-comments` table builds.
const TABLE_KEYS: [&str; 12] = [
    "columns",
    "caption",
    "classes",
    "views",
    "viewsHtml",
    "bulkActions",
    "filters",
    "search",
    "pagination",
    "items",
    "extra",
    "screenOptions",
];

/// Comments and users bound (the list table not), 3 comments awaiting moderation; the user may open the list.
fn world() -> Rc<World> {
    let world = World::with_types();
    world.bind(&["comments", "users"]);
    *world.comments.counts.borrow_mut() = CommentCounts {
        moderated: 3,
        ..CommentCounts::default()
    };
    world.identity.allow(&["edit_posts"]);
    Rc::new(world)
}

fn route(world: &Rc<World>) -> Rc<dyn PlainRouteHandler> {
    comments_operations(world.factory())
        .into_iter()
        .find(|o| o.spec.name.as_str() == COMMENTS_LIST)
        .unwrap()
        .handler
}

fn get_as(
    world: &Rc<World>,
    user: Option<u64>,
    query: &[(&str, Value)],
) -> Result<AdminReply, AdminError> {
    let mut c = call(Value::Null, query, &[]);
    c.method = RestMethod::Get;
    c.user = user;
    route(world).handle(&c)
}

/// The 200 answer of `GET comments?query`.
fn list(world: &Rc<World>, query: &[(&str, Value)]) -> Value {
    let reply = get_as(world, Some(1), query).expect("an answer");
    assert_eq!(reply.status, 200, "{:?}", reply.body);
    reply.body
}

fn keys(answer: &Value) -> Vec<String> {
    match answer {
        Value::Map(map) => map.keys().cloned().collect(),
        other => panic!("not a map: {other:?}"),
    }
}

fn at<'a>(answer: &'a Value, key: &str) -> &'a Value {
    answer
        .get(key)
        .unwrap_or_else(|| panic!("no {key} in {answer:?}"))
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

fn query(pairs: &[(&str, &str)]) -> ScalarQuery {
    ScalarQuery(
        pairs
            .iter()
            .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
            .collect(),
    )
}

fn strings(areas: &[&str]) -> Value {
    Value::List(areas.iter().map(|a| s(a)).collect())
}

#[test]
fn list_permission_401_403() {
    let world = world();
    let (code, status, _) = handler(get_as(&world, None, &[]).unwrap_err());
    assert_eq!((code.as_str(), status), ("rest_not_logged_in", 401));
    world.identity.allow(&[]);
    let (code, status, message) =
        handler(get_as(&world, Some(1), &[("mode", s("excerpt"))]).unwrap_err());
    assert_eq!((code.as_str(), status), ("rest_forbidden", 403));
    assert_eq!(message, "Sorry, you are not allowed to edit comments.");
    // Nothing read or stored before the permission.
    assert!(world.profiles.sets.borrow().is_empty());
    assert!(world.list_tables.requests.borrow().is_empty());
}

#[test]
fn list_tables_unbound_frame_and_unavailable() {
    let world = world();
    let answer = list(&world, &[]);
    let mut want: Vec<String> = KEYS.iter().map(|k| (*k).to_owned()).collect();
    want.push("unavailable".to_owned());
    assert_eq!(keys(&answer), want);
    for key in TABLE_KEYS {
        assert_eq!(at(&answer, key), &Value::Null, "{key}");
    }
    assert_eq!(
        at(&answer, "query"),
        &Value::map([("comment_status", s("all")), ("mode", s("list"))])
    );
    assert_eq!(at(&answer, "title"), &s("Comments (3)"));
    assert_eq!(
        at(&answer, "heading"),
        &Value::map([("post", Value::Null), ("search", Value::Null)])
    );
    assert_eq!(at(&answer, "messages"), &Value::List(Vec::new()));
    assert_eq!(at(&answer, "error"), &Value::Null);
    assert_eq!(at(&answer, "noItems"), &s("No comments found."));
    assert_eq!(
        at(&answer, "replyForm"),
        &Value::map([
            (
                "quicktags",
                Value::map([
                    ("id", s("replycontent")),
                    (
                        "buttons",
                        s("strong,em,link,block,del,ins,img,ul,ol,li,code,close")
                    ),
                ])
            ),
            ("unfilteredHtml", Value::Bool(false)),
        ])
    );
    assert_eq!(
        at(&answer, "hotkeys"),
        &Value::map([
            ("enabled", Value::Bool(false)),
            ("highlightFirst", Value::Bool(false)),
            ("highlightLast", Value::Bool(false)),
        ])
    );
    assert_eq!(
        at(&answer, "menuCounts"),
        &Value::map([("edit-comments.php", Value::Int(3))])
    );
    assert_eq!(at(&answer, "unavailable"), &strings(&["list-tables"]));

    // The comments area unbound too: no title, no menu counts.
    world.unbind("comments");
    let answer = list(&world, &[]);
    assert_eq!(at(&answer, "title"), &Value::Null);
    assert_eq!(at(&answer, "menuCounts"), &Value::Null);
    assert_eq!(
        at(&answer, "unavailable"),
        &strings(&["list-tables", "comments"])
    );
}

#[test]
fn list_no_items_by_status() {
    let world = world();
    for (status, text, effective) in [
        ("moderated", "No comments awaiting moderation.", "moderated"),
        ("trash", "No comments found in Trash.", "trash"),
        ("spam", "No comments found.", "spam"),
        ("bogus", "No comments found.", "all"),
    ] {
        let answer = list(&world, &[("comment_status", s(status))]);
        assert_eq!(at(&answer, "noItems"), &s(text), "{status}");
        assert_eq!(
            at(&answer, "query").get("comment_status"),
            Some(&s(effective)),
            "{status}"
        );
    }
}

#[test]
fn list_messages_spammed_undo() {
    let world = world();
    let answer = list(&world, &[("spammed", s("2")), ("ids", s("3,4"))]);
    assert_eq!(
        at(&answer, "messages"),
        &Value::List(vec![Value::map([
            ("markup", s("2 comments marked as spam.")),
            (
                "undo",
                Value::map([
                    ("method", s("POST")),
                    ("route", s("ss-admin-api/v1/comments/bulk")),
                    (
                        "body",
                        Value::map([
                            ("action", s("unspam")),
                            ("ids", Value::List(vec![Value::Int(3), Value::Int(4)])),
                        ])
                    ),
                ])
            ),
        ])])
    );
    // The message arguments are not the list's.
    assert_eq!(at(&answer, "query").get("spammed"), None);
    assert_eq!(at(&answer, "query").get("ids"), None);

    // Each count in the reference's order; `unapproved` shows nothing; Trash has its undo.
    let p = world.ports();
    let got = list_messages(
        &p,
        &query(&[
            ("deleted", "1"),
            ("trashed", "1"),
            ("approved", "3"),
            ("unapproved", "2"),
            ("ids", "9,0,x"),
        ]),
    )
    .unwrap();
    let markups: Vec<Value> = match got.get("messages") {
        Some(Value::List(items)) => items
            .iter()
            .map(|m| m.get("markup").cloned().unwrap())
            .collect(),
        other => panic!("{other:?}"),
    };
    assert_eq!(
        markups,
        vec![
            s("3 comments approved."),
            s("1 comment moved to the Trash."),
            s("1 comment permanently deleted."),
        ]
    );
    let trashed = match got.get("messages") {
        Some(Value::List(items)) => items[1].clone(),
        _ => unreachable!(),
    };
    assert_eq!(
        trashed.get("undo").and_then(|u| u.get("body")),
        Some(&Value::map([
            ("action", s("untrash")),
            ("ids", Value::List(vec![Value::Int(9)])),
        ]))
    );
}

#[test]
fn list_error_codes() {
    let world = world();
    for (error, want) in [
        ("1", s("Invalid comment ID.")),
        (
            "2",
            s("Sorry, you are not allowed to edit comments on this post."),
        ),
        ("3", Value::Null),
    ] {
        let answer = list(&world, &[("error", s(error))]);
        assert_eq!(at(&answer, "error"), &want, "{error}");
        assert_eq!(at(&answer, "query").get("error"), None);
    }
}

#[test]
fn list_same_already_approved_markup() {
    let world = world();
    world.comments.insert(comment(5, 9, "1"));
    world.comments.insert(comment(6, 9, "trash"));
    world.comments.insert(comment(7, 9, "0"));
    let markup = |same: &str| {
        let answer = list(&world, &[("same", s(same))]);
        at(&answer, "messages").clone()
    };
    assert_eq!(
        markup("5"),
        Value::List(vec![Value::map([
            (
                "markup",
                s(
                    "This comment is already approved. <a href=\"https://example.test/wp-admin/comment.php?action=editcomment&#038;c=5\">Edit comment</a>"
                )
            ),
            ("undo", Value::Null),
        ])])
    );
    assert_eq!(
        markup("6"),
        Value::List(vec![Value::map([
            (
                "markup",
                s(
                    "This comment is already in the Trash. <a href=\"https://example.test/wp-admin/edit-comments.php?comment_status=trash\">View Trash</a>"
                )
            ),
            ("undo", Value::Null),
        ])])
    );
    // A pending comment, or none: no message.
    assert_eq!(markup("7"), Value::List(Vec::new()));
    assert_eq!(markup("8"), Value::List(Vec::new()));

    // With the comments area unbound the message is left out, and nothing else changes.
    world.unbind("comments");
    let reads = world.comments.gets.get();
    assert_eq!(markup("5"), Value::List(Vec::new()));
    assert_eq!(world.comments.gets.get(), reads);
}

#[test]
fn list_title_counts() {
    let world = world();
    let p = world.ports();
    assert_eq!(list_title(&p, 0).unwrap(), Some("Comments (3)".to_owned()));
    world
        .helpers
        .titles
        .borrow_mut()
        .insert(7, "Hello".to_owned());
    world.comments.counts.borrow_mut().moderated = 1;
    assert_eq!(
        list_title(&p, 7).unwrap(),
        Some("Comments (1) on \u{201c}Hello\u{201d}".to_owned())
    );
    world.comments.counts.borrow_mut().moderated = 0;
    assert_eq!(list_title(&p, 0).unwrap(), Some("Comments".to_owned()));
    assert_eq!(
        list_title(&p, 7).unwrap(),
        Some("Comments on \u{201c}Hello\u{201d}".to_owned())
    );
    world.unbind("comments");
    assert_eq!(list_title(&world.ports(), 0).unwrap(), None);

    // The list's `p` is the title's and the heading's post.
    let world = self::world();
    world.posts.add(7, "post");
    world
        .helpers
        .titles
        .borrow_mut()
        .insert(7, "Hello".to_owned());
    world.helpers.edit_links.borrow_mut().insert(
        7,
        "https://example.test/wp-admin/post.php?post=7&action=edit".to_owned(),
    );
    world.comments.counts.borrow_mut().moderated = 1;
    let answer = list(&world, &[("p", s("7")), ("s", s("hi"))]);
    assert_eq!(
        at(&answer, "title"),
        &s("Comments (1) on \u{201c}Hello\u{201d}")
    );
    assert_eq!(
        at(&answer, "heading"),
        &Value::map([
            (
                "post",
                Value::map([
                    ("id", Value::Int(7)),
                    ("title", s("Hello")),
                    ("editUrl", s("post.php?post=7&action=edit")),
                    ("viewUrl", s("https://example.test/?p=7")),
                    ("viewLabel", s("View post")),
                ])
            ),
            ("search", s("hi")),
        ])
    );
    assert_eq!(
        heading_post(&world.ports(), 0).unwrap(),
        Value::Null,
        "no post"
    );
}

#[test]
fn list_mode_stored_once() {
    let world = world();
    let answer = list(&world, &[("mode", s("excerpt"))]);
    assert_eq!(
        world.profiles.sets.borrow().clone(),
        vec![(1, "posts_list_mode".to_owned(), Some("excerpt".to_owned()))]
    );
    assert_eq!(at(&answer, "query").get("mode"), Some(&s("excerpt")));
    // Any other mode is `list`.
    let world = self::world();
    world
        .profiles
        .settings
        .borrow_mut()
        .insert("posts_list_mode".to_owned(), "excerpt".to_owned());
    let answer = list(&world, &[("mode", s("detail"))]);
    assert_eq!(
        world.profiles.sets.borrow().clone(),
        vec![(1, "posts_list_mode".to_owned(), Some("list".to_owned()))]
    );
    assert_eq!(at(&answer, "query").get("mode"), Some(&s("list")));
    // Stored before the table is built.
    let world = self::world();
    world.bind(&["list-tables"]);
    list(&world, &[("mode", s("excerpt"))]);
    assert_eq!(world.list_tables.requests.borrow().len(), 1);
    assert_eq!(world.profiles.sets.borrow().len(), 1);

    // Users unbound: nothing stored, the query's mode still answered, `users` unavailable.
    let world = self::world();
    world.unbind("users");
    assert!(!store_list_mode(&world.ports(), 1, &query(&[("mode", "excerpt")])).unwrap());
    let answer = list(&world, &[("mode", s("excerpt"))]);
    assert!(world.profiles.sets.borrow().is_empty());
    assert_eq!(at(&answer, "query").get("mode"), Some(&s("excerpt")));
    assert_eq!(
        at(&answer, "unavailable"),
        &strings(&["list-tables", "users"])
    );
}

#[test]
fn list_mode_same_not_stored() {
    let world = world();
    // No mode (or PHP's empty "0"): nothing stored, the user's mode answered.
    world
        .profiles
        .settings
        .borrow_mut()
        .insert("posts_list_mode".to_owned(), "excerpt".to_owned());
    for query in [vec![], vec![("mode", s("0"))], vec![("mode", s("excerpt"))]] {
        let answer = list(&world, &query);
        assert_eq!(at(&answer, "query").get("mode"), Some(&s("excerpt")));
    }
    assert!(world.profiles.sets.borrow().is_empty());
    // `list` is the default: the same, unstored.
    let world = self::world();
    list(&world, &[("mode", s("list"))]);
    assert!(world.profiles.sets.borrow().is_empty());
    assert!(store_list_mode(&world.ports(), 1, &query(&[("mode", "list")])).unwrap());
}

#[test]
fn list_query_drops_underscore_keys_and_arrays() {
    let mut c = call(
        Value::Null,
        &[
            ("_wpnonce", s("abc")),
            ("_envelope", s("1")),
            ("rest_route", s("/ss-admin-api/v1/comments")),
            ("12", s("int key")),
            ("tags", Value::List(vec![s("a")])),
            ("filter", Value::map([("a", s("b"))])),
            ("nothing", Value::Null),
            ("s", s("hi")),
            ("paged", Value::Int(2)),
            ("flag", Value::Bool(true)),
            ("012", s("a string key")),
        ],
        &[],
    );
    c.method = RestMethod::Get;
    let got = list_query(&c);
    let mut pairs = got.0.clone();
    pairs.sort();
    assert_eq!(
        pairs,
        vec![
            ("012".to_owned(), "a string key".to_owned()),
            ("flag".to_owned(), "1".to_owned()),
            ("paged".to_owned(), "2".to_owned()),
            ("s".to_owned(), "hi".to_owned()),
        ]
    );

    // The answer's query: also without the transient arguments, with the view and mode last.
    let world = world();
    let answer = list(
        &world,
        &[
            ("_wpnonce", s("abc")),
            ("approved", s("1")),
            ("hotkeys_highlight_first", s("1")),
            ("s", s("hi")),
            ("tags", Value::List(vec![s("a")])),
        ],
    );
    assert_eq!(
        at(&answer, "query"),
        &Value::map([
            ("s", s("hi")),
            ("comment_status", s("all")),
            ("mode", s("list")),
        ])
    );
    assert_eq!(
        at(&answer, "hotkeys").get("highlightFirst"),
        Some(&Value::Bool(true))
    );
}

#[test]
fn list_parts_from_list_tables_in_order() {
    let world = world();
    world.bind(&["list-tables"]);
    world.identity.allow(&["edit_posts", "unfiltered_html"]);
    world
        .helpers
        .user_options
        .borrow_mut()
        .insert("comment_shortcuts".to_owned(), "true".to_owned());
    let parts: [(&str, Value); 14] = [
        (
            "items",
            Value::List(vec![Value::map([("id", Value::Int(5))])]),
        ),
        ("views", Value::List(vec![s("all")])),
        ("viewsHtml", Value::Null),
        ("columns", Value::map([("author", s("Author"))])),
        ("hidden", Value::List(Vec::new())),
        ("pagination", Value::map([("total", Value::Int(1))])),
        ("caption", s("Table ordered by date")),
        ("classes", Value::List(vec![s("widefat")])),
        ("bulkActions", Value::List(vec![s("approve")])),
        ("filters", Value::map([("empty", Value::Null)])),
        ("search", Value::map([("label", s("Search Comments"))])),
        ("screenOptions", Value::map([("perPage", Value::Int(20))])),
        ("extra", Value::List(vec![s("extra row")])),
        ("commentStatus", s("moderated")),
    ];
    for (key, value) in &parts {
        world
            .list_tables
            .parts
            .borrow_mut()
            .insert((*key).to_owned(), value.clone());
    }
    world
        .list_tables
        .parts
        .borrow_mut()
        .insert("mode".to_owned(), s("excerpt"));
    world
        .list_tables
        .parts
        .borrow_mut()
        .insert("title".to_owned(), s("Comments (9)"));

    let answer = list(
        &world,
        &[("comment_status", s("moderated")), ("paged", s("2"))],
    );
    assert_eq!(keys(&answer), KEYS);
    let requests = world.list_tables.requests.borrow().clone();
    assert_eq!(requests.len(), 1);
    let request = &requests[0];
    assert_eq!(request.table, ListTable::Comments);
    assert_eq!(request.screen_id, "edit-comments");
    assert_eq!(
        request.query,
        vec![
            ("comment_status".to_owned(), "moderated".to_owned()),
            ("paged".to_owned(), "2".to_owned()),
        ]
    );
    let extra = |name: &str| ListPart::Extra(name.to_owned());
    assert_eq!(
        request.parts,
        vec![
            ListPart::Items,
            ListPart::Views,
            extra("extra"),
            extra("title"),
            ListPart::Pagination {
                path: "edit-comments.php?comment_status=moderated&paged=2".to_owned(),
            },
            extra("menuCounts"),
            ListPart::Columns,
            extra("caption"),
            extra("commentStatus"),
            extra("mode"),
            extra("messages"),
            extra("heading"),
            extra("classes"),
            extra("bulkActions"),
            extra("filters"),
            extra("search"),
            extra("replyForm"),
            extra("hotkeys"),
            extra("screenOptions"),
        ]
    );
    let part = |key: &str| {
        parts
            .iter()
            .find(|(k, _)| *k == key)
            .map(|(_, v)| v.clone())
            .unwrap()
    };
    for key in TABLE_KEYS {
        assert_eq!(at(&answer, key), &part(key), "{key}");
    }
    // The table's title, view and mode win over Rust's.
    assert_eq!(at(&answer, "title"), &s("Comments (9)"));
    assert_eq!(
        at(&answer, "query"),
        &Value::map([
            ("comment_status", s("moderated")),
            ("paged", s("2")),
            ("mode", s("excerpt")),
        ])
    );
    assert_eq!(
        at(&answer, "replyForm").get("unfilteredHtml"),
        Some(&Value::Bool(true))
    );
    assert_eq!(
        at(&answer, "hotkeys").get("enabled"),
        Some(&Value::Bool(true))
    );
    assert_eq!(
        at(&answer, "menuCounts"),
        &Value::map([("edit-comments.php", Value::Int(3))])
    );

    // A part the table did not build is null; the title then is Rust's.
    world.list_tables.parts.borrow_mut().clear();
    let answer = list(&world, &[]);
    assert_eq!(keys(&answer), KEYS);
    for key in TABLE_KEYS {
        assert_eq!(at(&answer, key), &Value::Null, "{key}");
    }
    assert_eq!(at(&answer, "title"), &s("Comments (3)"));
}

#[test]
fn list_table_failed_500() {
    let world = world();
    world.bind(&["list-tables"]);
    world.list_tables.fail.set(true);
    let (code, status, message) = handler(get_as(&world, Some(1), &[]).unwrap_err());
    assert_eq!(
        (code.as_str(), status, message.as_str()),
        (
            "admin_list_table_failed",
            500,
            "The WP_Comments_List_Table list could not be prepared."
        )
    );
}

#[test]
fn list_declares_its_hooks_in_firing_order() {
    let world = Rc::new(World::default());
    let pages = MemoryPageRegistry::new();
    let routes = MemoryRouteRegistry::new();
    comments_registrar(world.factory())(&pages, &routes);
    let hooks = routes
        .routes()
        .into_iter()
        .find(|r| r.name == RouteName::new(COMMENTS_LIST).unwrap())
        .unwrap()
        .hooks;
    assert_eq!(
        hooks,
        [
            "current_screen",
            "comments_list_table_query_args",
            "manage_edit-comments_columns",
            "manage_edit-comments_sortable_columns",
            "comment_row_actions",
            "get_avatar_comment_types",
            "get_avatar",
            "comment_author",
            "comment_email",
            "comment_text",
            "comment_edit_pre",
            "the_title",
            "manage_comments_custom_column",
            "wp_count_comments",
            "comment_status_links",
            "views_edit-comments",
            "admin_comment_types_dropdown",
            "restrict_manage_comments",
            "manage_comments_nav",
            "wp_editor_settings",
            "quicktags_settings",
        ]
    );
}

#[test]
fn list_frame_parts_from_the_table_win() {
    let world = world();
    world.bind(&["list-tables"]);
    world.comments.insert(comment(5, 9, "1"));
    let frame: [(&str, Value); 5] = [
        (
            "menuCounts",
            Value::map([("edit-comments.php", Value::Int(42))]),
        ),
        (
            "messages",
            Value::map([
                ("messages", Value::List(vec![s("from the screen")])),
                ("error", s("screen error")),
            ]),
        ),
        (
            "heading",
            Value::map([("post", Value::Null), ("search", s("screen"))]),
        ),
        (
            "replyForm",
            Value::map([("quicktags", Value::List(Vec::new()))]),
        ),
        ("hotkeys", Value::map([("enabled", Value::Bool(true))])),
    ];
    for (key, value) in &frame {
        world
            .list_tables
            .parts
            .borrow_mut()
            .insert((*key).to_owned(), value.clone());
    }
    let reads = world.comments.gets.get();
    let answer = list(&world, &[("same", s("5")), ("s", s("hi"))]);
    assert_eq!(
        at(&answer, "menuCounts"),
        &Value::map([("edit-comments.php", Value::Int(42))])
    );
    assert_eq!(
        at(&answer, "messages"),
        &Value::List(vec![s("from the screen")])
    );
    assert_eq!(at(&answer, "error"), &s("screen error"));
    assert_eq!(
        at(&answer, "heading"),
        &Value::map([("post", Value::Null), ("search", s("screen"))])
    );
    assert_eq!(
        at(&answer, "replyForm"),
        &Value::map([("quicktags", Value::List(Vec::new()))])
    );
    assert_eq!(
        at(&answer, "hotkeys"),
        &Value::map([("enabled", Value::Bool(true))])
    );
    // Rust read no comment for `same`: the table built the messages.
    assert_eq!(world.comments.gets.get(), reads);

    // Absent parts fall back to Rust's.
    world.list_tables.parts.borrow_mut().clear();
    let answer = list(&world, &[("same", s("5"))]);
    assert_eq!(
        at(&answer, "menuCounts"),
        &Value::map([("edit-comments.php", Value::Int(3))])
    );
    let first = match at(&answer, "messages") {
        Value::List(items) => items[0].get("markup").cloned(),
        other => panic!("{other:?}"),
    };
    assert!(
        matches!(&first, Some(Value::String(t)) if t.starts_with("This comment is already approved.")),
        "{first:?}"
    );
}

#[test]
fn list_frame_parts_asked_only_for_bound_areas() {
    let mut world = World::with_types();
    world.posts_unbound = true;
    world.bind(&["users", "list-tables"]);
    world.identity.allow(&["edit_posts"]);
    let world = Rc::new(world);
    list(&world, &[]);
    let names: Vec<String> = world.list_tables.requests.borrow()[0]
        .parts
        .iter()
        .filter_map(|part| match part {
            ListPart::Extra(name) => Some(name.clone()),
            _ => None,
        })
        .collect();
    for absent in ["title", "menuCounts", "messages", "heading"] {
        assert!(!names.contains(&absent.to_owned()), "{absent}");
    }
    for present in ["replyForm", "hotkeys"] {
        assert!(names.contains(&present.to_owned()), "{present}");
    }
}

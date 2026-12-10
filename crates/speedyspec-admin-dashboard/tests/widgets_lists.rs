//! The Activity and Recent Comments widgets' data on `GET dashboard` (the reference's "Activity vs classic and empty"
//! and "Recent Comments vs classic" cases of `wpAdminGetDashboard.php`), with the ports and helpers as fakes.

mod support;

use std::rc::Rc;

use chrono::NaiveDate;
use speedyspec_admin::{MemoryPageRegistry, MemoryRouteRegistry};
use speedyspec_admin_content::HookArg;
use speedyspec_admin_contracts::PageRegistry;
use speedyspec_admin_dashboard::widgets::recent_comments::comment_row;
use speedyspec_admin_dashboard::{DASHBOARD, dashboard_operations, dashboard_registrar};
use speedyspec_operation_contracts::Value;
use speedyspec_php_serialize::PhpValue;
use speedyspec_rest_contracts::RestMethod;
use speedyspec_wp_dashboard_contracts::{MetaBoxContext, MetaBoxEntry};
use speedyspec_wp_hooks_contracts::HookValue;
use speedyspec_wp_list_tables_contracts::{ListPart, ListTable};
use speedyspec_wp_posts_contracts::{Post, PostId, PostTypeName};
use support::fakes::{ADMIN, World, call, comment, dashboard_page, post_row, s};

/// The Dashboard's base capabilities.
const BASE: [&str; 3] = ["read", "manage_network", "exist"];

/// User 1 with the three Dashboards registered and allowed to read them, `dashboard` bound, and `id` the only box
/// (with its core `callback`).
fn world(id: &str, callback: &str, areas: &[&'static str]) -> Rc<World> {
    let world = World::with_types();
    world.identity.allow(&BASE);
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
    world.bind(&["dashboard"]);
    world.bind(areas);
    *world.dashboard.contexts.borrow_mut() = Some(Ok(vec![MetaBoxContext {
        context: "normal".to_owned(),
        entries: vec![MetaBoxEntry {
            id: id.to_owned(),
            callback: Some(callback.to_owned()),
        }],
    }]));
    Rc::new(world)
}

/// Allows `caps` besides what the Dashboards need.
fn allow(world: &World, caps: &[&str]) {
    let mut all = BASE.to_vec();
    all.extend_from_slice(caps);
    world.identity.allow(&all);
}

/// `GET dashboard` as user 1: the answer.
fn answer(world: &Rc<World>) -> Value {
    let (pages, routes) = (MemoryPageRegistry::new(), MemoryRouteRegistry::new());
    dashboard_registrar(world.factory())(&pages, &routes);
    let handler = dashboard_operations(world.factory())
        .into_iter()
        .find(|o| o.spec.name.as_str() == DASHBOARD)
        .expect("the dashboard operation")
        .handler;
    let mut request = call(Value::map(Vec::<(&str, Value)>::new()), &[], &[]);
    request.method = RestMethod::Get;
    let reply = handler.handle(&request).expect("the dashboard");
    assert_eq!(reply.status, 200);
    reply.body
}

/// `widgets[id]`.
fn widget(got: &Value, id: &str) -> Value {
    got.get("widgets")
        .and_then(|w| w.get(id))
        .cloned()
        .unwrap_or_else(|| panic!("no {id} widget: {got:?}"))
}

fn keys(value: &Value) -> Vec<String> {
    match value {
        Value::Map(map) => map.keys().cloned().collect(),
        other => panic!("not a map: {other:?}"),
    }
}

fn list(items: &[&str]) -> Value {
    Value::List(items.iter().map(|i| s(i)).collect())
}

fn items(value: &Value) -> Vec<Value> {
    match value {
        Value::List(items) => items.clone(),
        other => panic!("not a list: {other:?}"),
    }
}

/// A PHP array's `name` entry.
fn php_get(value: &PhpValue, name: &str) -> Option<PhpValue> {
    match value {
        PhpValue::Array(items) => speedyspec_php_serialize::semantics::get(items, name).cloned(),
        _ => None,
    }
}

fn php_keys(value: &PhpValue) -> Vec<String> {
    match value {
        PhpValue::Array(items) => items
            .iter()
            .map(|(k, _)| match k {
                speedyspec_php_serialize::PhpKey::Str(k) => String::from_utf8_lossy(k).into_owned(),
                speedyspec_php_serialize::PhpKey::Int(i) => i.to_string(),
            })
            .collect(),
        other => panic!("not an array: {other:?}"),
    }
}

// ---- Activity -----------------------------------------------------------------------------------------------------

/// The timestamp of `y-m-d h:00:00` read as UTC (`get_the_time( 'U' )` of a post's local date).
fn at(y: i32, m: u32, d: u32, h: u32) -> i64 {
    NaiveDate::from_ymd_opt(y, m, d)
        .unwrap()
        .and_hms_opt(h, 0, 0)
        .unwrap()
        .and_utc()
        .timestamp()
}

/// The Activity widget alone, with the post query bound; "now" is 2026-12-09 12:00:00 (the fake's).
fn activity_world() -> Rc<World> {
    let world = world(
        "dashboard_activity",
        "wp_dashboard_site_activity",
        &["post-query"],
    );
    allow(&world, &["edit_post", "read_post"]);
    world
}

fn row(id: i64, status: &str) -> PhpValue {
    post_row(id, "post", "", status, "2026-12-01 10:00:00")
}

#[test]
fn activity_future_and_published_lists() {
    let world = activity_world();
    world
        .helpers
        .loop_posts
        .borrow_mut()
        .insert("future".to_owned(), vec![row(11, "future")]);
    world.helpers.loop_posts.borrow_mut().insert(
        "publish".to_owned(),
        vec![
            row(12, "publish"),
            row(13, "publish"),
            row(14, "publish"),
            row(15, "publish"),
        ],
    );
    let h = &world.helpers;
    for (id, title) in [
        (11, "Soon"),
        (12, "Hello &amp; welcome"),
        (13, "Old"),
        (14, "Earlier"),
        (15, "Odd"),
    ] {
        h.titles.borrow_mut().insert(id, title.to_owned());
    }
    h.timestamps.borrow_mut().extend([
        (11, at(2026, 12, 10, 9)),
        (12, at(2026, 12, 9, 8)),
        (13, at(2025, 3, 1, 8)),
        (14, at(2026, 6, 1, 8)),
    ]);
    // 15 has no integer time (a plugin's `get_the_time` filter): its date is `get_the_date()`'s.
    h.edit_links
        .borrow_mut()
        .insert(11, format!("{ADMIN}post.php?post=11&amp;action=edit"));
    // 12 to 15 are not the user's to edit: their permalinks.
    world
        .identity
        .refused_ids
        .borrow_mut()
        .extend([12, 13, 14, 15]);

    let got = widget(&answer(&world), "dashboard_activity");
    assert_eq!(keys(&got), ["future", "published", "onThisDay", "empty"]);
    assert_eq!(
        got.get("future"),
        Some(&Value::List(vec![Value::map([
            ("id", Value::Int(11)),
            ("date", s("Tomorrow, @11")),
            ("title", s("Soon")),
            ("url", s("post.php?post=11&action=edit")),
            ("ariaLabel", s("Edit \u{201c}Soon\u{201d}")),
        ])]))
    );
    let published = items(got.get("published").unwrap());
    let dates: Vec<Value> = published
        .iter()
        .map(|r| r.get("date").cloned().unwrap())
        .collect();
    assert_eq!(
        dates,
        [
            s("Today, @12"),
            s(&format!("M jS Y|{}, @13", at(2025, 3, 1, 8))),
            s(&format!("M jS|{}, @14", at(2026, 6, 1, 8))),
            s("M jS Y#15, @15"),
        ]
    );
    assert_eq!(published[0].get("title"), Some(&s("Hello & welcome")));
    assert_eq!(
        published[0].get("url"),
        Some(&s("https://example.test/?p=12"))
    );
    assert_eq!(
        published[0].get("ariaLabel"),
        Some(&s("Edit \u{201c}Hello & welcome\u{201d}"))
    );
    assert_eq!(got.get("onThisDay"), Some(&Value::List(Vec::new())));
    assert_eq!(got.get("empty"), Some(&Value::Bool(false)));

    // The two queries, as the reference builds them.
    let queries = world.helpers.loops.borrow();
    assert_eq!(queries.len(), 2);
    assert_eq!(
        php_keys(&queries[0]),
        [
            "post_type",
            "post_status",
            "orderby",
            "order",
            "posts_per_page",
            "no_found_rows",
            "cache_results",
            "perm"
        ]
    );
    let text = |v: &str| Some(PhpValue::Str(v.as_bytes().to_vec()));
    assert_eq!(php_get(&queries[0], "post_status"), text("future"));
    assert_eq!(php_get(&queries[0], "order"), text("ASC"));
    assert_eq!(php_get(&queries[0], "perm"), text("editable"));
    assert_eq!(
        php_get(&queries[0], "posts_per_page"),
        Some(PhpValue::Int(5))
    );
    assert_eq!(php_get(&queries[1], "post_status"), text("publish"));
    assert_eq!(php_get(&queries[1], "order"), text("DESC"));
    assert_eq!(php_get(&queries[1], "perm"), text("readable"));
    // The on-this-day posts are read first.
    let calls = world.dashboard_calls.borrow();
    assert!(calls.iter().any(|c| c == "setup.on_this_day_posts"));
}

#[test]
fn activity_excludes_on_this_day() {
    let world = activity_world();
    *world.dashboard.on_this_day.borrow_mut() = vec![21, 22, 23];
    for (id, author) in [(21, 2), (22, 1), (23, 2)] {
        world.posts.insert(Post {
            id: PostId(id),
            post_type: PostTypeName::new("post"),
            author,
            ..Post::default()
        });
    }
    let h = &world.helpers;
    h.titles.borrow_mut().insert(21, "Then".to_owned());
    h.titles.borrow_mut().insert(22, "  ".to_owned());
    h.excerpts.borrow_mut().insert(
        22,
        "one two three four five six seven eight nine ten eleven twelve thirteen fourteen fifteen sixteen"
            .to_owned(),
    );
    h.excerpts.borrow_mut().insert(23, "secret".to_owned());
    h.display_names.borrow_mut().insert(2, "Ann".to_owned());
    h.edit_links
        .borrow_mut()
        .insert(21, format!("{ADMIN}post.php?post=21&amp;action=edit"));
    h.edit_links
        .borrow_mut()
        .insert(22, format!("{ADMIN}post.php?post=22&amp;action=edit"));
    // 23 is neither the user's to edit nor to read, and needs a password.
    world.identity.refused_ids.borrow_mut().push(23);
    h.password_required.borrow_mut().push(23);

    let got = widget(&answer(&world), "dashboard_activity");
    let queries = world.helpers.loops.borrow();
    assert_eq!(php_get(&queries[0], "post__not_in"), None);
    assert_eq!(
        php_get(&queries[1], "post__not_in"),
        Some(PhpValue::Array(vec![
            (speedyspec_php_serialize::PhpKey::Int(0), PhpValue::Int(21)),
            (speedyspec_php_serialize::PhpKey::Int(1), PhpValue::Int(22)),
            (speedyspec_php_serialize::PhpKey::Int(2), PhpValue::Int(23)),
        ]))
    );
    assert_eq!(
        got.get("onThisDay"),
        Some(&Value::List(vec![
            Value::map([
                ("id", Value::Int(21)),
                ("date", s("M jS, Y#21")),
                ("title", s("Then")),
                ("url", s("post.php?post=21&action=edit")),
                ("ariaLabel", s("Edit \u{201c}Then\u{201d}")),
                ("author", s("by Ann")),
            ]),
            Value::map([
                ("id", Value::Int(22)),
                ("date", s("M jS, Y#22")),
                (
                    "title",
                    s(
                        "(no title) one two three four five six seven eight nine ten eleven twelve thirteen fourteen fifteen\u{2026}"
                    )
                ),
                ("url", s("post.php?post=22&action=edit")),
                (
                    "ariaLabel",
                    s(
                        "Edit \u{201c}(no title) one two three four five six seven eight nine ten eleven twelve thirteen fourteen fifteen\u{2026}\u{201d}"
                    )
                ),
                // The user's own post: no "by".
                ("author", Value::Null),
            ]),
            Value::map([
                ("id", Value::Int(23)),
                ("date", s("M jS, Y#23")),
                // Not readable: no excerpt.
                ("title", s("(no title)")),
                ("url", s("https://example.test/?p=23")),
                ("ariaLabel", s("View \u{201c}(no title)\u{201d}")),
                // The reference names the author whether or not the post needs a password.
                ("author", s("by Ann")),
            ]),
        ]))
    );
    assert_eq!(got.get("empty"), Some(&Value::Bool(false)));
}

#[test]
fn activity_query_args_filter() {
    let world = activity_world();
    world
        .helpers
        .loop_posts
        .borrow_mut()
        .insert("private".to_owned(), vec![row(31, "private")]);
    *world.hooks.respond.borrow_mut() = Some(Rc::new(|hook: &str, args: &[Value]| {
        (hook == "dashboard_recent_posts_query_args").then(|| {
            let mut args = args[0].clone();
            if let Value::Map(map) = &mut args
                && map.get("post_status") == Some(&s("publish"))
            {
                map.insert("post_status".to_owned(), s("private"));
            }
            args
        })
    }));
    let got = widget(&answer(&world), "dashboard_activity");
    let calls = world.hooks.calls.borrow();
    let filtered: Vec<&Vec<Value>> = calls
        .iter()
        .filter(|(hook, _)| hook == "dashboard_recent_posts_query_args")
        .map(|(_, args)| args)
        .collect();
    assert_eq!(filtered.len(), 2);
    assert_eq!(filtered[0].len(), 1);
    assert_eq!(filtered[0][0].get("post_status"), Some(&s("future")));
    assert_eq!(
        filtered[0][0].get("no_found_rows"),
        Some(&Value::Bool(true))
    );
    // The query is the filtered one.
    let queries = world.helpers.loops.borrow();
    assert_eq!(
        php_get(&queries[1], "post_status"),
        Some(PhpValue::Str(b"private".to_vec()))
    );
    let published = items(got.get("published").unwrap());
    assert_eq!(published.len(), 1);
    assert_eq!(published[0].get("id"), Some(&Value::Int(31)));
}

#[test]
fn activity_empty_true() {
    let world = activity_world();
    let got = widget(&answer(&world), "dashboard_activity");
    assert_eq!(
        got,
        Value::map([
            ("future", Value::List(Vec::new())),
            ("published", Value::List(Vec::new())),
            ("onThisDay", Value::List(Vec::new())),
            ("empty", Value::Bool(true)),
        ])
    );
    // No rows: no time read.
    assert!(world.helpers.current_times.borrow().is_empty());
}

#[test]
fn activity_posts_unbound() {
    let world = world("dashboard_activity", "wp_dashboard_site_activity", &[]);
    let got = answer(&world);
    assert_eq!(
        got.get("pluginWidgets")
            .and_then(|p| p.get("dashboard_activity")),
        Some(&Value::map([
            ("html", s("")),
            ("error", Value::Bool(true)),
            ("configurable", Value::Bool(false)),
        ]))
    );
    assert_eq!(got.get("unavailable"), Some(&list(&["posts"])));
    // Nothing is called when an area it needs is unbound.
    assert!(
        !world
            .dashboard_calls
            .borrow()
            .iter()
            .any(|c| c == "setup.on_this_day_posts")
    );
}

// ---- Recent Comments ----------------------------------------------------------------------------------------------

const REPLY_BUTTONS: &str = "strong,em,link,block,del,ins,img,ul,ol,li,code,close";

/// The Recent Comments widget alone, with the comments bound, for an editor.
fn comments_world() -> Rc<World> {
    let world = world(
        "dashboard_recent_comments",
        "wp_dashboard_recent_comments_widget",
        &["comments"],
    );
    allow(
        &world,
        &["edit_posts", "edit_post", "read_post", "edit_comment"],
    );
    world
}

fn ids(widget: &Value) -> Vec<Value> {
    items(widget.get("comments").unwrap())
        .iter()
        .map(|r| r.get("id").cloned().unwrap())
        .collect()
}

#[test]
fn recent_comments_paging_stops_at_five() {
    let world = comments_world();
    // 1 to 24 are on a post the user may not see; 25 to 40 on one they may.
    for id in 1..=40 {
        world
            .comments
            .insert(comment(id, if id < 25 { 99 } else { 3 }, "1"));
    }
    world.identity.refused_ids.borrow_mut().push(99);
    let got = widget(&answer(&world), "dashboard_recent_comments");
    assert_eq!(ids(&got), [25, 26, 27, 28, 29].map(Value::Int).to_vec());
    let queries = world.comments.id_queries.borrow();
    assert_eq!(queries.len(), 2);
    assert_eq!(php_keys(&queries[0]), ["number", "offset"]);
    assert_eq!(php_get(&queries[0], "number"), Some(PhpValue::Int(25)));
    assert_eq!(php_get(&queries[0], "offset"), Some(PhpValue::Int(0)));
    assert_eq!(php_get(&queries[1], "number"), Some(PhpValue::Int(50)));
    assert_eq!(php_get(&queries[1], "offset"), Some(PhpValue::Int(25)));
    // The fifth ends the search: no comment after it is read.
    assert_eq!(world.comments.gets.get(), 29);
    drop(queries);

    // Fewer than five to see: the pages run out.
    let world = comments_world();
    for id in 1..=3 {
        world.comments.insert(comment(id, 3, "1"));
    }
    let got = widget(&answer(&world), "dashboard_recent_comments");
    assert_eq!(ids(&got), [1, 2, 3].map(Value::Int).to_vec());
    let queries = world.comments.id_queries.borrow();
    assert_eq!(queries.len(), 2);
    assert_eq!(php_get(&queries[1], "offset"), Some(PhpValue::Int(25)));
}

#[test]
fn recent_comments_subscriber_only_approved() {
    let world = comments_world();
    allow(&world, &["read_post"]);
    world.comments.insert(comment(7, 3, "1"));
    world.comments.insert(comment(8, 3, "0"));
    let got = widget(&answer(&world), "dashboard_recent_comments");
    let queries = world.comments.id_queries.borrow();
    assert_eq!(php_keys(&queries[0]), ["number", "offset", "status"]);
    assert_eq!(
        php_get(&queries[0], "status"),
        Some(PhpValue::Str(b"approve".to_vec()))
    );
    assert_eq!(ids(&got), [Value::Int(7)]);
    // A user who may not edit posts gets no views, and no row actions.
    assert_eq!(got.get("views"), Some(&Value::List(Vec::new())));
    assert_eq!(got.get("viewsHtml"), Some(&Value::Null));
    let rows = items(got.get("comments").unwrap());
    assert_eq!(rows[0].get("actions"), Some(&Value::Null));
}

#[test]
fn recent_comments_row_shape_and_order() {
    let world = comments_world();
    world.comments.insert(comment(7, 3, "1"));
    world.comments.insert(comment(9, 3, "0"));
    world
        .helpers
        .titles
        .borrow_mut()
        .insert(3, "Hello &amp; welcome".to_owned());
    world.comments.counts.borrow_mut().all = 2;
    let got = widget(&answer(&world), "dashboard_recent_comments");
    assert_eq!(keys(&got), ["comments", "views", "viewsHtml", "replyForm"]);
    assert_eq!(ids(&got), [Value::Int(7), Value::Int(9)]);
    let rows = items(got.get("comments").unwrap());
    assert_eq!(
        keys(&rows[0]),
        [
            "id",
            "postId",
            "status",
            "classes",
            "type",
            "typeLabel",
            "post",
            "author",
            "avatar",
            "avatarHtml",
            "excerpt",
            "actions",
            "actionsHtml"
        ]
    );
    assert_eq!(rows[1].get("status"), Some(&s("unapproved")));
    let actions = items(rows[0].get("actions").unwrap());
    assert_eq!(
        actions[0].get("url"),
        Some(&s(
            "comment.php?action=approvecomment&p=3&c=7&_wpnonce=nonce-approve-comment_7"
        ))
    );
    assert_eq!(
        actions[4].get("url"),
        Some(&s(
            "comment.php?action=spamcomment&p=3&c=7&_wpnonce=nonce-delete-comment_7"
        ))
    );
    assert_eq!(
        actions[0].get("request"),
        Some(&Value::map([
            ("method", s("POST")),
            ("route", s("ss-admin-api/v1/comments/7/status")),
            ("body", Value::map([("status", s("approve"))])),
        ]))
    );
    // The views, for an editor: all, mine, moderated, approved, spam and trash.
    let views = items(got.get("views").unwrap());
    let keys_of: Vec<Value> = views
        .iter()
        .map(|v| v.get("key").cloned().unwrap())
        .collect();
    assert_eq!(
        keys_of,
        items(&list(&[
            "all",
            "mine",
            "moderated",
            "approved",
            "spam",
            "trash"
        ]))
    );
    assert_eq!(views[0].get("label"), Some(&s("All (2)")));
    // `comment_row` is the widget's row, built with every area it needs.
    assert_eq!(
        comment_row(&world.ports(), 1, 7).unwrap(),
        (rows[0].clone(), Vec::new())
    );
    // Each row's filters fire before the views'.
    let fired = world.fired();
    let at = |h: &str| fired.iter().position(|x| x == h).unwrap();
    assert!(at("comment_author_link_rel") < at("comment_excerpt"));
}

#[test]
fn recent_comments_rel_and_excerpt_filters_get_ids() {
    let world = comments_world();
    world.comments.insert(comment(7, 3, "1"));
    *world.helpers.respond.borrow_mut() = Some(Rc::new(|hook: &str| match hook {
        "comment_author_link_rel" => Some(Ok(list(&["nofollow"]))),
        "comment_excerpt" => Some(Ok(s("Filtered &amp; short"))),
        _ => None,
    }));
    let got = widget(&answer(&world), "dashboard_recent_comments");
    let rows = items(got.get("comments").unwrap());
    assert_eq!(
        rows[0].get("author").and_then(|a| a.get("rel")),
        Some(&s("nofollow"))
    );
    assert_eq!(rows[0].get("excerpt"), Some(&s("Filtered & short")));
    let applied = world.helpers.applied.borrow();
    let args = |hook: &str| {
        applied
            .iter()
            .find(|(h, _)| h == hook)
            .map(|(_, a)| a.clone())
            .unwrap_or_else(|| panic!("{hook} not applied"))
    };
    assert_eq!(
        args("comment_author_link_rel"),
        [
            HookArg::Value(list(&["external", "nofollow", "ugc"])),
            HookArg::Comment(7)
        ]
    );
    assert_eq!(
        args("comment_excerpt"),
        [
            HookArg::Value(s("Comment 7")),
            HookArg::Value(Value::Int(7))
        ]
    );
}

#[test]
fn recent_comments_actions_html_only_when_hooked() {
    let world = comments_world();
    world.comments.insert(comment(7, 3, "1"));
    let got = widget(&answer(&world), "dashboard_recent_comments");
    let rows = items(got.get("comments").unwrap());
    assert_eq!(rows[0].get("actionsHtml"), Some(&Value::Null));

    let world = comments_world();
    world.comments.insert(comment(7, 3, "1"));
    world.helpers.hook(&["comment_row_actions"]);
    let got = widget(&answer(&world), "dashboard_recent_comments");
    let rows = items(got.get("comments").unwrap());
    assert_eq!(
        rows[0].get("actionsHtml"),
        Some(&s("<span class=\"approve\">7</span>"))
    );
    // `$GLOBALS['comment']` is put back after the row.
    assert_eq!(world.helpers.global_comment.get(), None);
}

#[test]
fn recent_comments_views_html_through_list_tables() {
    let views_html = Value::List(vec![Value::map([
        ("key", s("all")),
        ("html", s("<a href='edit-comments.php'>Everything</a>")),
    ])]);

    // Not hooked: no table is built, `viewsHtml` is null.
    let world = comments_world();
    world.bind(&["list-tables"]);
    world.comments.insert(comment(7, 3, "1"));
    let got = widget(&answer(&world), "dashboard_recent_comments");
    assert_eq!(got.get("viewsHtml"), Some(&Value::Null));
    assert!(world.list_tables.requests.borrow().is_empty());

    // Hooked: the Comments table's views, on the Dashboard screen.
    let world = comments_world();
    world.bind(&["list-tables"]);
    world.comments.insert(comment(7, 3, "1"));
    world.helpers.hook(&["views_dashboard"]);
    world
        .list_tables
        .parts
        .borrow_mut()
        .insert("viewsHtml".to_owned(), views_html.clone());
    let got = answer(&world);
    assert_eq!(
        widget(&got, "dashboard_recent_comments").get("viewsHtml"),
        Some(&views_html)
    );
    assert_eq!(got.get("unavailable"), None);
    let requests = world.list_tables.requests.borrow();
    assert_eq!(requests.len(), 1);
    assert_eq!(requests[0].table, ListTable::Comments);
    assert_eq!(requests[0].screen_id, "dashboard");
    assert_eq!(requests[0].parts, [ListPart::Views]);
    drop(requests);

    // Hooked with the list tables unbound: null, and `list-tables` listed.
    let world = comments_world();
    world.comments.insert(comment(7, 3, "1"));
    world.helpers.hook(&["comment_status_links"]);
    let got = answer(&world);
    assert_eq!(
        widget(&got, "dashboard_recent_comments").get("viewsHtml"),
        Some(&Value::Null)
    );
    assert_eq!(got.get("unavailable"), Some(&list(&["list-tables"])));
}

#[test]
fn recent_comments_nonces_unbound_actions_null() {
    let world = comments_world();
    world.comments.insert(comment(7, 3, "1"));
    world.nonces_unbound.set(true);
    world.helpers.hook(&["comment_row_actions"]);
    let got = answer(&world);
    let rows = items(
        widget(&got, "dashboard_recent_comments")
            .get("comments")
            .unwrap(),
    );
    assert_eq!(rows[0].get("actions"), Some(&Value::Null));
    // The classic row's HTML carries nonces too: not built either.
    assert_eq!(rows[0].get("actionsHtml"), Some(&Value::Null));
    assert_eq!(got.get("unavailable"), Some(&list(&["nonces"])));
    // `comment_row` names the area it was built without.
    assert_eq!(comment_row(&world.ports(), 1, 7).unwrap().1, ["nonces"]);

    // Avatars on and unbound too: the avatar is null, `avatars` listed after `nonces`.
    let world = comments_world();
    world.comments.insert(comment(7, 3, "1"));
    world.nonces_unbound.set(true);
    world
        .options
        .values
        .borrow_mut()
        .insert("show_avatars".to_owned(), HookValue::Str("1".to_owned()));
    let got = answer(&world);
    let rows = items(
        widget(&got, "dashboard_recent_comments")
            .get("comments")
            .unwrap(),
    );
    assert_eq!(rows[0].get("avatar"), Some(&Value::Null));
    assert_eq!(got.get("unavailable"), Some(&list(&["nonces", "avatars"])));

    // With avatars bound, the 50-pixel avatar.
    let world = comments_world();
    world.bind(&["avatars"]);
    world.comments.insert(comment(7, 3, "1"));
    world
        .options
        .values
        .borrow_mut()
        .insert("show_avatars".to_owned(), HookValue::Str("1".to_owned()));
    let got = answer(&world);
    let rows = items(
        widget(&got, "dashboard_recent_comments")
            .get("comments")
            .unwrap(),
    );
    assert_eq!(
        rows[0].get("avatar"),
        Some(&s("https://avatars.test/ann@example.test?s=50"))
    );
    assert_eq!(got.get("unavailable"), None);
}

#[test]
fn recent_comments_quicktags() {
    let world = comments_world();
    let got = widget(&answer(&world), "dashboard_recent_comments");
    assert_eq!(
        got,
        Value::map([
            ("comments", Value::List(Vec::new())),
            ("views", Value::List(Vec::new())),
            ("viewsHtml", Value::Null),
            (
                "replyForm",
                Value::map([(
                    "quicktags",
                    Value::map([("id", s("replycontent")), ("buttons", s(REPLY_BUTTONS))]),
                )]),
            ),
        ])
    );

    // The comments area unbound: a failed widget, `comments` listed.
    let unbound = crate::world(
        "dashboard_recent_comments",
        "wp_dashboard_recent_comments_widget",
        &[],
    );
    let got = answer(&unbound);
    assert!(
        got.get("pluginWidgets")
            .and_then(|p| p.get("dashboard_recent_comments"))
            .is_some()
    );
    assert_eq!(got.get("unavailable"), Some(&list(&["comments"])));
}

#[test]
fn activity_runs_in_a_wordpress_loop() {
    let world = activity_world();
    world.helpers.loop_posts.borrow_mut().insert(
        "future".to_owned(),
        vec![row(11, "future"), row(12, "future")],
    );
    world
        .helpers
        .timestamps
        .borrow_mut()
        .insert(11, at(2026, 12, 9, 8));
    widget(&answer(&world), "dashboard_activity");

    // Each row is built with its post as the loop's global post, and the main query's is put back after.
    assert_eq!(
        *world.helpers.title_reads.borrow(),
        [(11, Some(11)), (12, Some(12))]
    );
    assert_eq!(world.helpers.loop_post.get(), None);
    // The loop's hooks, as WP_Query fires them: the first query's rows, its end and reset; the second, no results and
    // no reset (the reference returns before `wp_reset_postdata()`). The site's day is read inside the loop.
    let fired: Vec<String> = world
        .fired()
        .into_iter()
        .filter(|h| {
            h.starts_with("loop_")
                || h == "the_post"
                || h == "wp_reset_postdata"
                || h.starts_with("current_time")
                || h == "dashboard_recent_posts_query_args"
        })
        .collect();
    assert_eq!(
        fired,
        [
            "dashboard_recent_posts_query_args",
            // The site's day, read after the first `have_posts()` and before the first `the_post()` (N2).
            "current_time:Y-m-d",
            "current_time:Y",
            "loop_start",
            "the_post",
            "the_post",
            "loop_end",
            "wp_reset_postdata",
            "dashboard_recent_posts_query_args",
            "loop_no_results",
        ]
    );
}

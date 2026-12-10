//! `posts/{id}/inline`: Quick Edit, as `WP_REST_Admin_Posts_Controller::inline_item()` saves a post and answers its
//! row (the reference cases of `wpAdminPostsWrites.php` and `wpAdminPostActions.php`).

mod support;

use std::rc::Rc;

use speedyspec_admin::error_reply;
use speedyspec_admin_contracts::AdminReply;
use speedyspec_admin_posts::{POSTS_INLINE, posts_operations};
use speedyspec_admin_shell::ShellFailure;
use speedyspec_operation_contracts::Value;
use speedyspec_php_serialize::{PhpKey, PhpValue};
use speedyspec_wp_hooks_contracts::{HookValue, Key};
use speedyspec_wp_list_tables_contracts::{ListPart, ListRequest, ListTable};
use speedyspec_wp_posts_contracts::{
    EditRefused, Post, PostDate, PostDateTime, PostId, PostStatusName, PostTypeName, Slug,
};
use support::fakes::{World, call, s};

fn map(entries: &[(&str, Value)]) -> Value {
    Value::map(entries.iter().map(|(k, v)| (*k, v.clone())))
}

fn text(value: &str) -> PhpValue {
    PhpValue::Str(value.as_bytes().to_vec())
}

/// A world with post 5 (a published `post` by user 3, open to comments and pings, dated 2026-01-02 03:04:05, in
/// categories 2 and 7 and tagged `a,b`), an editor who may do everything Quick Edit checks, post 5 sticky, every area
/// bound, and a list table that answers a row.
fn world() -> Rc<World> {
    let world = World::with_types();
    {
        let mut types = world.helpers.types.borrow_mut();
        let post = types.iter_mut().find(|t| t.name == "post").unwrap();
        post.supports = ["title", "editor", "author", "comments", "trackbacks"]
            .iter()
            .map(|f| (*f).to_owned())
            .collect();
    }
    world.posts.insert(Post {
        id: PostId(5),
        author: 3,
        date: PostDate {
            local: PostDateTime::new("2026-01-02 03:04:05"),
            gmt: PostDateTime::new("2026-01-02 03:04:05"),
        },
        content: b"Body \"q\"".to_vec(),
        excerpt: b"Ex".to_vec(),
        title: b"Old".to_vec(),
        name: Slug::from("hello"),
        post_type: PostTypeName::new("post"),
        ..Post::default()
    });
    world.identity.allow(&[
        "edit_post",
        "edit_posts",
        "edit_others_posts",
        "publish_posts",
        "assign_categories",
        "assign_post_tags",
    ]);
    world.options.values.borrow_mut().insert(
        "sticky_posts".to_owned(),
        HookValue::Array(vec![(Key::Int(0), HookValue::Int(5))]),
    );
    world
        .taxonomies
        .add("category", true, &["post"], true, "assign_categories");
    world
        .taxonomies
        .add("post_tag", false, &["post"], true, "assign_post_tags");
    world
        .editing
        .term_ids
        .borrow_mut()
        .insert((5, "category".to_owned()), vec![2, 7]);
    world
        .editing
        .terms_to_edit
        .borrow_mut()
        .insert((5, "post_tag".to_owned()), "a,b".to_owned());
    world.users.names.borrow_mut().insert(9, "A & B".to_owned());
    *world.list_tables.row.borrow_mut() = Some(map(&[("html", s("<tr>"))]));
    world.bind(&["post-editing", "terms", "users", "list-tables"]);
    Rc::new(world)
}

fn inline_as(world: &Rc<World>, id: &str, body: Value, user: Option<u64>) -> AdminReply {
    let operations = posts_operations(world.factory());
    let operation = operations
        .iter()
        .find(|o| o.route.as_str() == POSTS_INLINE)
        .expect("the inline operation");
    let mut request = call(body, &[], &[("id", s(id))]);
    request.user = user;
    match operation.handler.handle(&request) {
        Ok(reply) => reply,
        Err(error) => error_reply(error),
    }
}

fn inline(world: &Rc<World>, body: Value) -> AdminReply {
    inline_as(world, "5", body, Some(1))
}

fn fields(entries: &[(&str, Value)]) -> Value {
    map(&[("fields", map(entries))])
}

fn error_of(reply: &AdminReply) -> (u16, String, String) {
    let field = |name: &str| match reply.body.get(name) {
        Some(Value::String(s)) => s.clone(),
        other => panic!("{name}: {other:?} in {:?}", reply.body),
    };
    (reply.status, field("code"), field("message"))
}

fn err(status: u16, code: &str, message: &str) -> (u16, String, String) {
    (status, code.to_owned(), message.to_owned())
}

#[test]
fn inline_saves_and_answers_row() {
    let world = world();
    let body = map(&[
        ("fields", map(&[("post_title", s("New"))])),
        (
            "list",
            map(&[
                ("orderby", s("title")),
                ("trashed", s("1")),
                ("paged", s("2")),
            ]),
        ),
    ]);
    let reply = inline(&world, body);
    assert_eq!(reply.status, 200, "{:?}", reply.body);
    assert_eq!(
        reply.body,
        map(&[("id", Value::Int(5)), ("row", map(&[("html", s("<tr>"))]))])
    );
    assert_eq!(world.editing.edits.borrow().len(), 1);
    assert_eq!(world.editing.field(0, "post_title"), Some(text("New")));
    assert_eq!(world.editing.field(0, "post_ID"), Some(text("5")));
    // The content and the excerpt come from the database, slashed as `$_POST` is.
    assert_eq!(
        world.editing.field(0, "content"),
        Some(text("Body \\\"q\\\""))
    );
    assert_eq!(world.editing.field(0, "excerpt"), Some(text("Ex")));
    assert_eq!(
        *world.list_tables.requests.borrow(),
        vec![ListRequest {
            table: ListTable::Posts,
            screen_id: "edit-post".to_owned(),
            query: vec![
                ("orderby".to_owned(), "title".to_owned()),
                ("paged".to_owned(), "2".to_owned()),
            ],
            parts: vec![ListPart::Row {
                id: 5,
                level: Some(0),
            }],
        }]
    );
}

#[test]
fn inline_list_tables_unbound_row_null() {
    let world = world();
    world.unbind("list-tables");
    let reply = inline(&world, fields(&[("post_title", s("New"))]));
    assert_eq!(reply.status, 200, "{:?}", reply.body);
    assert_eq!(
        reply.body,
        map(&[
            ("id", Value::Int(5)),
            ("row", Value::Null),
            ("unavailable", Value::List(vec![s("list-tables")])),
        ])
    );
    assert_eq!(world.editing.edits.borrow().len(), 1);
}

#[test]
fn inline_row_of_a_hierarchical_type_has_its_level() {
    let world = world();
    world.identity.allow(&["edit_page", "edit_pages"]);
    world.posts.insert(Post {
        id: PostId(8),
        post_type: PostTypeName::new("page"),
        ..Post::default()
    });
    world.posts.ancestors.borrow_mut().insert(8, vec![4, 2]);
    let reply = inline_as(&world, "8", fields(&[("post_title", s("P"))]), Some(1));
    assert_eq!(reply.status, 200, "{:?}", reply.body);
    let requests = world.list_tables.requests.borrow();
    assert_eq!(requests[0].screen_id, "edit-page");
    assert_eq!(
        requests[0].query,
        vec![("post_type".to_owned(), "page".to_owned())]
    );
    assert_eq!(
        requests[0].parts,
        vec![ListPart::Row {
            id: 8,
            level: Some(2)
        }]
    );
}

#[test]
fn inline_row_null_without_the_types_edit_posts() {
    let world = world();
    world
        .identity
        .allow(&["edit_post", "edit_others_posts", "publish_posts"]);
    let reply = inline(&world, fields(&[("post_title", s("New"))]));
    assert_eq!(
        reply.body,
        map(&[("id", Value::Int(5)), ("row", Value::Null)])
    );
    assert!(world.list_tables.requests.borrow().is_empty());
}

#[test]
fn inline_row_null_when_the_table_fails() {
    let world = world();
    world.list_tables.fail.set(true);
    let reply = inline(&world, fields(&[("post_title", s("New"))]));
    assert_eq!(
        reply.body,
        map(&[("id", Value::Int(5)), ("row", Value::Null)])
    );
}

#[test]
fn inline_ignores_fields_outside_allowlist() {
    let world = world();
    let reply = inline(
        &world,
        fields(&[
            ("post_title", s("x")),
            ("post_format", s("aside")),
            ("meta", map(&[("a", s("b"))])),
            ("post_content", s("sneaky")),
        ]),
    );
    assert_eq!(reply.status, 200, "{:?}", reply.body);
    let keys = world.editing.keys(0);
    for absent in ["post_format", "meta", "post_content"] {
        assert!(!keys.contains(&absent.to_owned()), "{absent} in {keys:?}");
    }
}

#[test]
fn inline_field_shape_400() {
    let world = world();
    let reply = inline(&world, fields(&[("post_title", Value::List(vec![s("x")]))]));
    assert_eq!(
        error_of(&reply),
        err(
            400,
            "rest_invalid_param",
            "The field post_title does not have the form's shape."
        )
    );
    assert!(world.editing.edits.borrow().is_empty());
}

#[test]
fn inline_kept_fields_fill_omitted() {
    let world = world();
    let reply = inline(&world, fields(&[("post_title", s("x"))]));
    assert_eq!(reply.status, 200, "{:?}", reply.body);
    let field = |name: &str| world.editing.field(0, name);
    assert_eq!(field("comment_status"), Some(text("open")));
    assert_eq!(field("ping_status"), Some(text("open")));
    assert_eq!(field("sticky"), Some(text("sticky")));
    assert_eq!(field("post_author"), Some(text("3")));
    for (part, value) in [
        ("aa", "2026"),
        ("mm", "01"),
        ("jj", "02"),
        ("hh", "03"),
        ("mn", "04"),
        ("ss", "05"),
    ] {
        assert_eq!(field(part), Some(text(value)), "{part}");
    }
    assert_eq!(
        field("post_category"),
        Some(PhpValue::Array(vec![
            (PhpKey::Int(0), text("2")),
            (PhpKey::Int(1), text("7")),
        ]))
    );
    assert_eq!(
        field("tax_input"),
        Some(PhpValue::Array(vec![(
            PhpKey::Str(b"post_tag".to_vec()),
            text("a, b")
        )]))
    );
    // `editable_slug` is given the slug and the post.
    let applied = world.helpers.applied.borrow();
    assert_eq!(applied[0].0, "editable_slug");
    assert_eq!(
        applied[0].1,
        vec![
            speedyspec_admin_content::HookArg::Value(s("hello")),
            speedyspec_admin_content::HookArg::Post(5),
        ]
    );
}

#[test]
fn inline_kept_fields_keep_what_was_given() {
    let world = world();
    let reply = inline(
        &world,
        fields(&[
            ("comment_status", s("")),
            ("sticky", s("")),
            ("post_author", s("4")),
            ("aa", s("2020")),
            ("post_category", Value::List(vec![s("9")])),
            ("tax_input", map(&[("post_tag", s("z"))])),
        ]),
    );
    assert_eq!(reply.status, 200, "{:?}", reply.body);
    let field = |name: &str| world.editing.field(0, name);
    // An empty comment status is closed (_wp_admin_inline_save_data()).
    assert_eq!(field("comment_status"), Some(text("closed")));
    assert_eq!(field("sticky"), Some(text("")));
    assert_eq!(field("post_author"), Some(text("4")));
    assert_eq!(field("aa"), Some(text("2020")));
    assert_eq!(field("mm"), Some(text("01")));
    assert_eq!(
        field("post_category"),
        Some(PhpValue::Array(vec![(PhpKey::Int(0), text("9"))]))
    );
    assert_eq!(
        field("tax_input"),
        Some(PhpValue::Array(vec![(
            PhpKey::Str(b"post_tag".to_vec()),
            text("z")
        )]))
    );
}

#[test]
fn inline_kept_fields_need_the_capabilities() {
    let world = world();
    // An author: no edit_others_posts, no assign_post_tags.
    world.identity.allow(&[
        "edit_post",
        "edit_posts",
        "publish_posts",
        "assign_categories",
    ]);
    let reply = inline(&world, fields(&[("post_title", s("x"))]));
    assert_eq!(reply.status, 200, "{:?}", reply.body);
    let field = |name: &str| world.editing.field(0, name);
    assert_eq!(field("sticky"), None);
    assert_eq!(field("post_author"), None);
    assert_eq!(field("tax_input"), None);
    assert!(field("post_category").is_some());
}

#[test]
fn inline_quick_edit_taxonomy_filter_false_drops() {
    let world = world();
    *world.hooks.respond.borrow_mut() = Some(Rc::new(|hook: &str, args: &[Value]| {
        (hook == "quick_edit_show_taxonomy" && args.get(1) == Some(&s("post_tag")))
            .then_some(Value::Bool(false))
    }));
    let reply = inline(&world, fields(&[("post_title", s("x"))]));
    assert_eq!(reply.status, 200, "{:?}", reply.body);
    assert_eq!(world.editing.field(0, "tax_input"), None);
    assert!(world.editing.field(0, "post_category").is_some());

    // A tag box the filter hides drops what was sent for it too.
    let reply = inline(
        &world,
        fields(&[("tax_input", map(&[("post_tag", s("c"))]))]),
    );
    assert_eq!(reply.status, 200, "{:?}", reply.body);
    assert_eq!(
        world.editing.field(1, "tax_input"),
        Some(PhpValue::Array(Vec::new()))
    );
}

#[test]
fn inline_editable_slug_failure_keeps_the_default() {
    let world = world();
    // editable_slug dies: the slug is the post's (it is not a field), and the save goes on.
    *world.helpers.respond.borrow_mut() = Some(Rc::new(|hook: &str| {
        (hook == "editable_slug").then(|| {
            Err(ShellFailure::Died {
                message: "no".to_owned(),
                status: 500,
            })
        })
    }));
    let reply = inline(&world, fields(&[("post_title", s("x"))]));
    assert_eq!(reply.status, 200, "{:?}", reply.body);
}

#[test]
fn inline_save_data_taxonomy_filter_failure_answers_it() {
    let world = world();
    *world.hooks.fail.borrow_mut() = Some((
        "quick_edit_show_taxonomy".to_owned(),
        ShellFailure::Died {
            message: "Stop".to_owned(),
            status: 418,
        },
    ));
    let reply = inline(&world, fields(&[("post_title", s("x"))]));
    // The kept fields' firings keep their default, so the post's tags are sent; the save's own firing dies, as
    // WordPress's JSON die handler answers it.
    assert_eq!(error_of(&reply), err(418, "wp_die", "Stop"));
    assert!(world.editing.edits.borrow().is_empty());
}

#[test]
fn inline_locked_409_no_edit() {
    let world = world();
    world.locks.holder.set(Some(9));
    let reply = inline(&world, fields(&[("post_title", s("x"))]));
    assert_eq!(
        error_of(&reply),
        err(
            409,
            "admin_inline_save_locked",
            "Saving is disabled: A & B is currently editing this post."
        )
    );
    assert!(world.editing.edits.borrow().is_empty());
}

#[test]
fn inline_locked_through_php_sprintf() {
    let world = world();
    world.helpers.translations.borrow_mut().insert(
        "Saving is disabled: %s is currently editing this post.".to_owned(),
        // The name is escaped first: `A &amp; B` is nine characters.
        "[%-11s] is editing.".to_owned(),
    );
    world.locks.holder.set(Some(9));
    let reply = inline(&world, fields(&[("post_title", s("x"))]));
    assert_eq!(
        error_of(&reply),
        err(409, "admin_inline_save_locked", "[A & B  ] is editing.")
    );
    assert!(world.editing.edits.borrow().is_empty());
}

#[test]
fn inline_locked_sprintf_throw_500() {
    let world = world();
    world.helpers.translations.borrow_mut().insert(
        "Saving is disabled: %s is currently editing this post.".to_owned(),
        "%s and %s".to_owned(),
    );
    world.locks.holder.set(Some(9));
    let reply = inline(&world, fields(&[("post_title", s("x"))]));
    assert_eq!(
        error_of(&reply),
        err(
            500,
            "internal_server_error",
            "There has been a critical error on this website."
        )
    );
    assert!(world.editing.edits.borrow().is_empty());
}

#[test]
fn inline_locked_page_says_page() {
    let world = world();
    world.identity.allow(&["edit_page"]);
    world.posts.insert(Post {
        id: PostId(8),
        post_type: PostTypeName::new("page"),
        ..Post::default()
    });
    world.locks.holder.set(Some(9));
    let reply = inline_as(&world, "8", fields(&[("post_title", s("x"))]), Some(1));
    assert_eq!(
        error_of(&reply),
        err(
            409,
            "admin_inline_save_locked",
            "Saving is disabled: A & B is currently editing this page."
        )
    );
}

#[test]
fn inline_locked_user_gone_someone() {
    let world = world();
    world.locks.holder.set(Some(10));
    let reply = inline(&world, fields(&[("post_title", s("x"))]));
    assert_eq!(
        error_of(&reply),
        err(
            409,
            "admin_inline_save_locked",
            "Saving is disabled: Someone is currently editing this post."
        )
    );
    assert!(world.editing.edits.borrow().is_empty());
}

#[test]
fn inline_draft_slug_made_unique() {
    let world = world();
    world.posts.posts.borrow_mut().get_mut(&5).unwrap().status = PostStatusName::new("draft");
    *world.editing.unique.borrow_mut() = Some("x-2".to_owned());
    let reply = inline(&world, fields(&[("post_name", s("x"))]));
    assert_eq!(reply.status, 200, "{:?}", reply.body);
    assert_eq!(
        *world.editing.slugs.borrow(),
        vec![(
            "x".to_owned(),
            5,
            "publish".to_owned(),
            "post".to_owned(),
            0
        )]
    );
    assert_eq!(world.editing.field(0, "post_name"), Some(text("x-2")));
}

#[test]
fn inline_published_slug_left_to_edit_post() {
    let world = world();
    let reply = inline(&world, fields(&[("post_name", s("x"))]));
    assert_eq!(reply.status, 200, "{:?}", reply.body);
    assert!(world.editing.slugs.borrow().is_empty());
    assert_eq!(world.editing.field(0, "post_name"), Some(text("x")));
}

#[test]
fn inline_status_from_the_form() {
    let world = world();
    inline(
        &world,
        fields(&[("keep_private", s("private")), ("_status", s("draft"))]),
    );
    assert_eq!(world.editing.field(0, "post_status"), Some(text("private")));
    assert_eq!(world.editing.field(0, "visibility"), Some(text("private")));
    inline(
        &world,
        fields(&[("_status", s("pending")), ("post_parent", s("3"))]),
    );
    assert_eq!(world.editing.field(1, "post_status"), Some(text("pending")));
    assert_eq!(world.editing.field(1, "visibility"), None);
    assert_eq!(world.editing.field(1, "parent_id"), Some(text("3")));
}

#[test]
fn inline_edit_date_added_with_all_six() {
    let world = world();
    // The kept fields complete the date: edit_date is added.
    inline(&world, fields(&[("post_title", s("x"))]));
    assert_eq!(world.editing.field(0, "edit_date"), Some(text("true")));

    // A type with no object keeps the fields as given: five date fields add nothing, six do.
    world.identity.allow(&["edit_post"]);
    world.posts.insert(Post {
        id: PostId(6),
        post_type: PostTypeName::new("ghost"),
        ..Post::default()
    });
    let five = [
        ("aa", s("2020")),
        ("mm", s("01")),
        ("jj", s("02")),
        ("hh", s("03")),
        ("mn", s("04")),
    ];
    inline_as(&world, "6", fields(&five), Some(1));
    assert_eq!(world.editing.field(1, "edit_date"), None);
    let mut six = five.to_vec();
    six.push(("ss", s("05")));
    inline_as(&world, "6", fields(&six), Some(1));
    assert_eq!(world.editing.field(2, "edit_date"), Some(text("true")));
}

#[test]
fn inline_edit_post_died_status() {
    for (given, answered) in [(200, 400), (0, 400), (403, 403)] {
        let world = world();
        *world.editing.refuse.borrow_mut() = Some(EditRefused::Died {
            message: "<p>Invalid date.</p>".to_owned(),
            status: given,
        });
        let reply = inline(&world, fields(&[("post_title", s("x"))]));
        assert_eq!(
            error_of(&reply),
            err(answered, "admin_inline_save_refused", "Invalid date."),
            "{given}"
        );
        assert_eq!(
            *world.die_capture.runs.borrow(),
            vec![("admin_inline_save_refused".to_owned(), 400)]
        );
    }
}

#[test]
fn inline_edit_post_error_is_text() {
    let world = world();
    *world.editing.refuse.borrow_mut() = Some(EditRefused::Error {
        code: "acme_refused".to_owned(),
        message: "<b>No</b> &amp; never".to_owned(),
        status: None,
    });
    let reply = inline(&world, fields(&[("post_title", s("x"))]));
    assert_eq!(error_of(&reply), err(400, "acme_refused", "No & never"));
}

#[test]
fn inline_invalid_screen_400_before_login() {
    let world = world();
    let reply = inline_as(
        &world,
        "5",
        map(&[("fields", map(&[])), ("screen", s("nope"))]),
        None,
    );
    assert_eq!(reply.status, 400);
    assert_eq!(reply.body.get("code"), Some(&s("rest_invalid_param")));
    let params = reply
        .body
        .get("data")
        .and_then(|d| d.get("params"))
        .cloned();
    assert_eq!(
        params,
        Some(map(&[("screen", s("screen is not one of edit-posts."))]))
    );
    assert!(world.identity.checked().is_empty());
}

#[test]
fn inline_fields_required_before_login() {
    let world = world();
    let reply = inline_as(&world, "5", map(&[]), None);
    assert_eq!(reply.status, 400);
    assert_eq!(
        reply.body.get("code"),
        Some(&s("rest_missing_callback_param"))
    );
}

#[test]
fn inline_signed_out_401() {
    let world = world();
    let reply = inline_as(&world, "5", fields(&[]), None);
    assert_eq!(
        error_of(&reply),
        err(
            401,
            "rest_not_logged_in",
            "You are not currently logged in."
        )
    );
}

#[test]
fn inline_missing_post_404() {
    let world = world();
    let reply = inline_as(&world, "77", fields(&[]), Some(1));
    assert_eq!(
        error_of(&reply),
        err(404, "rest_post_invalid_id", "Invalid post ID.")
    );
}

#[test]
fn inline_plugin_builder_answer() {
    let world = world();
    world
        .answers
        .plugins
        .borrow_mut()
        .push(("acme".to_owned(), map(&[("acme", Value::Int(1))])));
    let reply = inline(&world, map(&[("fields", map(&[])), ("screen", s("acme"))]));
    assert_eq!(reply.status, 200, "{:?}", reply.body);
    assert_eq!(reply.body, map(&[("acme", Value::Int(1))]));
    assert!(world.list_tables.requests.borrow().is_empty());
    let built = world.answers.built.borrow();
    assert_eq!(built[0].0, "acme");
    assert_eq!(built[0].1, "wp_admin_posts_list_answer");
    assert_eq!(
        built[0].2,
        map(&[("id", Value::Int(5)), ("list", Value::List(Vec::new()))])
    );
}

#[test]
fn inline_post_editing_unbound_501_after_403() {
    let world = world();
    world.unbind("post-editing");
    world.identity.allow(&[]);
    let reply = inline(&world, fields(&[("post_title", s("x"))]));
    assert_eq!(
        error_of(&reply),
        err(
            403,
            "admin_inline_save_forbidden",
            "Sorry, you are not allowed to edit this post."
        )
    );
    world.identity.allow(&["edit_post"]);
    let reply = inline(&world, fields(&[("post_title", s("x"))]));
    assert_eq!(reply.status, 501);
    assert_eq!(
        reply.body.get("data").and_then(|d| d.get("area")),
        Some(&s("post-editing"))
    );
    assert!(world.editing.edits.borrow().is_empty());
    assert_eq!(world.locks.checks.get(), 0);
    assert!(world.write_scope.used.borrow().is_empty());
}

#[test]
fn inline_other_areas_unbound_501() {
    for (area, answered) in [("terms", "terms"), ("users", "users")] {
        let world = world();
        world.unbind(area);
        let reply = inline(&world, fields(&[("post_title", s("x"))]));
        assert_eq!(reply.status, 501, "{area}");
        assert_eq!(
            reply.body.get("data").and_then(|d| d.get("area")),
            Some(&s(answered))
        );
        assert!(world.write_scope.used.borrow().is_empty());
    }
}

#[test]
fn inline_hook_order() {
    let world = world();
    let reply = inline(&world, fields(&[("post_title", s("x"))]));
    assert_eq!(reply.status, 200, "{:?}", reply.body);
    assert_eq!(
        world.fired(),
        [
            "wp_admin_post_answer_builders",
            "is_sticky",
            "editable_slug",
            "is_sticky",
            "quick_edit_show_taxonomy",
            "quick_edit_show_taxonomy",
            "without_posted_body:enter",
            "quick_edit_show_taxonomy",
            "wp_die_handler",
            "without_posted_body:exit",
            "wp_admin_post_answer_builders",
        ]
    );
    // The kept fields' filter is given the raw switch, the taxonomy and the post type.
    let calls = world.hooks.calls.borrow();
    let quick: Vec<&Vec<Value>> = calls
        .iter()
        .filter(|(hook, _)| hook == "quick_edit_show_taxonomy")
        .map(|(_, args)| args)
        .collect();
    assert_eq!(*quick[0], vec![Value::Bool(true), s("category"), s("post")]);
    assert_eq!(*quick[2], vec![Value::Bool(true), s("post_tag"), s("post")]);
    let sticky: Vec<&Vec<Value>> = calls
        .iter()
        .filter(|(hook, _)| hook == "is_sticky")
        .map(|(_, args)| args)
        .collect();
    assert_eq!(*sticky[0], vec![Value::Bool(true), Value::Int(5)]);
}

#[test]
fn inline_post_superglobal_empty() {
    let world = world();
    inline(&world, fields(&[("post_title", s("x"))]));
    assert_eq!(
        *world.write_scope.used.borrow(),
        vec!["without_posted_body".to_owned()]
    );
}

#[test]
fn inline_kept_fields_see_the_posted_body() {
    let world = world();
    let reply = inline(&world, fields(&[("post_title", s("x"))]));
    assert_eq!(reply.status, 200, "{:?}", reply.body);
    // As inline_item(): the kept fields' hooks fire before _wp_admin_without_posted_body(), which wraps only the save.
    let fired = world.fired();
    let enter = fired
        .iter()
        .position(|hook| hook == "without_posted_body:enter")
        .expect("the save ran in the bracket");
    let first_quick_edit = fired
        .iter()
        .position(|hook| hook == "quick_edit_show_taxonomy")
        .unwrap();
    for hook in ["is_sticky", "editable_slug"] {
        let at = fired.iter().position(|h| h == hook).unwrap();
        assert!(at < enter, "{hook} in the bracket: {fired:?}");
    }
    assert!(first_quick_edit < enter, "{fired:?}");
    assert_eq!(
        fired
            .iter()
            .filter(|hook| *hook == "quick_edit_show_taxonomy")
            .count(),
        3
    );
    // The save's own taxonomy check and edit_post run inside.
    let exit = fired
        .iter()
        .position(|hook| hook == "without_posted_body:exit")
        .unwrap();
    let die = fired
        .iter()
        .position(|hook| hook == "wp_die_handler")
        .unwrap();
    assert!(enter < die && die < exit, "{fired:?}");
}

#[test]
fn inline_kept_fields_errors_before_the_bracket() {
    let world = world();
    let reply = inline(&world, fields(&[("post_title", Value::List(vec![s("x")]))]));
    assert_eq!(reply.status, 400);
    let reply = inline_as(&world, "77", fields(&[]), Some(1));
    assert_eq!(reply.status, 404);
    assert!(world.write_scope.used.borrow().is_empty());
}

#[test]
fn inline_captured_die_is_text_once() {
    for (response, answered) in [(200, 400), (409, 409)] {
        let world = world();
        // PhpDieCapture strips the tags of wp_die()'s message, and decodes nothing.
        *world.die_capture.die.borrow_mut() = Some((
            "Can&#8217;t save &amp;lt;b&amp;gt; now".to_owned(),
            response,
        ));
        let reply = inline(&world, fields(&[("post_title", s("x"))]));
        assert_eq!(
            error_of(&reply),
            err(
                answered,
                "admin_inline_save_refused",
                "Can\u{2019}t save &lt;b&gt; now"
            ),
            "{response}"
        );
    }
}

#[test]
fn inline_edit_post_died_is_decoded_once() {
    let world = world();
    *world.editing.refuse.borrow_mut() = Some(EditRefused::Died {
        message: "<p>Can&#8217;t &amp;amp; won&#039;t</p>".to_owned(),
        status: 403,
    });
    let reply = inline(&world, fields(&[("post_title", s("x"))]));
    assert_eq!(
        error_of(&reply),
        err(403, "admin_inline_save_refused", "Can\u{2019}t &amp; won't")
    );
}

#[test]
fn inline_list_tables_unbound_reads_no_ancestors() {
    let world = world();
    world.unbind("list-tables");
    world.identity.allow(&["edit_page", "edit_pages"]);
    world.posts.insert(Post {
        id: PostId(8),
        post_type: PostTypeName::new("page"),
        ..Post::default()
    });
    world.posts.ancestors.borrow_mut().insert(8, vec![4, 2]);
    let reply = inline_as(&world, "8", fields(&[("post_title", s("P"))]), Some(1));
    assert_eq!(
        reply.body,
        map(&[
            ("id", Value::Int(8)),
            ("row", Value::Null),
            ("unavailable", Value::List(vec![s("list-tables")])),
        ])
    );
    assert_eq!(world.posts.ancestor_reads.get(), 0);
}

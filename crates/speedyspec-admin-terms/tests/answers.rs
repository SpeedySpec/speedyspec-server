//! The pieces every term write shares: the list query and path, the referer and redirect, the messages, the answer
//! dispatch, the `edit-tags` and `term` builders, and the write bracket.

mod support;

use speedyspec_admin_content::{HookArg, ScalarQuery};
use speedyspec_admin_contracts::AdminError;
use speedyspec_admin_shell::ShellFailure;
use speedyspec_admin_terms::answers::{AnswerArgs, answer, term_edit_answer, terms_list_answer};
use speedyspec_admin_terms::list::{terms_list_path, terms_list_query};
use speedyspec_admin_terms::messages::term_message;
use speedyspec_admin_terms::redirect::{referer, term_redirect, term_referer};
use speedyspec_admin_terms::write::write;
use speedyspec_operation_contracts::Value;
use speedyspec_wp_list_tables_contracts::{ListPart, ListTable};
use support::fakes::{ADMIN, World, s, term};

const USER: Option<u64> = Some(1);

/// `category` (hierarchical) and `post_tag` (flat) registered, the term ports and the list tables bound, the user
/// allowed to manage and edit categories and tags.
fn world() -> World {
    let world = World::default();
    world.bind(&["terms", "list-tables"]);
    world.taxonomies.add_core_term_taxonomies();
    world.identity.allow(&[
        "manage_categories",
        "edit_categories",
        "manage_post_tags",
        "edit_post_tags",
    ]);
    world.terms.insert(term(5, "category", "News", 0));
    world.terms.insert(term(7, "post_tag", "Blue", 0));
    world
}

fn pairs(query: &ScalarQuery) -> Vec<(&str, &str)> {
    query
        .0
        .iter()
        .map(|(k, v)| (k.as_str(), v.as_str()))
        .collect()
}

fn keys(value: &Value) -> Vec<String> {
    match value {
        Value::Map(map) => map.keys().cloned().collect(),
        other => panic!("not a map: {other:?}"),
    }
}

fn args(id: u64, taxonomy: &str, write: &'static str) -> AnswerArgs {
    AnswerArgs {
        id,
        taxonomy: taxonomy.to_owned(),
        list: Value::map([("orderby", s("name"))]),
        write,
        location: String::new(),
    }
}

fn handler(error: AdminError) -> (String, String, u16) {
    match error {
        AdminError::Handler {
            code,
            message,
            status,
        } => (code, message, status),
        other => panic!("not a handler error: {other:?}"),
    }
}

// The list query and path.

#[test]
fn list_query_names_taxonomy_first() {
    let query = terms_list_query(
        &Value::map([("orderby", s("name")), ("s", s("x"))]),
        "category",
    );
    assert_eq!(
        pairs(&query),
        [("taxonomy", "category"), ("orderby", "name"), ("s", "x")]
    );
}

#[test]
fn list_query_replaces_given_taxonomy_in_place() {
    let query = terms_list_query(
        &Value::map([("s", s("x")), ("taxonomy", s("post_tag"))]),
        "category",
    );
    assert_eq!(pairs(&query), [("s", "x"), ("taxonomy", "category")]);
}

#[test]
fn list_query_drops_transients_and_arrays() {
    let query = terms_list_query(
        &Value::map([
            ("message", s("1")),
            ("error", s("1")),
            ("_wpnonce", s("n")),
            ("_wp_http_referer", s("/x")),
            ("rest_route", s("/ss-admin-api/v1/terms")),
            ("a", Value::List(vec![Value::Int(1)])),
            ("o", Value::map([("k", s("v"))])),
            ("n", Value::Null),
            ("paged", Value::Int(2)),
            ("b", Value::Bool(true)),
        ]),
        "category",
    );
    assert_eq!(
        pairs(&query),
        [("taxonomy", "category"), ("paged", "2"), ("b", "1")]
    );
}

#[test]
fn list_query_of_a_non_array_is_the_taxonomy_alone() {
    let query = terms_list_query(&s("orderby=name"), "category");
    assert_eq!(pairs(&query), [("taxonomy", "category")]);
}

#[test]
fn list_path_empty_is_bare() {
    assert_eq!(terms_list_path(&ScalarQuery::default()), "edit-tags.php");
}

#[test]
fn list_path_urlencodes() {
    let query = ScalarQuery(vec![
        ("taxonomy".to_owned(), "category".to_owned()),
        ("s".to_owned(), "a b&c".to_owned()),
        ("empty".to_owned(), String::new()),
    ]);
    assert_eq!(
        terms_list_path(&query),
        "edit-tags.php?taxonomy=category&s=a+b%26c&empty="
    );
}

// The referer and the redirect.

#[test]
fn term_referer_removes_the_transients() {
    let world = world();
    assert_eq!(
        term_referer(
            &world.ports(),
            "edit-tags.php?_wp_http_referer=x&taxonomy=category&_wpnonce=n&error=1&message=1&paged=2&s=a"
        ),
        "edit-tags.php?taxonomy=category&s=a"
    );
}

#[test]
fn referer_strips_transients() {
    let world = world();
    assert_eq!(
        referer(
            &world.ports(),
            "edit-tags.php?taxonomy=category&message=1&paged=2&_wpnonce=x",
            "category"
        ),
        format!("{ADMIN}edit-tags.php?taxonomy=category")
    );
}

#[test]
fn referer_empty_fallback() {
    let world = world();
    assert_eq!(
        referer(&world.ports(), "", "category"),
        format!("{ADMIN}edit-tags.php?taxonomy=category")
    );
    // The fallback's taxonomy is rawurlencoded.
    assert_eq!(
        referer(&world.ports(), "", "a b"),
        format!("{ADMIN}edit-tags.php?taxonomy=a%20b")
    );
}

#[test]
fn referer_other_host_fallback() {
    let world = world();
    for given in ["//evil.example/", "https://evil.example/wp-admin/"] {
        assert_eq!(
            referer(&world.ports(), given, "category"),
            format!("{ADMIN}edit-tags.php?taxonomy=category"),
            "{given}"
        );
    }
}

#[test]
fn referer_root_relative_gets_admin_origin() {
    let world = world();
    assert_eq!(
        referer(
            &world.ports(),
            "/wp-admin/edit-tags.php?taxonomy=category&message=3",
            "category"
        ),
        "https://example.test/wp-admin/edit-tags.php?taxonomy=category"
    );
}

#[test]
fn term_redirect_paged() {
    let world = world();
    let p = world.ports();
    let list = format!("{ADMIN}edit-tags.php?taxonomy=category");
    assert_eq!(
        term_redirect(&p, &list, 3, "category").unwrap(),
        format!("{list}&paged=3")
    );
    assert_eq!(
        term_redirect(&p, &format!("{list}&paged=2"), 1, "category").unwrap(),
        list
    );
    // Page 0 (none given) leaves the location as it is.
    assert_eq!(
        term_redirect(&p, &format!("{list}&paged=2"), 0, "category").unwrap(),
        format!("{list}&paged=2")
    );
}

#[test]
fn term_redirect_fires_redirect_term_location_with_taxonomy() {
    let world = world();
    let list = format!("{ADMIN}edit-tags.php?taxonomy=category");
    term_redirect(&world.ports(), &list, 1, "category").unwrap();
    assert_eq!(
        world.helpers.applied.borrow().last().cloned(),
        Some((
            "redirect_term_location".to_owned(),
            vec![
                HookArg::Value(s(&list)),
                HookArg::Taxonomy("category".to_owned())
            ]
        ))
    );
}

#[test]
fn term_redirect_answers_the_filter() {
    let world = world();
    *world.helpers.respond.borrow_mut() = Some(std::rc::Rc::new(|hook: &str| {
        (hook == "redirect_term_location").then(|| Ok(s("https://example.test/elsewhere")))
    }));
    assert_eq!(
        term_redirect(&world.ports(), "x", 1, "category").unwrap(),
        "https://example.test/elsewhere"
    );
}

#[test]
fn term_redirect_filter_failure_is_the_hooks() {
    let world = world();
    *world.helpers.respond.borrow_mut() = Some(std::rc::Rc::new(|_: &str| {
        Some(Err(ShellFailure::Died {
            message: "Stop".to_owned(),
            status: 403,
        }))
    }));
    let error = term_redirect(&world.ports(), "x", 1, "category").unwrap_err();
    assert_eq!(
        handler(error),
        ("wp_die".to_owned(), "Stop".to_owned(), 403)
    );
}

// The messages.

#[test]
fn message_category_1() {
    let world = world();
    assert_eq!(
        term_message(&world.ports(), "category", 1).as_deref(),
        Some("Category added.")
    );
    assert_eq!(
        term_message(&world.ports(), "post_tag", 6).as_deref(),
        Some("Tags deleted.")
    );
    assert_eq!(world.hooks.filters.borrow()[0], "term_updated_messages");
}

#[test]
fn message_unknown_taxonomy_uses_item() {
    let world = world();
    assert_eq!(
        term_message(&world.ports(), "acme", 1).as_deref(),
        Some("Item added.")
    );
    assert_eq!(term_message(&world.ports(), "acme", 9), None);
}

#[test]
fn message_own_set_missing_index_none() {
    let world = world();
    *world.hooks.respond.borrow_mut() = Some(std::rc::Rc::new(|hook: &str, args: &[Value]| {
        if hook != "term_updated_messages" {
            return None;
        }
        let Some(Value::Map(messages)) = args.first() else {
            return None;
        };
        let mut messages = messages.clone();
        messages.insert("acme".to_owned(), Value::map([("1", s("A"))]));
        Some(Value::Map(messages))
    }));
    assert_eq!(
        term_message(&world.ports(), "acme", 1).as_deref(),
        Some("A")
    );
    assert_eq!(term_message(&world.ports(), "acme", 3), None);
}

#[test]
fn message_filter_failure_none() {
    let world = world();
    *world.hooks.fail.borrow_mut() = Some((
        "term_updated_messages".to_owned(),
        ShellFailure::Thrown {
            detail: "boom".to_owned(),
        },
    ));
    assert_eq!(term_message(&world.ports(), "category", 1), None);
}

// The answer dispatch.

#[test]
fn answer_core_runs_rust_builder() {
    let world = world();
    let mut given = args(5, "category", "edit");
    given.location = format!("{ADMIN}edit-tags.php?taxonomy=category&message=3");
    let reply = answer(&world.ports(), USER, "term", given).unwrap();
    assert_eq!(reply.status, 200);
    assert_eq!(
        reply.body,
        Value::map([
            ("redirect", s("edit-tags.php?taxonomy=category&message=3")),
            ("location", Value::Null),
        ])
    );
    assert_eq!(world.answers.built.borrow()[0].0, "term");
}

#[test]
fn answer_plugin_builder_value_returned() {
    let world = world();
    world
        .answers
        .plugins
        .borrow_mut()
        .push(("acme".to_owned(), Value::map([("ok", Value::Bool(true))])));
    let reply = answer(&world.ports(), USER, "acme", args(5, "category", "add")).unwrap();
    assert_eq!(reply.body, Value::map([("ok", Value::Bool(true))]));
    assert!(world.list_tables.requests.borrow().is_empty());
}

#[test]
fn answer_unknown_screen_falls_back_to_list() {
    let world = world();
    let reply = answer(&world.ports(), USER, "nope", args(5, "category", "inline")).unwrap();
    let built = world.answers.built.borrow();
    assert_eq!(built[0].1, "wp_admin_terms_list_answer");
    assert_eq!(
        keys(&reply.body),
        [
            "id",
            "row",
            "parentRow",
            "parentOptions",
            "pagination",
            "noItems",
            "notice"
        ]
    );
}

#[test]
fn answer_args_order() {
    let world = world();
    let mut given = args(5, "category", "delete");
    given.location = "x".to_owned();
    answer(&world.ports(), USER, "edit-tags", given).unwrap();
    let built = world.answers.built.borrow();
    let sent = &built[0].2;
    assert_eq!(keys(sent), ["id", "taxonomy", "list", "write", "location"]);
    assert_eq!(
        sent,
        &Value::map([
            ("id", Value::Int(5)),
            ("taxonomy", s("category")),
            ("list", Value::map([("orderby", s("name"))])),
            ("write", s("delete")),
            ("location", s("x")),
        ])
    );
}

#[test]
fn plugin_builder_died_maps_status() {
    let world = world();
    *world.answers.fail.borrow_mut() = Some(AdminError::Handler {
        code: "wp_die".to_owned(),
        message: "No".to_owned(),
        status: 403,
    });
    let error = answer(&world.ports(), USER, "acme", args(5, "category", "add")).unwrap_err();
    assert_eq!(handler(error), ("wp_die".to_owned(), "No".to_owned(), 403));
    assert!(world.list_tables.requests.borrow().is_empty());
}

// The `edit-tags` builder.

fn with_parts(world: &World) {
    let mut parts = world.list_tables.parts.borrow_mut();
    for key in ["pagination", "parentOptions", "parentRow", "row"] {
        parts.insert(key.to_owned(), s(key));
    }
}

#[test]
fn list_answer_key_order() {
    let world = world();
    with_parts(&world);
    let body = terms_list_answer(&world.ports(), USER, &args(5, "category", "add")).unwrap();
    assert_eq!(
        body,
        Value::map([
            ("id", Value::Int(5)),
            ("row", s("row")),
            ("parentRow", s("parentRow")),
            ("parentOptions", s("parentOptions")),
            ("pagination", s("pagination")),
            ("noItems", s("No category found.")),
            ("notice", Value::map([("markup", s("Category added."))])),
        ])
    );
    let requests = world.list_tables.requests.borrow();
    assert_eq!(requests.len(), 1);
    let request = &requests[0];
    assert_eq!(request.table, ListTable::Terms);
    assert_eq!(request.screen_id, "edit-category");
    assert_eq!(
        request.query,
        [
            ("taxonomy".to_owned(), "category".to_owned()),
            ("orderby".to_owned(), "name".to_owned())
        ]
    );
    assert_eq!(
        request.parts,
        [
            ListPart::ParentOptions {
                context: "new".to_owned()
            },
            ListPart::Pagination {
                path: "edit-tags.php?taxonomy=category&orderby=name".to_owned()
            },
            ListPart::Row {
                id: 5,
                level: Some(0)
            },
            ListPart::Extra("parentRow".to_owned()),
        ]
    );
}

#[test]
fn list_answer_without_manage_terms_is_id_and_notice() {
    let world = world();
    world.identity.allow(&["edit_categories"]);
    let body = terms_list_answer(&world.ports(), USER, &args(5, "category", "add")).unwrap();
    assert_eq!(
        body,
        Value::map([
            ("id", Value::Int(5)),
            ("notice", Value::map([("markup", s("Category added."))])),
        ])
    );
    assert!(world.list_tables.requests.borrow().is_empty());
    assert_eq!(world.terms.count("get"), 0);

    // An unknown taxonomy: no notice either.
    let body = terms_list_answer(&world.ports(), USER, &args(5, "acme", "add")).unwrap();
    assert_eq!(
        body,
        Value::map([("id", Value::Int(5)), ("notice", Value::Null)])
    );
}

#[test]
fn list_answer_add_notice_kses() {
    let world = world();
    *world.hooks.respond.borrow_mut() = Some(std::rc::Rc::new(|hook: &str, _: &[Value]| {
        (hook == "term_updated_messages").then(|| {
            Value::map([(
                "category",
                Value::List(vec![s(""), s("<script>x</script> <b>Added</b>")]),
            )])
        })
    }));
    let body = terms_list_answer(&world.ports(), USER, &args(5, "category", "add")).unwrap();
    assert_eq!(
        body.get("notice"),
        Some(&Value::map([("markup", s("x <b>Added</b>"))]))
    );

    // Only an add has a notice.
    let filters = world.hooks.filters.borrow().len();
    let body = terms_list_answer(&world.ports(), USER, &args(5, "category", "inline")).unwrap();
    assert_eq!(body.get("notice"), Some(&Value::Null));
    assert_eq!(world.hooks.filters.borrow().len(), filters);
}

#[test]
fn list_answer_row_level_counts_ancestors() {
    let world = world();
    world.terms.ancestors.borrow_mut().insert(5, vec![3, 1]);
    terms_list_answer(&world.ports(), USER, &args(5, "category", "inline")).unwrap();
    let requests = world.list_tables.requests.borrow();
    assert!(requests[0].parts.contains(&ListPart::Row {
        id: 5,
        level: Some(2)
    }));
    assert_eq!(world.terms.count("ancestors"), 1);
}

#[test]
fn list_answer_flat_taxonomy_level_0_no_ancestors_call() {
    let world = world();
    terms_list_answer(&world.ports(), USER, &args(7, "post_tag", "inline")).unwrap();
    let requests = world.list_tables.requests.borrow();
    assert!(requests[0].parts.contains(&ListPart::Row {
        id: 7,
        level: Some(0)
    }));
    assert_eq!(world.terms.count("ancestors"), 0);
}

#[test]
fn list_answer_parent_row_only_for_add_hierarchical() {
    let parent_row = ListPart::Extra("parentRow".to_owned());
    for (id, taxonomy, write, wanted) in [
        (5, "category", "add", true),
        (5, "category", "inline", false),
        (7, "post_tag", "add", false),
    ] {
        let world = world();
        terms_list_answer(&world.ports(), USER, &args(id, taxonomy, write)).unwrap();
        let requests = world.list_tables.requests.borrow();
        assert_eq!(
            requests[0].parts.contains(&parent_row),
            wanted,
            "{taxonomy} {write}"
        );
    }
}

#[test]
fn list_answer_parent_options_needs_edit_terms() {
    let world = world();
    world.identity.allow(&["manage_categories"]);
    terms_list_answer(&world.ports(), USER, &args(5, "category", "inline")).unwrap();
    let requests = world.list_tables.requests.borrow();
    assert!(
        !requests[0]
            .parts
            .iter()
            .any(|part| matches!(part, ListPart::ParentOptions { .. }))
    );
    assert_eq!(
        world.identity.checked(),
        ["manage_categories", "edit_categories"]
    );
}

#[test]
fn list_answer_delete_has_no_row() {
    let world = world();
    with_parts(&world);
    world.list_tables.parts.borrow_mut().remove("row");
    world.list_tables.parts.borrow_mut().remove("parentRow");
    let body = terms_list_answer(&world.ports(), USER, &args(5, "category", "delete")).unwrap();
    assert_eq!(world.terms.count("get"), 0);
    let requests = world.list_tables.requests.borrow();
    assert_eq!(
        requests[0].parts,
        [
            ListPart::ParentOptions {
                context: "new".to_owned()
            },
            ListPart::Pagination {
                path: "edit-tags.php?taxonomy=category&orderby=name".to_owned()
            },
        ]
    );
    assert_eq!(body.get("row"), Some(&Value::Null));
    assert_eq!(body.get("pagination"), Some(&s("pagination")));
}

#[test]
fn list_answer_missing_term_has_no_row() {
    let world = world();
    terms_list_answer(&world.ports(), USER, &args(99, "category", "inline")).unwrap();
    assert_eq!(world.terms.count("get"), 1);
    let requests = world.list_tables.requests.borrow();
    assert!(
        !requests[0]
            .parts
            .iter()
            .any(|part| matches!(part, ListPart::Row { .. }))
    );
}

#[test]
fn list_tables_unbound_nulls_and_unavailable() {
    let world = world();
    world.unbind("list-tables");
    let body = terms_list_answer(&world.ports(), USER, &args(5, "category", "add")).unwrap();
    assert_eq!(
        body,
        Value::map([
            ("id", Value::Int(5)),
            ("row", Value::Null),
            ("parentRow", Value::Null),
            ("parentOptions", Value::Null),
            ("pagination", Value::Null),
            ("noItems", s("No category found.")),
            ("notice", Value::map([("markup", s("Category added."))])),
            ("unavailable", Value::List(vec![s("list-tables")])),
        ])
    );
    // Nothing is read for the parts.
    assert_eq!(world.terms.count("get"), 0);
    assert_eq!(world.terms.count("ancestors"), 0);
}

#[test]
fn list_table_failed_nulls_without_unavailable() {
    let world = world();
    with_parts(&world);
    world.list_tables.fail.set(true);
    let body = terms_list_answer(&world.ports(), USER, &args(5, "category", "inline")).unwrap();
    assert_eq!(
        body,
        Value::map([
            ("id", Value::Int(5)),
            ("row", Value::Null),
            ("parentRow", Value::Null),
            ("parentOptions", Value::Null),
            ("pagination", Value::Null),
            ("noItems", s("No category found.")),
            ("notice", Value::Null),
        ])
    );
}

// The `term` builder.

#[test]
fn edit_answer_uses_edit_link() {
    let world = world();
    let body = term_edit_answer(&world.ports(), &args(5, "category", "edit")).unwrap();
    // get_edit_term_link() adds the taxonomy's first object type, as WordPress does.
    assert_eq!(
        body,
        Value::map([
            (
                "redirect",
                s("term.php?taxonomy=category&tag_ID=5&post_type=post")
            ),
            ("location", Value::Null),
        ])
    );
    assert_eq!(world.terms.count("edit_link"), 1);
}

#[test]
fn edit_answer_location_kept() {
    let world = world();
    let mut given = args(5, "category", "edit");
    given.location = format!("{ADMIN}edit-tags.php?taxonomy=category&message=3");
    let body = term_edit_answer(&world.ports(), &given).unwrap();
    assert_eq!(
        body.get("redirect"),
        Some(&s("edit-tags.php?taxonomy=category&message=3"))
    );
    assert_eq!(world.terms.count("edit_link"), 0);

    // A location wp_validate_redirect() refuses gives the taxonomy's list.
    given.location = "https://evil.example/".to_owned();
    let body = term_edit_answer(&world.ports(), &given).unwrap();
    assert_eq!(
        body.get("redirect"),
        Some(&s("edit-tags.php?taxonomy=category"))
    );
}

#[test]
fn edit_answer_empty_taxonomy_fallback() {
    let world = world();
    let body = term_edit_answer(&world.ports(), &args(0, "", "edit")).unwrap();
    assert_eq!(
        body,
        Value::map([("redirect", s("edit-tags.php")), ("location", Value::Null)])
    );
    // A term without an edit link falls back to the list.
    let body = term_edit_answer(&world.ports(), &args(99, "category", "edit")).unwrap();
    assert_eq!(
        body.get("redirect"),
        Some(&s("edit-tags.php?taxonomy=category"))
    );
}

// The write bracket.

#[test]
fn write_uses_term_prefix() {
    let world = world();
    let answer = write(&world.ports(), &mut || Ok(Value::Int(1)));
    assert_eq!(answer, Ok(Value::Int(1)));
    assert_eq!(*world.write_scope.used.borrow(), ["run:term"]);
}

#[test]
fn write_died_status_kept() {
    for (status, answered) in [(403, 403), (302, 500), (200, 500)] {
        let world = world();
        *world.write_scope.die.borrow_mut() = Some(("<b>No</b>".to_owned(), status));
        let error = write(&world.ports(), &mut || Ok(Value::Int(1))).unwrap_err();
        assert_eq!(
            handler(error),
            ("term_write_died".to_owned(), "No".to_owned(), answered)
        );
    }
}

#[test]
fn write_stops_on_a_failure_before_it() {
    let world = world();
    *world.helpers.failure.borrow_mut() = Some(ShellFailure::Died {
        message: "Before".to_owned(),
        status: 403,
    });
    let error = write(&world.ports(), &mut || Ok(Value::Int(1))).unwrap_err();
    assert_eq!(
        handler(error),
        ("wp_die".to_owned(), "Before".to_owned(), 403)
    );
    assert!(world.write_scope.used.borrow().is_empty());
}

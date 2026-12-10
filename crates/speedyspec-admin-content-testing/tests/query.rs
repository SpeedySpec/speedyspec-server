//! A list's scalar query, a bulk action's ids, and the URLs a bulk action starts from
//! (`_wp_admin_comments_scalar_query()`, `_wp_admin_posts_bulk_sendback()`, `_wp_admin_media_bulk_location()`).

mod support;

use speedyspec_admin_content::{ScalarQuery, absint_ids, media_location, posts_sendback};
use speedyspec_operation_contracts::Value;
use support::fakes::{ADMIN, FakeHelpers, s};

fn query(pairs: &[(&str, &str)]) -> ScalarQuery {
    ScalarQuery(
        pairs
            .iter()
            .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
            .collect(),
    )
}

#[test]
fn the_scalar_query_keeps_scalars_in_order() {
    let list = Value::map([
        ("post_status", s("draft")),
        ("tags", Value::List(vec![s("a")])),
        ("m", Value::Int(202601)),
        ("filter", Value::map([("a", s("b"))])),
        ("all_posts", Value::Bool(true)),
        ("none", Value::Null),
        ("sticky", Value::Bool(false)),
        ("", s("no key")),
        ("author", Value::Float(2.0)),
    ]);
    assert_eq!(
        ScalarQuery::from_list(&list),
        query(&[
            ("post_status", "draft"),
            ("m", "202601"),
            ("all_posts", "1"),
            ("sticky", ""),
            ("author", "2"),
        ])
    );
    assert_eq!(ScalarQuery::from_list(&Value::Null), ScalarQuery::default());
}

#[test]
fn without_drops_the_named_keys() {
    let list = query(&[("paged", "2"), ("s", "x"), ("orderby", "title")]);
    assert_eq!(
        list.without(&["paged"]),
        query(&[("s", "x"), ("orderby", "title")])
    );
}

#[test]
fn bulk_ids_are_absint_without_zeros() {
    let ids = Value::List(vec![
        Value::Int(3),
        s("12abc"),
        Value::Int(-4),
        s("x"),
        Value::Int(0),
        Value::Float(7.9),
    ]);
    assert_eq!(absint_ids(&ids), vec![3, 12, 4, 7]);
    assert_eq!(absint_ids(&Value::Int(5)), vec![5]);
    assert_eq!(absint_ids(&Value::Null), Vec::<u64>::new());
}

#[test]
fn a_post_list_without_a_post_type_starts_at_page_one() {
    let h = FakeHelpers::default();
    assert_eq!(
        posts_sendback(&h, "post", &ScalarQuery::default()),
        format!("{ADMIN}edit.php?paged=1")
    );
}

#[test]
fn a_page_list_names_its_post_type_first() {
    let h = FakeHelpers::default();
    let list = query(&[("post_status", "draft"), ("paged", "3")]);
    assert_eq!(
        posts_sendback(&h, "page", &list),
        format!("{ADMIN}edit.php?post_type=page&post_status=draft&paged=3")
    );
}

#[test]
fn a_post_type_in_the_list_is_the_list_s_own() {
    let h = FakeHelpers::default();
    let list = query(&[("s", "a b"), ("post_type", "other")]);
    assert_eq!(
        posts_sendback(&h, "post", &list),
        format!("{ADMIN}edit.php?post_type=post&s=a%20b&paged=1")
    );
}

#[test]
fn the_message_arguments_are_removed_and_paged_is_at_least_one() {
    let h = FakeHelpers::default();
    let list = query(&[
        ("trashed", "1"),
        ("untrashed", "1"),
        ("deleted", "2"),
        ("locked", "1"),
        ("ids", "4,5"),
        ("skipped", "1"),
        ("updated", "1"),
        ("_wpnonce", "n"),
        ("orderby", "date"),
        ("paged", "-2"),
    ]);
    assert_eq!(
        posts_sendback(&h, "post", &list),
        format!("{ADMIN}edit.php?orderby=date&paged=2")
    );
    let zero = query(&[("paged", "0")]);
    assert_eq!(
        posts_sendback(&h, "post", &zero),
        format!("{ADMIN}edit.php?paged=1")
    );
}

#[test]
fn the_media_location_drops_the_media_transient_args_and_adds_no_page() {
    let h = FakeHelpers::default();
    assert_eq!(
        media_location(&h, &ScalarQuery::default()),
        format!("{ADMIN}upload.php")
    );
    let list = query(&[
        ("attachment-filter", "detached"),
        ("posted", "1"),
        ("attached", "1"),
        ("detach", "1"),
        ("message", "2"),
        ("ids", "3"),
        ("rest_route", "/x"),
        ("paged", "2"),
    ]);
    assert_eq!(
        media_location(&h, &list),
        format!("{ADMIN}upload.php?attachment-filter=detached&paged=2")
    );
}

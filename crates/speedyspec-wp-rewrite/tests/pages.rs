//! `WP_Rewrite::page_uri_index()` over a `PageHierarchy`.

mod support;

use speedyspec_wp_rewrite::PageRow;
use support::fixture;

fn row(id: u64, name: &str, parent: u64) -> PageRow {
    PageRow {
        id,
        name: name.into(),
        parent,
    }
}

fn pair(a: &str, b: &str) -> (String, String) {
    (a.to_string(), b.to_string())
}

#[test]
fn no_pages_gives_two_empty_indexes() {
    let f = fixture("/%postname%/");
    assert_eq!(f.service.page_uri_index().unwrap(), (vec![], vec![]));
    // WordPress gets out quick: no attachment query, no URI lookup.
    assert_eq!(*f.pages.calls.borrow(), vec!["pages", "hierarchy"]);
}

#[test]
fn child_pages_come_before_parents() {
    let f = fixture("/%postname%/");
    *f.pages.pages.borrow_mut() = vec![row(1, "parent", 0), row(2, "child", 1)];
    *f.pages.order.borrow_mut() = vec![1, 2];
    f.pages.uris.borrow_mut().insert(1, "parent".into());
    f.pages.uris.borrow_mut().insert(2, "parent/child".into());
    let (pages, attachments) = f.service.page_uri_index().unwrap();
    assert_eq!(pages, vec![pair("parent/child", "2"), pair("parent", "1")]);
    assert!(attachments.is_empty());
}

#[test]
fn attachments_index_by_their_uri() {
    let f = fixture("/%postname%/");
    *f.pages.pages.borrow_mut() = vec![row(1, "parent", 0), row(2, "child", 1)];
    *f.pages.attachments.borrow_mut() =
        vec![row(10, "photo", 1), row(11, "scan", 1), row(12, "map", 2)];
    *f.pages.order.borrow_mut() = vec![1, 2];
    for (id, uri) in [
        (1, "parent"),
        (2, "parent/child"),
        (10, "parent/photo"),
        (11, "parent/scan"),
        (12, "parent/child/map"),
    ] {
        f.pages.uris.borrow_mut().insert(id, uri.into());
    }
    let (_, attachments) = f.service.page_uri_index().unwrap();
    assert_eq!(
        attachments,
        vec![
            pair("parent/child/map", "12"),
            pair("parent/photo", "10"),
            pair("parent/scan", "11"),
        ]
    );
    // Per page, in WordPress's order: its URI, then its attachments' URIs.
    assert_eq!(
        *f.pages.calls.borrow(),
        vec![
            "pages",
            "hierarchy",
            "page_uri(2)",
            "attachments_of(2)",
            "page_uri(12)",
            "page_uri(1)",
            "attachments_of(1)",
            "page_uri(10)",
            "page_uri(11)",
        ]
    );
}

#[test]
fn a_repeated_uri_keeps_its_first_position_and_takes_the_last_id() {
    let f = fixture("/%postname%/");
    *f.pages.pages.borrow_mut() = vec![row(1, "a", 0), row(2, "b", 0), row(3, "a", 0)];
    *f.pages.order.borrow_mut() = vec![1, 2, 3];
    for (id, uri) in [(1, "x"), (2, "y"), (3, "x")] {
        f.pages.uris.borrow_mut().insert(id, uri.into());
    }
    // Reversed: 3 ("x"), 2 ("y"), 1 ("x" again): PHP's `$page_uris[ $uri ] = $id` keeps x first, now 1.
    let (pages, _) = f.service.page_uri_index().unwrap();
    assert_eq!(pages, vec![pair("x", "1"), pair("y", "2")]);
}

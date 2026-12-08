//! `prepare_notice()`: a settings notice's kind, its plain text, and its markup (kses'd, links into the admin made
//! admin paths).

mod support;

use speedyspec_admin_settings::prepare_notice;
use speedyspec_operation_contracts::Value;
use support::{ADMIN, World, map, s};

#[test]
fn notice_kinds_mapped() {
    let world = World::new();
    let ports = world.ports();
    for (given, kind) in [
        ("updated", "success"),
        ("success", "success"),
        ("error", "error"),
        ("warning", "warning"),
        ("info", "info"),
        ("notice-warning", "error"),
        ("", "error"),
        ("Updated", "error"),
    ] {
        assert_eq!(
            prepare_notice(&ports, "Saved.", given, false),
            map(&[("type", s(kind)), ("message", s("Saved."))]),
            "{given}"
        );
    }
}

#[test]
fn notice_markup_kses_and_admin_paths() {
    let world = World::new();
    let ports = world.ports();

    // Without `markup`, only the text; kses is not asked.
    assert_eq!(
        prepare_notice(&ports, "<strong>Saved.</strong>", "updated", false),
        map(&[("type", s("success")), ("message", s("Saved."))])
    );
    assert!(world.kses_allowed.borrow().is_empty());

    // No tag survives: no markup.
    assert_eq!(
        prepare_notice(&ports, "Plain <span>text</span>", "error", true),
        map(&[("type", s("error")), ("message", s("Plain text"))])
    );
    assert_eq!(
        world.kses_allowed.borrow()[0],
        [
            ("a".to_owned(), vec!["href".to_owned()]),
            ("code".to_owned(), vec![]),
            ("strong".to_owned(), vec![]),
            ("em".to_owned(), vec![]),
        ]
    );

    let message = format!(
        "See <a href=\"{ADMIN}options-general.php?page=acme&amp;tab=2\" class=\"x\">the page</a>, \
         <a href=\"{ADMIN}\">the dashboard</a>, <a href=\"https://elsewhere.test/\">another site</a> \
         and <em>this</em> <script>alert(1)</script>"
    );
    assert_eq!(
        prepare_notice(&ports, &message, "warning", true),
        map(&[
            ("type", s("warning")),
            (
                "message",
                s("See the page, the dashboard, another site and this alert(1)")
            ),
            (
                "markup",
                s(
                    "See <a href=\"options-general.php?page=acme&#038;tab=2\">the page</a>, \
                     <a href=\"index.php\">the dashboard</a>, <a href=\"https://elsewhere.test/\">another site</a> \
                     and <em>this</em> alert(1)"
                )
            ),
        ])
    );
}

#[test]
fn single_quoted_and_unquoted_admin_links() {
    let world = World::new();
    let ports = world.ports();
    let message = format!(
        "<a href='{ADMIN}users.php'>Users</a> <a href={ADMIN}tools.php>Tools</a> <a>none</a>"
    );
    let notice = prepare_notice(&ports, &message, "info", true);
    assert_eq!(
        notice.get("markup"),
        Some(&Value::from(
            "<a href=\"users.php\">Users</a> <a href=\"tools.php\">Tools</a> <a>none</a>"
        ))
    );
}

//! The redirect algorithms, as WordPress's detached admin has them (`wp_admin_redirect_target()`,
//! `_wp_admin_safe_admin_path()`, `_wp_admin_remove_dot_segments()`, `_wp_admin_redirect_url()`): every case of the
//! reference's tests, plus cases whose expected values were taken from the reference functions run in PHP.

use speedyspec_admin::{
    RedirectHelpers, absolute_redirect_url, redirect_target, remove_dot_segments, safe_admin_path,
};
use speedyspec_admin_contracts::RedirectTarget;

const ADMIN: &str = "https://site.example/wp-admin/";
const HOME: &str = "https://site.example/";

/// `admin_url()` is [`ADMIN`]; `wp_validate_redirect( $url, '' )` allows only the listed hosts.
struct FakeHelpers {
    hosts: Vec<&'static str>,
}

impl FakeHelpers {
    fn site() -> Self {
        FakeHelpers {
            hosts: vec!["site.example"],
        }
    }
}

/// The host of an `http(s)://` URL, for the fake.
fn host(url: &str) -> Option<&str> {
    let rest = url
        .split_once("://")
        .map(|(_, r)| r)
        .filter(|_| url.to_ascii_lowercase().starts_with("http"))?;
    let authority = &rest[..rest.find(['/', '?', '#']).unwrap_or(rest.len())];
    let authority = authority.rsplit_once('@').map_or(authority, |(_, h)| h);
    Some(authority.split(':').next().unwrap_or(""))
}

impl RedirectHelpers for FakeHelpers {
    fn admin_url(&self) -> String {
        ADMIN.to_owned()
    }

    fn validate_redirect(&self, url: &str) -> String {
        match host(url) {
            Some(h) if self.hosts.contains(&h) => url.to_owned(),
            _ => String::new(),
        }
    }
}

fn redirect(path: &str) -> RedirectTarget {
    RedirectTarget {
        redirect: Some(path.to_owned()),
        location: None,
    }
}

fn location(url: &str) -> RedirectTarget {
    RedirectTarget {
        redirect: None,
        location: Some(url.to_owned()),
    }
}

fn admin(path: &str) -> String {
    format!("{ADMIN}{path}")
}

#[test]
fn safe_admin_path_keeps_admin_paths() {
    // test_safe_admin_path, test_safe_admin_path_percent_encoded_dot_segments and the brief's cases.
    let cases = [
        (
            "edit-comments.php?p=3#comment-4",
            "edit-comments.php?p=3#comment-4",
        ),
        ("", ""),
        ("network/./x/../sites.php", "network/sites.php"),
        ("?page=acme", "?page=acme"),
        ("network/%2e%2e/sites.php", "sites.php"),
        ("network/%2e/sites.php", "network/sites.php"),
        ("network/%2E/x/.%2E/sites.php", "network/sites.php"),
        ("network/x/%2e%2e", "network/"),
        ("a%2e.php", "a%2e.php"),
        ("%2e%2e%2e/x.php", "%2e%2e%2e/x.php"),
        ("edit.php?x=%2e%2e/", "edit.php?x=%2e%2e/"),
        ("edit-comments.php?p=3", "edit-comments.php?p=3"),
    ];
    for (path, want) in cases {
        assert_eq!(safe_admin_path(path).as_deref(), Some(want), "{path:?}");
    }
}

#[test]
fn safe_admin_path_refuses_paths_out_of_the_admin() {
    let cases = [
        "//evil.example",
        "///evil.example",
        "/edit.php",
        "/\\evil.example",
        "\\evil.example",
        "a\\b.php",
        "https:evil.example",
        "https://evil.example/",
        "javascript:alert(1)",
        "../wp-login.php",
        "a/../../wp-login.php",
        "edit.php\n",
        "a//b.php",
        "a//b",
        "%2e%2e/x",
        "%2e%2e/wp-login.php",
        "%2E%2E/wp-login.php",
        ".%2e/wp-login.php",
        "%2e./wp-login.php",
        ".%2E/wp-login.php",
        "a/%2e%2e/%2e%2e/wp-login.php",
        "a/%2E%2e/../wp-login.php",
        "%2e%2e",
        "edit.php?x=\x7f",
        "edit.php#\x00",
    ];
    for path in cases {
        assert_eq!(safe_admin_path(path), None, "{path:?}");
    }
}

#[test]
fn remove_dot_segments_as_the_reference() {
    let cases: [(&str, bool, Option<&str>); 20] = [
        ("", true, Some("")),
        ("", false, Some("")),
        ("/", false, Some("/")),
        ("a/b/../c", true, Some("a/c")),
        ("a/./b", true, Some("a/b")),
        ("../a", true, None),
        ("../a", false, Some("a")),
        ("/../a", false, Some("/a")),
        ("/a/b/..", false, Some("/a/")),
        ("a/b/.", true, Some("a/b/")),
        ("a/%2E%2e/b", true, Some("b")),
        ("/wp-admin/../wp-login.php", false, Some("/wp-login.php")),
        ("/wp-admin/../../../x", false, Some("/x")),
        ("/a//b/../c", false, Some("/a//c")),
        ("..", true, None),
        ("..", false, Some("")),
        ("/..", false, Some("/")),
        ("a/..", true, Some("")),
        ("%2e", true, Some("")),
        ("a/%2e%2e%2e", true, Some("a/%2e%2e%2e")),
    ];
    for (path, strict, want) in cases {
        assert_eq!(
            remove_dot_segments(path, strict).as_deref(),
            want,
            "{path:?} strict={strict}"
        );
    }
}

#[test]
fn absolute_redirect_url_as_the_reference() {
    let cases: &[(&str, Option<&str>)] = &[
        ("", None),
        ("   ", None),
        (" edit.php ", Some("https://site.example/wp-admin/edit.php")),
        (
            "edit.php?x=1",
            Some("https://site.example/wp-admin/edit.php?x=1"),
        ),
        (
            "./comment.php?c=4",
            Some("https://site.example/wp-admin/comment.php?c=4"),
        ),
        (
            "../../wp-login.php",
            Some("https://site.example/wp-login.php"),
        ),
        ("/x/../y", Some("https://site.example/y")),
        ("//evil.example", Some("https://evil.example")),
        ("///evil.example/", None),
        ("/\\evil.example", None),
        ("\\\\evil.example", None),
        ("https:evil.example", None),
        ("javascript:alert(1)", None),
        ("edit.php\x01", None),
        ("a\x7f", None),
        ("HTTP://Site.Example/a/../b", Some("HTTP://Site.Example/b")),
        ("https://evil.example/", Some("https://evil.example/")),
        ("ftp://site.example/", None),
        (
            "https://user@site.example/x",
            Some("https://user@site.example/x"),
        ),
        ("https://@/x", None),
        (
            "https://site.example:8080/a/./b",
            Some("https://site.example:8080/a/b"),
        ),
        ("https://site.example:99999/", None),
        ("https://site.example:/x", Some("https://site.example:/x")),
        ("https://:80/", None),
        ("https://[::1]/a/../b", Some("https://[::1]/b")),
        (
            "https://site.example?q=../a",
            Some("https://site.example?q=../a"),
        ),
        (
            "https://site.example#../a",
            Some("https://site.example#../a"),
        ),
        (
            "https://site.example/a/..?q=/../#/..",
            Some("https://site.example/?q=/../#/.."),
        ),
    ];
    for (url, want) in cases {
        assert_eq!(
            absolute_redirect_url(url, ADMIN).as_deref(),
            *want,
            "{url:?}"
        );
    }
}

#[test]
fn absolute_redirect_url_takes_the_base_port() {
    let cases = [
        (
            "/x",
            "http://site.example:8080/wp-admin/",
            "http://site.example:8080/x",
        ),
        ("//h/y", "http://site.example:8080/wp-admin/", "http://h/y"),
        (
            "z",
            "http://site.example:8080/wp-admin/",
            "http://site.example:8080/wp-admin/z",
        ),
        (
            "/x",
            "http://site.example:0/wp-admin/",
            "http://site.example/x",
        ),
        (
            "/x",
            "https://site.example:08080/wp-admin/",
            "https://site.example:8080/x",
        ),
        (
            "z",
            "https://site.example:08080/wp-admin/",
            "https://site.example:08080/wp-admin/z",
        ),
    ];
    for (url, base, want) in cases {
        assert_eq!(
            absolute_redirect_url(url, base).as_deref(),
            Some(want),
            "{url:?} @ {base:?}"
        );
    }
}

#[test]
fn redirect_target_inside_and_outside_admin() {
    // test_redirect_target_inside_and_outside_admin.
    let fallback = admin("edit-comments.php");
    let helpers = FakeHelpers::site();
    let cases = [
        (
            admin("edit-comments.php?p=3&comment_status=all#comment-4"),
            redirect("edit-comments.php?p=3&comment_status=all#comment-4"),
        ),
        (admin(""), redirect("")),
        (
            "comment.php?action=editcomment&c=4".to_owned(),
            redirect("comment.php?action=editcomment&c=4"),
        ),
        (
            "http://site.example/wp-admin/edit.php".to_owned(),
            redirect("edit.php"),
        ),
        (
            "HTTPS://site.example/wp-admin/edit.php".to_owned(),
            redirect("edit.php"),
        ),
        (
            format!("{HOME}?p=3#comment-4"),
            location(&format!("{HOME}?p=3#comment-4")),
        ),
        (
            "https://evil.example.org/wp-admin/".to_owned(),
            redirect("edit-comments.php"),
        ),
    ];
    for (url, want) in cases {
        assert_eq!(redirect_target(&url, &fallback, &helpers), want, "{url:?}");
    }

    let trusted = FakeHelpers {
        hosts: vec!["site.example", "trusted.example.org"],
    };
    assert_eq!(
        redirect_target("https://trusted.example.org/x?y=1", &fallback, &trusted),
        location("https://trusted.example.org/x?y=1")
    );
}

#[test]
fn redirect_target_is_safe() {
    // data_redirect_target_is_safe.
    let fallback = admin("edit-comments.php");
    let helpers = FakeHelpers::site();
    let to_fallback = redirect("edit-comments.php");
    let cases = [
        (admin("/evil.example/"), location(&admin("/evil.example/"))),
        ("//evil.example".to_owned(), to_fallback.clone()),
        ("///evil.example/".to_owned(), to_fallback.clone()),
        ("/\\evil.example".to_owned(), to_fallback.clone()),
        ("\\\\evil.example".to_owned(), to_fallback.clone()),
        ("https:evil.example".to_owned(), to_fallback.clone()),
        ("javascript:alert(1)".to_owned(), to_fallback.clone()),
        (
            "../../wp-login.php".to_owned(),
            location(&format!("{HOME}wp-login.php")),
        ),
        (
            admin("network/../edit.php?x=../y#a/../b"),
            redirect("edit.php?x=../y#a/../b"),
        ),
        ("./comment.php?c=4".to_owned(), redirect("comment.php?c=4")),
        (
            "edit-comments.php?p=3#comment-4".to_owned(),
            redirect("edit-comments.php?p=3#comment-4"),
        ),
    ];
    for (url, want) in cases {
        let got = redirect_target(&url, &fallback, &helpers);
        assert_eq!(got, want, "{url:?}");
        if let Some(path) = &got.redirect {
            assert!(
                safe_admin_path(path).is_some(),
                "a redirect is always a safe admin path: {path:?}"
            );
        }
        if let Some(to) = &got.location {
            assert_eq!(
                host(to),
                Some("site.example"),
                "a location stays on the site"
            );
        }
    }
}

#[test]
fn redirect_target_brief_cases() {
    // Expected values from the reference function run in PHP with these helpers.
    let fallback = admin("edit-comments.php");
    let helpers = FakeHelpers::site();
    let cases = [
        ("edit.php?x=1", fallback.as_str(), redirect("edit.php?x=1")),
        ("https://evil.example/", "", redirect("")),
        (
            "//evil.example",
            fallback.as_str(),
            redirect("edit-comments.php"),
        ),
        ("/\\evil", fallback.as_str(), redirect("edit-comments.php")),
        (
            "http://site.example/wp-admin/../wp-login.php",
            fallback.as_str(),
            location("http://site.example/wp-login.php"),
        ),
        (
            "https://evil.example/",
            "https://evil.example/x",
            redirect(""),
        ),
        ("", "", redirect("")),
    ];
    for (url, fallback, want) in cases {
        assert_eq!(
            redirect_target(url, fallback, &helpers),
            want,
            "{url:?} | {fallback:?}"
        );
    }
}

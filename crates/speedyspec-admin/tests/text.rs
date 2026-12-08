//! The text helpers of the detached admin's routes (`_wp_admin_inline_markup()`, `_wp_admin_list_table_text()`,
//! `_wp_admin_rest_referer()`, `_wp_admin_rest_text_error()`), over fake WordPress helpers, with the reference's own
//! examples.

use speedyspec_admin::text::{
    TextHelpers, WRITE_FAILED_MESSAGE, inline_markup, list_table_text, rest_referer,
    rest_text_error, urlencode, write_failed,
};
use speedyspec_admin_contracts::AdminError;

const ADMIN: &str = "https://site.example/wp-admin/";
const FALLBACK: &str = "https://site.example/wp-admin/users.php";

/// `wp_kses()` keeping only the inline subset, a tag stripper, a small entity decoder, `admin_url()` under
/// [`ADMIN`] and `wp_validate_redirect()` allowing only `site.example`.
struct Fake;

/// Removes every tag of `html` (and, for `script`/`style`, its content too, as `wp_strip_all_tags()`).
fn strip(html: &str, keep: &[&str]) -> String {
    let mut out = String::new();
    let mut rest = html;
    while let Some(open) = rest.find('<') {
        out.push_str(&rest[..open]);
        let Some(close) = rest[open..].find('>') else {
            rest = "";
            break;
        };
        let tag = &rest[open + 1..open + close];
        let name: String = tag
            .trim_start_matches('/')
            .chars()
            .take_while(char::is_ascii_alphanumeric)
            .collect();
        rest = &rest[open + close + 1..];
        if keep.contains(&name.as_str()) {
            out.push('<');
            out.push_str(tag);
            out.push('>');
        } else if (name == "script" || name == "style") && !tag.starts_with('/') {
            let end = format!("</{name}>");
            rest = rest.find(&end).map_or("", |at| &rest[at + end.len()..]);
        }
    }
    out.push_str(rest);
    out
}

impl TextHelpers for Fake {
    fn kses_inline(&self, html: &str) -> String {
        strip(html, &["a", "code", "strong", "em"])
    }

    fn strip_all_tags(&self, s: &str) -> String {
        strip(s, &[]).trim().to_owned()
    }

    fn entity_decode(&self, s: &str) -> String {
        s.replace("&lt;", "<")
            .replace("&gt;", ">")
            .replace("&quot;", "\"")
            .replace("&amp;", "&")
    }

    fn admin_url(&self, path: &str) -> String {
        format!("{ADMIN}{}", path.trim_start_matches('/'))
    }

    fn validate_redirect(&self, url: &str, fallback: &str) -> String {
        let host = url
            .split_once("://")
            .map(|(_, rest)| &rest[..rest.find(['/', '?', '#']).unwrap_or(rest.len())]);
        if host == Some("site.example") {
            url.to_owned()
        } else {
            fallback.to_owned()
        }
    }
}

#[test]
fn inline_markup_keeps_the_inline_subset() {
    assert_eq!(
        inline_markup(&Fake, Some("<strong>Error:</strong> <script>x</script>a")),
        "<strong>Error:</strong> a"
    );
    assert_eq!(inline_markup(&Fake, None), "");
}

#[test]
fn list_table_text_strips_then_decodes() {
    assert_eq!(
        list_table_text(&Fake, "<b>Tom &amp; Jerry</b>"),
        "Tom & Jerry"
    );
    // Decoded after stripping: an escaped tag stays as text.
    assert_eq!(list_table_text(&Fake, "&lt;i&gt;"), "<i>");
}

#[test]
fn rest_referer_makes_a_site_path_a_site_url() {
    assert_eq!(
        rest_referer(&Fake, "/wp-admin/users.php?x=1", FALLBACK),
        "https://site.example/wp-admin/users.php?x=1"
    );
}

#[test]
fn rest_referer_makes_an_admin_path_an_admin_url() {
    assert_eq!(
        rest_referer(&Fake, "users.php", FALLBACK),
        Fake.admin_url("users.php")
    );
}

#[test]
fn rest_referer_refuses_another_host_and_nothing() {
    assert_eq!(rest_referer(&Fake, "//evil.example/", FALLBACK), FALLBACK);
    assert_eq!(
        rest_referer(&Fake, "https://evil.example/x", FALLBACK),
        FALLBACK
    );
    assert_eq!(rest_referer(&Fake, "", FALLBACK), FALLBACK);
}

#[test]
fn rest_referer_keeps_an_allowed_url() {
    assert_eq!(
        rest_referer(&Fake, "https://site.example/wp-admin/edit.php", FALLBACK),
        "https://site.example/wp-admin/edit.php"
    );
}

#[test]
fn rest_text_error_is_text_with_400_by_default() {
    assert_eq!(
        rest_text_error(&Fake, "c", "<b>m</b>", None),
        AdminError::Handler {
            code: "c".into(),
            message: "m".into(),
            status: 400,
        }
    );
    assert_eq!(
        rest_text_error(&Fake, "c", "m &amp; n", Some(404)),
        AdminError::Handler {
            code: "c".into(),
            message: "m & n".into(),
            status: 404,
        }
    );
}

#[test]
fn text_helpers_are_object_safe() {
    let helpers: &dyn TextHelpers = &Fake;
    assert_eq!(helpers.strip_all_tags("<p>x</p>"), "x");
}

#[test]
fn write_failed_is_500_with_the_prefix() {
    assert_eq!(
        write_failed("user", WRITE_FAILED_MESSAGE),
        AdminError::Handler {
            code: "user_write_failed".into(),
            message: "An error has occurred. Please reload the page and try again.".into(),
            status: 500,
        }
    );
    assert_eq!(
        write_failed("privacy", "Translated."),
        AdminError::Handler {
            code: "privacy_write_failed".into(),
            message: "Translated.".into(),
            status: 500,
        }
    );
}

#[test]
fn urlencode_as_php() {
    // PHP: urlencode( 'aZ09-_.~ +/:?&=%é' ).
    assert_eq!(
        urlencode("aZ09-_.~ +/:?&=%\u{e9}"),
        "aZ09-_.%7E+%2B%2F%3A%3F%26%3D%25%C3%A9"
    );
    assert_eq!(urlencode(""), "");
    assert_eq!(urlencode("https://site.test"), "https%3A%2F%2Fsite.test");
}

#[test]
fn sprintf_as_php() {
    use speedyspec_admin::text::sprintf;
    assert_eq!(sprintf("at index %s.", &["acme"]), "at index acme.");
    assert_eq!(sprintf("at index %d.", &["2"]), "at index 2.");
    assert_eq!(
        sprintf("from %1$s eraser (index %2$d), 100%%", &["Acme", "1"]),
        "from Acme eraser (index 1), 100%"
    );
}

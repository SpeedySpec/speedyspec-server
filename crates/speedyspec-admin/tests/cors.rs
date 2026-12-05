//! The admin origin allow list and its CORS answers: only an allowed origin gets CORS headers, its own, never `*`.

use speedyspec_admin::cors::{ADMIN_ORIGINS_ENV, CorsPolicy, exact_origins};
use speedyspec_admin_contracts::AdminError;

fn env(list: &str) -> Vec<(String, String)> {
    vec![(ADMIN_ORIGINS_ENV.to_owned(), list.to_owned())]
}

fn policy(list: &str) -> CorsPolicy {
    CorsPolicy::from_env(&env(list)).expect("a valid allow list")
}

fn header<'a>(headers: &'a [(String, String)], name: &str) -> Option<&'a str> {
    headers
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case(name))
        .map(|(_, v)| v.as_str())
}

#[test]
fn from_env_unset_allows_nothing() {
    for policy in [
        CorsPolicy::from_env(&[]).unwrap(),
        policy(""),
        policy(" , "),
    ] {
        assert!(!policy.origins.allows("https://admin.example.com"));
        assert_eq!(
            policy.response_headers(Some("https://admin.example.com")),
            vec![("Vary".to_owned(), "Origin".to_owned())]
        );
    }
}

#[test]
fn from_env_bad_pattern_invalid_origin() {
    for bad in [
        "*",
        "https://*",
        "admin.example.com",
        "https://admin.example.com/path",
        "https://a*.example.com",
        "https://admin.example.com, ftp://x.example",
    ] {
        assert!(
            matches!(
                CorsPolicy::from_env(&env(bad)),
                Err(AdminError::InvalidOrigin(_))
            ),
            "{bad}"
        );
        assert!(
            matches!(exact_origins(&env(bad)), Err(AdminError::InvalidOrigin(_))),
            "{bad}"
        );
    }
}

#[test]
fn response_headers_for_allowed() {
    let policy = policy("https://admin.example.com, https://*.sites.example:8443");
    let headers = policy.response_headers(Some("https://admin.example.com"));
    assert_eq!(
        headers,
        vec![
            (
                "Access-Control-Allow-Origin".to_owned(),
                "https://admin.example.com".to_owned()
            ),
            (
                "Access-Control-Allow-Credentials".to_owned(),
                "true".to_owned()
            ),
            ("Vary".to_owned(), "Origin".to_owned()),
            (
                "Access-Control-Expose-Headers".to_owned(),
                "X-WP-Total, X-WP-TotalPages, Link, ETag, X-SS-Admin-Unavailable".to_owned()
            ),
        ]
    );
    let sub = policy.response_headers(Some("https://blog.sites.example:8443"));
    assert_eq!(
        header(&sub, "Access-Control-Allow-Origin"),
        Some("https://blog.sites.example:8443")
    );
}

#[test]
fn response_headers_none_for_others() {
    let policy = policy("https://admin.example.com, https://*.sites.example");
    for origin in [
        None,
        Some(""),
        Some("*"),
        Some("null"),
        Some("https://evil.example"),
        Some("http://admin.example.com"),
        Some("https://admin.example.com.evil.example"),
        Some("https://a.b.sites.example"),
        Some("https://sites.example"),
        Some("https://admin.example.com/"),
        Some("https://admin.example.com\r\nX-Evil: 1"),
    ] {
        assert_eq!(
            policy.response_headers(origin),
            vec![("Vary".to_owned(), "Origin".to_owned())],
            "{origin:?}"
        );
    }
}

#[test]
fn preflight_headers_for_allowed() {
    let policy = policy("https://admin.example.com");
    let (status, headers) = policy
        .preflight(
            Some("https://admin.example.com"),
            "PATCH",
            "content-type, x-wp-nonce",
        )
        .expect("a preflight answer");
    assert_eq!(status, 204);
    assert_eq!(
        header(&headers, "Access-Control-Allow-Origin"),
        Some("https://admin.example.com")
    );
    assert_eq!(
        header(&headers, "Access-Control-Allow-Credentials"),
        Some("true")
    );
    assert_eq!(header(&headers, "Vary"), Some("Origin"));
    assert_eq!(
        header(&headers, "Access-Control-Allow-Methods"),
        Some("GET, POST, PUT, PATCH, DELETE")
    );
    assert_eq!(
        header(&headers, "Access-Control-Allow-Headers"),
        Some("Authorization, Content-Type, X-WP-Nonce, X-SS-Admin-Base, If-None-Match")
    );
    assert_eq!(header(&headers, "Access-Control-Max-Age"), Some("600"));
}

#[test]
fn preflight_disallowed_gets_nothing() {
    let policy = policy("https://admin.example.com");
    for (origin, method) in [
        (Some("https://evil.example"), "GET"),
        (None, "GET"),
        (Some("*"), "GET"),
        (Some("https://admin.example.com"), "TRACE"),
    ] {
        assert_eq!(
            policy.preflight(origin, method, ""),
            Some((204, vec![("Vary".to_owned(), "Origin".to_owned())])),
            "{origin:?} {method}"
        );
    }
}

#[test]
fn preflight_without_a_requested_method_is_not_one() {
    let policy = policy("https://admin.example.com");
    assert_eq!(
        policy.preflight(Some("https://admin.example.com"), "", ""),
        None
    );
}

#[test]
fn never_star() {
    let policy = policy("https://admin.example.com, https://*.sites.example");
    for origin in ["https://admin.example.com", "https://x.sites.example", "*"] {
        let mut all = policy.response_headers(Some(origin));
        if let Some((_, headers)) = policy.preflight(Some(origin), "GET", "") {
            all.extend(headers);
        }
        assert!(all.iter().all(|(_, v)| v != "*"), "{origin}: {all:?}");
    }
}

#[test]
fn exact_origins_lists_exact_patterns_normalised() {
    let list = exact_origins(&env(
        "HTTPS://Admin.Example.com:443 https://*.sites.example,http://localhost:5173",
    ))
    .unwrap();
    assert_eq!(
        list,
        vec![
            "https://admin.example.com".to_owned(),
            "http://localhost:5173".to_owned()
        ]
    );
    assert!(exact_origins(&[]).unwrap().is_empty());
}

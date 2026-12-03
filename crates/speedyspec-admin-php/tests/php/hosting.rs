//! Hosted anywhere: the request's `X-SS-Admin-Base` behind `admin_url()`, `network_admin_url()` and
//! `user_admin_url()` (only on an allowed origin, and only for that request), and the allow list on
//! `allowed_http_origins`. The area's allow list is [`ORIGINS`].

use speedyspec_admin_php::{AdminArea, AdminHosting, request_admin_origin};
use speedyspec_php::Php;

use super::{admin_root, check, reset};

/// The allow list the test area is given.
pub const ORIGINS: &str = "https://admin.example.com, https://*.sites.example";

/// The test area's hosting: [`ORIGINS`], honouring the admin base (as the admin API app does) when `admin_base`.
pub fn hosting(admin_base: bool) -> AdminHosting {
    let env = [(
        speedyspec_admin::cors::ADMIN_ORIGINS_ENV.to_owned(),
        ORIGINS.to_owned(),
    )];
    let hosting = AdminHosting::from_env(&env).expect("a valid allow list");
    if admin_base {
        hosting.with_admin_base()
    } else {
        hosting
    }
}

/// WordPress's URL functions as they apply their filters, then what they give.
const PROBE: &str = r#"<?php
function admin_url( $path = '' ) { return apply_filters( 'admin_url', 'https://site.example/wp-admin/' . ltrim( $path, '/' ), $path, null, 'admin' ); }
function network_admin_url( $path = '' ) { return apply_filters( 'network_admin_url', 'https://site.example/wp-admin/network/' . ltrim( $path, '/' ), $path, 'admin' ); }
function user_admin_url( $path = '' ) { return apply_filters( 'user_admin_url', 'https://site.example/wp-admin/user/' . ltrim( $path, '/' ), $path, 'admin' ); }
function get_allowed_http_origins() { return apply_filters( 'allowed_http_origins', [ 'http://site.example', 'https://site.example' ] ); }
echo json_encode( [
    'admin'   => admin_url( 'options.php?page=acme' ),
    'ajax'    => admin_url( 'admin-ajax.php' ),
    'post'    => admin_url( '/admin-post.php?action=x' ),
    'hosts'   => apply_filters( 'allowed_redirect_hosts', [ 'site.example' ], 'site.example' ),
    'network' => network_admin_url( 'sites.php' ),
    'user'    => user_admin_url( 'profile.php' ),
    'origins' => get_allowed_http_origins(),
] );
"#;

const SITE_ADMIN: &str = "https://site.example/wp-admin/options.php?page=acme";

/// A web request's answer, collected.
#[derive(Default)]
struct Collected {
    body: Vec<u8>,
    params: Vec<(String, String)>,
}

impl speedyspec_php::WebRequest for Collected {
    fn params(&self) -> &[(String, String)] {
        &self.params
    }
    fn read_body(&mut self, _buf: &mut [u8]) -> usize {
        0
    }
    fn send_headers(&mut self, _status: u16, _headers: &[String]) -> bool {
        true
    }
    fn write(&mut self, data: &[u8]) -> bool {
        self.body.extend_from_slice(data);
        true
    }
}

/// Serves [`PROBE`] as a web request with `headers` (`$_SERVER` names), then opens a fresh request for the next case.
fn probe(php: &Php, headers: &[(&str, &str)]) -> Result<serde_json::Value, String> {
    let script = admin_root().join("hosting-probe.php");
    std::fs::write(&script, PROBE).map_err(|e| e.to_string())?;
    let mut request = Collected {
        params: [
            ("REQUEST_METHOD", "GET"),
            ("REQUEST_URI", "/wp-json/ss-admin-api/v1/menu"),
            ("SCRIPT_FILENAME", script.to_str().unwrap_or_default()),
        ]
        .iter()
        .chain(headers)
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect(),
        ..Collected::default()
    };
    let served = php.serve(&mut request, &script);
    let body = String::from_utf8_lossy(&request.body).into_owned();
    reset(php)?;
    served.result.map_err(|e| format!("{e}: {body}"))?;
    serde_json::from_str(&body).map_err(|e| format!("{e}: {body}"))
}

fn base(value: &str) -> [(&'static str, &str); 1] {
    [("HTTP_X_SS_ADMIN_BASE", value)]
}

pub fn admin_url_uses_base(php: &Php, _: &AdminArea) -> Result<(), String> {
    let got = probe(php, &base("https://admin.example.com/app/"))?;
    check(
        got["admin"] == "https://admin.example.com/app/options.php?page=acme"
            && got["user"] == "https://admin.example.com/app/user/profile.php",
        || format!("{got}"),
    )?;
    // No trailing slash, upper case: the base is the normalised origin and the path as sent.
    let got = probe(php, &base("HTTPS://Admin.Example.com:443/app"))?;
    check(
        got["admin"] == "https://admin.example.com/app/options.php?page=acme",
        || format!("{got}"),
    )
}

pub fn admin_url_ignores_disallowed_base(php: &Php, _: &AdminArea) -> Result<(), String> {
    for bad in [
        "https://evil.example/",
        "https://admin.example.com.evil.example/",
        "http://admin.example.com/",
        "https://user@admin.example.com/",
        "https://admin.example.com@evil.example/",
        "https://admin.example.com/?next=/",
        "https://admin.example.com/#top",
        "javascript:alert(1)",
        "ftp://admin.example.com/",
        "/wp-admin/",
        "//admin.example.com/",
        "https://admin.example.com//evil.example/",
        "https://admin.example.com/../x/",
        "https://admin.example.com/a\"onmouseover=\"x/",
        "https://admin.example.com/a<b/",
        "https://admin.example.com\\@evil.example/",
        "https://admin.example.com/a b/",
        "https://a.b.sites.example/",
        "",
    ] {
        let got = probe(php, &base(bad))?;
        check(
            got["admin"] == SITE_ADMIN
                && got["network"] == "https://site.example/wp-admin/network/sites.php",
            || format!("{bad:?}: {got}"),
        )?;
    }
    Ok(())
}

pub fn network_admin_url_uses_base(php: &Php, _: &AdminArea) -> Result<(), String> {
    let got = probe(php, &base("https://blog.sites.example/"))?;
    check(
        got["network"] == "https://blog.sites.example/network/sites.php"
            && got["admin"] == "https://blog.sites.example/options.php?page=acme",
        || format!("{got}"),
    )
}

pub fn base_cleared_next_request(php: &Php, _: &AdminArea) -> Result<(), String> {
    probe(php, &base("https://admin.example.com/"))?;
    check(request_admin_origin().is_none(), || {
        "the admin origin outlived its request".to_owned()
    })?;
    let got = probe(php, &[])?;
    check(got["admin"] == SITE_ADMIN, || format!("{got}"))
}

pub fn allowed_http_origins_has_list(php: &Php, _: &AdminArea) -> Result<(), String> {
    let got = probe(php, &[])?;
    check(
        got["origins"]
            == serde_json::json!([
                "http://site.example",
                "https://site.example",
                "https://admin.example.com"
            ]),
        || format!("{got}"),
    )?;
    // A subdomain pattern adds the request's own origin when it matches.
    let got = probe(php, &[("HTTP_ORIGIN", "https://blog.sites.example")])?;
    check(
        got["origins"]
            == serde_json::json!([
                "http://site.example",
                "https://site.example",
                "https://admin.example.com",
                "https://blog.sites.example"
            ]),
        || format!("{got}"),
    )?;
    let got = probe(php, &[("HTTP_ORIGIN", "https://evil.example")])?;
    check(got["origins"].as_array().map(Vec::len) == Some(3), || {
        format!("{got}")
    })
}

pub fn admin_base_only_in_the_admin_api(php: &Php, admin: &AdminArea) -> Result<(), String> {
    admin.set_hosting(hosting(false));
    let got = probe(php, &base("https://admin.example.com/"));
    admin.set_hosting(hosting(true));
    let got = got?;
    check(
        got["admin"] == SITE_ADMIN && got["origins"].as_array().map(Vec::len) == Some(3),
        || format!("{got}"),
    )
}

pub fn site_endpoints_stay_on_the_site(php: &Php, _: &AdminArea) -> Result<(), String> {
    let got = probe(php, &base("https://admin.example.com/app/"))?;
    check(
        got["ajax"] == "https://site.example/wp-admin/admin-ajax.php"
            && got["post"] == "https://site.example/wp-admin/admin-post.php?action=x"
            && got["admin"] == "https://admin.example.com/app/options.php?page=acme",
        || format!("{got}"),
    )
}

pub fn allowed_redirect_hosts_has_list(php: &Php, _: &AdminArea) -> Result<(), String> {
    let got = probe(php, &[])?;
    check(
        got["hosts"] == serde_json::json!(["site.example", "admin.example.com"]),
        || format!("{got}"),
    )?;
    // The request's accepted base adds its host (a subdomain pattern's).
    let got = probe(php, &base("https://blog.sites.example/"))?;
    check(
        got["hosts"]
            == serde_json::json!(["site.example", "admin.example.com", "blog.sites.example"]),
        || format!("{got}"),
    )
}

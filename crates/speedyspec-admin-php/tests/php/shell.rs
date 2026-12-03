//! The admin shell's PHP edge: several `Set-Cookie` lines sent through [`PhpResponseCookies`] are all served (none
//! replaces another), and no `ss-admin-api/v1` route keeps `allow_batch` after `rest_endpoints`.

use std::cell::RefCell;

use speedyspec_admin_php::{AdminArea, PhpResponseCookies};
use speedyspec_admin_shell::ResponseCookies;
use speedyspec_php::{NativeArea, Php};

use super::{admin_root, check, reset};

thread_local! {
    /// The `Set-Cookie` lines [`CookieArea`] sends as the next request starts.
    static PENDING: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
}

/// Sends the pending cookies through [`PhpResponseCookies`] inside the request, as a shell route does.
pub struct CookieArea;

impl NativeArea for CookieArea {
    fn request_start(&self) {
        for line in PENDING.with(|p| std::mem::take(&mut *p.borrow_mut())) {
            PhpResponseCookies.set_cookie(&line);
        }
    }
}

/// A web request's answer, headers included.
#[derive(Default)]
struct Served {
    body: Vec<u8>,
    headers: Vec<String>,
    params: Vec<(String, String)>,
}

impl speedyspec_php::WebRequest for Served {
    fn params(&self) -> &[(String, String)] {
        &self.params
    }
    fn read_body(&mut self, _buf: &mut [u8]) -> usize {
        0
    }
    fn send_headers(&mut self, _status: u16, headers: &[String]) -> bool {
        self.headers.extend_from_slice(headers);
        true
    }
    fn write(&mut self, data: &[u8]) -> bool {
        self.body.extend_from_slice(data);
        true
    }
}

fn serve(php: &Php, name: &str, script: &str) -> Result<Served, String> {
    let path = admin_root().join(name);
    std::fs::write(&path, script).map_err(|e| e.to_string())?;
    let mut request = Served {
        params: vec![
            ("REQUEST_METHOD".into(), "POST".into()),
            (
                "REQUEST_URI".into(),
                "/wp-json/ss-admin-api/v1/session".into(),
            ),
            ("SCRIPT_FILENAME".into(), path.display().to_string()),
        ],
        ..Served::default()
    };
    let served = php.serve(&mut request, &path);
    reset(php)?;
    served.result.map_err(|e| e.to_string())?;
    Ok(request)
}

pub fn several_set_cookie_lines_served(php: &Php, _: &AdminArea) -> Result<(), String> {
    let lines = [
        "wordpress_sec_hash=a; path=/wp-admin; secure; HttpOnly",
        "wordpress_logged_in_hash=b; path=/; secure; HttpOnly",
        "ss_admin_session_hash=jwt; Path=/; Expires=Sun, 17 Jan 2027 08:00:00 GMT; HttpOnly; Secure; SameSite=Lax",
        "injected=x\r\nLocation: https://evil.test/",
    ];
    PENDING.with(|p| *p.borrow_mut() = lines.iter().map(|l| (*l).to_owned()).collect());
    let served = serve(php, "cookies.php", "<?php echo 'ok';")?;
    let cookies: Vec<&String> = served
        .headers
        .iter()
        .filter(|h| h.to_ascii_lowercase().starts_with("set-cookie:"))
        .collect();
    let expected: Vec<String> = lines[..3]
        .iter()
        .map(|l| format!("Set-Cookie: {l}"))
        .collect();
    check(cookies == expected.iter().collect::<Vec<_>>(), || {
        format!("{:?}", served.headers)
    })?;
    check(
        !served.headers.iter().any(|h| h.contains("evil.test")),
        || format!("a header was injected: {:?}", served.headers),
    )
}

pub fn admin_routes_never_batchable(php: &Php, _: &AdminArea) -> Result<(), String> {
    let served = serve(
        php,
        "no-batch.php",
        r#"<?php
function probe_batch( $endpoints ) {
    foreach ( $endpoints as $route => $handlers ) {
        $endpoints[ $route ]['allow_batch'] = [ 'v1' => true ];
    }
    return $endpoints;
}
add_filter( 'rest_endpoints', 'probe_batch', 999 );
$batch = [ 'v1' => true ];
echo json_encode( apply_filters( 'rest_endpoints', [
    '/ss-admin-api/v1/session' => [ 'namespace' => 'ss-admin-api/v1', 'allow_batch' => $batch, 0 => [ 'methods' => [ 'POST' => true ], 'allow_batch' => $batch ] ],
    '/ss-admin-api/v1' => [ 'namespace' => 'ss-admin-api/v1', 0 => [ 'allow_batch' => $batch ] ],
    '/acme/thing' => [ 'namespace' => 'ss-admin-api/v1', 0 => [ 'allow_batch' => $batch ] ],
    '/wp/v2/posts' => [ 'namespace' => 'wp/v2', 'allow_batch' => $batch, 0 => [ 'allow_batch' => $batch ] ],
] ) );"#,
    )?;
    let body = String::from_utf8_lossy(&served.body).into_owned();
    let got: serde_json::Value = serde_json::from_str(&body).map_err(|e| format!("{e}: {body}"))?;
    for route in [
        "/ss-admin-api/v1/session",
        "/ss-admin-api/v1",
        "/acme/thing",
    ] {
        check(!got[route].to_string().contains("allow_batch"), || {
            format!("{route} is batchable: {got}")
        })?;
    }
    check(
        got["/wp/v2/posts"]["allow_batch"]["v1"] == true
            && got["/wp/v2/posts"]["0"]["allow_batch"]["v1"] == true,
        || format!("another namespace lost allow_batch: {got}"),
    )
}

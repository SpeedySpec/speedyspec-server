//! Fine-grained API tokens (`Authorization: Bearer sst_…`) on the receiving installation: on an `ss-admin-api/v1`
//! request the bound `ApiTokens` verifies the token and its user becomes the current user, its scopes kept for the
//! request; a refused token answers 401 `ss_admin_invalid_token`, and with `ApiTokens` unbound 501
//! `ss_admin_unavailable` area `tokens`. A token never authenticates anything else (`wp/v2`, XML-RPC, the front end):
//! there it authenticates nobody and answers nothing. On a token request the admin base (`X-SS-Admin-Base`) is
//! trusted from any origin when it is a plain absolute `https` URL (R11).
//!
//! PHP boots once per process, so this file has its own `main()` (`harness = false`). Each case binds a fake
//! `ApiTokens` for its request only ([`Lifetime::Request`]) and ends it after.

use std::process::ExitCode;
use std::rc::Rc;

use speedyspec_admin_php::{AdminArea, AdminHosting, request_token_scopes};
use speedyspec_container::{Container, Lifetime};
use speedyspec_hooks::Value;
use speedyspec_hooks_memory::MemoryHooks;
use speedyspec_php::{BootOptions, NativeArea, Php};
use speedyspec_wp_hooks_memory::MemoryHookStore;
use speedyspec_wp_hooks_php::WpHooksArea;
use speedyspec_wp_tokens_contracts::{
    API_TOKENS, ApiToken, ApiTokens, BlogScope, IssuedToken, TokenAccess, TokenError, TokenId,
    TokenRejected, TokenScope, VerifiedToken,
};
use speedyspec_wp_users_contracts::UserId;

/// A token the fake verifies.
const GOOD: &str = "sst_AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA";
/// A token the fake says has expired.
const EXPIRED: &str = "sst_BBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBB";
/// The good token's user.
const USER: i64 = 42;
/// The allow list: the token's admin base below is not on it.
const ORIGINS: &str = "https://admin.example.com";
/// The hub's admin, as a token request names it.
const HUB_BASE: &str = "https://hub.example/wp-json/ss-admin-api/v1/sites/12/";

fn scopes() -> Vec<TokenScope> {
    vec![
        TokenScope::new(
            vec!["ss-admin-api/settings-*".into()],
            TokenAccess::Read,
            BlogScope::Only(vec![2]),
        )
        .expect("a valid scope"),
    ]
}

/// Verifies [`GOOD`]; [`EXPIRED`] has expired; anything else is unknown.
struct FakeTokens;

impl ApiTokens for FakeTokens {
    fn issue(
        &self,
        _: UserId,
        _: &str,
        _: &[TokenScope],
        _: Option<i64>,
    ) -> Result<IssuedToken, TokenError> {
        Err(TokenError::Storage("not in this test"))
    }
    fn verify(&self, secret: &str) -> Result<VerifiedToken, TokenRejected> {
        match secret {
            GOOD => Ok(VerifiedToken {
                id: TokenId::new("6f1c1d1e-0000-4000-8000-000000000001"),
                user: UserId(USER),
                scopes: scopes(),
            }),
            EXPIRED => Err(TokenRejected::Expired),
            _ => Err(TokenRejected::Unknown),
        }
    }
    fn revoke(&self, _: &TokenId) -> Result<bool, TokenError> {
        Ok(false)
    }
    fn list(&self, _: UserId) -> Result<Vec<ApiToken>, TokenError> {
        Ok(Vec::new())
    }
}

/// How WordPress settles the current user and then the REST authentication errors, with a stand-in for
/// `rest_cookie_check_errors` (at 100) that wants a nonce from anyone, and `admin_url()` as it applies its filter. The
/// request's REST route is `X-Probe-Route` (as `rest_api_loaded()` finds it in the query vars), and `REST_REQUEST`
/// is defined when there is one.
const PROBE: &str = r#"<?php
if ( ! class_exists( 'WP_Error' ) ) {
    class WP_Error {
        public function __construct( public $code = '', public $message = '', public $data = '' ) {}
    }
}
if ( ! function_exists( '__' ) ) { function __( $text, $domain = 'default' ) { return $text; } }
if ( ! function_exists( 'admin_url' ) ) {
    function admin_url( $path = '' ) { return apply_filters( 'admin_url', 'https://site.example/wp-admin/' . ltrim( $path, '/' ), $path, null, 'admin' ); }
}
function probe_cookie_check( $result ) {
    if ( ! empty( $result ) ) { return $result; }
    return new WP_Error( 'rest_cookie_invalid_nonce', 'Cookie check failed', [ 'status' => 403 ] );
}
if ( ! empty( $_SERVER['HTTP_X_PROBE_ROUTE'] ) ) {
    $GLOBALS['wp'] = (object) [ 'query_vars' => [ 'rest_route' => $_SERVER['HTTP_X_PROBE_ROUTE'] ] ];
    define( 'REST_REQUEST', true );
}
add_filter( 'rest_authentication_errors', 'probe_cookie_check', 100 );
$user   = apply_filters( 'determine_current_user', false );
$errors = apply_filters( 'rest_authentication_errors', null );
if ( $errors instanceof WP_Error ) {
    $errors = [ 'code' => $errors->code, 'message' => $errors->message, 'data' => $errors->data ];
}
echo json_encode( [ 'user' => $user, 'errors' => $errors, 'admin' => admin_url( 'options.php' ) ] );
"#;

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

fn root() -> std::path::PathBuf {
    std::env::temp_dir().join(format!("ss-admin-token-auth-{}", std::process::id()))
}

struct Harness {
    php: Php,
    container: Rc<Container>,
}

impl Harness {
    /// Serves [`PROBE`] on REST route `route` (none: not a REST request) with `headers` (`$_SERVER` names), the fake
    /// `ApiTokens` bound for this request when `bound`.
    fn probe(
        &self,
        route: Option<&str>,
        bound: bool,
        headers: &[(&str, &str)],
    ) -> Result<serde_json::Value, String> {
        if bound {
            let _request = self.container.registering(Lifetime::Request);
            self.container
                .bind_port::<dyn ApiTokens>(API_TOKENS, |_, _| Ok(Rc::new(FakeTokens)));
        }
        let script = root().join("token-probe.php");
        std::fs::write(&script, PROBE).map_err(|e| e.to_string())?;
        let uri = route.map_or_else(|| "/".to_owned(), |r| format!("/wp-json{r}"));
        let mut request = Collected {
            params: [
                ("REQUEST_METHOD", "GET"),
                ("REQUEST_URI", uri.as_str()),
                ("SCRIPT_FILENAME", script.to_str().unwrap_or_default()),
                ("HTTP_X_PROBE_ROUTE", route.unwrap_or_default()),
            ]
            .iter()
            .chain(headers)
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect(),
            ..Collected::default()
        };
        let served = self.php.serve(&mut request, &script);
        let body = String::from_utf8_lossy(&request.body).into_owned();
        self.container.end_request();
        self.php.restart_request().map_err(|e| e.to_string())?;
        served.result.map_err(|e| format!("{e}: {body}"))?;
        serde_json::from_str(&body).map_err(|e| format!("{e}: {body}"))
    }

    /// The scopes the area kept after `determine_current_user` ran in a REST request on `route` with `bearer`.
    fn scopes_after(&self, route: &str, bearer: &str) -> Result<Option<Vec<TokenScope>>, String> {
        let _request = self.container.registering(Lifetime::Request);
        self.container
            .bind_port::<dyn ApiTokens>(API_TOKENS, |_, _| Ok(Rc::new(FakeTokens)));
        drop(_request);
        let user = self
            .php
            .eval(
                "token-scopes",
                &format!(
                    "$_SERVER['HTTP_AUTHORIZATION'] = 'Bearer {bearer}'; \
                     $GLOBALS['wp'] = (object) [ 'query_vars' => [ 'rest_route' => '{route}' ] ]; \
                     if ( ! defined( 'REST_REQUEST' ) ) {{ define( 'REST_REQUEST', true ); }} \
                     return apply_filters( 'determine_current_user', false );"
                ),
            )
            .map_err(|e| e.to_string());
        let scopes = request_token_scopes();
        self.container.end_request();
        self.php.restart_request().map_err(|e| e.to_string())?;
        user?;
        Ok(scopes)
    }
}

fn check(ok: bool, why: impl FnOnce() -> String) -> Result<(), String> {
    if ok { Ok(()) } else { Err(why()) }
}

fn bearer(token: &str) -> String {
    format!("Bearer {token}")
}

const SETTINGS: &str = "/ss-admin-api/v1/settings/general";

fn token_authenticates_admin_api(h: &Harness) -> Result<(), String> {
    let got = h.probe(
        Some(SETTINGS),
        true,
        &[("HTTP_AUTHORIZATION", &bearer(GOOD))],
    )?;
    check(got["user"] == USER && got["errors"] == true, || {
        format!("{got}")
    })?;
    // The namespace index is the admin API's too, as is `?rest_route=` spelled in another case.
    let got = h.probe(
        Some("/SS-Admin-API/v1"),
        true,
        &[("HTTP_AUTHORIZATION", &bearer(GOOD))],
    )?;
    check(got["user"] == USER && got["errors"] == true, || {
        format!("{got}")
    })
}

fn token_keeps_its_scopes_for_the_request(h: &Harness) -> Result<(), String> {
    let scopes = h.scopes_after(SETTINGS, GOOD)?;
    check(
        scopes.as_deref() == Some(scopes_expected().as_slice()),
        || format!("{scopes:?}"),
    )?;
    // Forgotten when the request ends; never set by a refused token or off the admin API.
    check(request_token_scopes().is_none(), || {
        "kept after the request".into()
    })?;
    let refused = h.scopes_after(SETTINGS, EXPIRED)?;
    check(refused.is_none(), || format!("{refused:?}"))?;
    let off = h.scopes_after("/wp/v2/posts", GOOD)?;
    check(off.is_none(), || format!("{off:?}"))
}

fn scopes_expected() -> Vec<TokenScope> {
    scopes()
}

fn refused_token_401(h: &Harness) -> Result<(), String> {
    for token in [EXPIRED, "sst_unknown"] {
        let got = h.probe(
            Some(SETTINGS),
            true,
            &[("HTTP_AUTHORIZATION", &bearer(token))],
        )?;
        check(
            got["user"] == false
                && got["errors"]["code"] == "ss_admin_invalid_token"
                && got["errors"]["data"]["status"] == 401
                && got["errors"]["message"]
                    .as_str()
                    .is_some_and(|m| !m.is_empty()),
            || format!("{token}: {got}"),
        )?;
        let body = got.to_string();
        check(!body.contains(token), || {
            format!("the token was echoed: {body}")
        })?;
    }
    Ok(())
}

fn unbound_tokens_501(h: &Harness) -> Result<(), String> {
    check(!h.container.has(API_TOKENS), || {
        "ApiTokens is bound outside the cases".to_owned()
    })?;
    let got = h.probe(
        Some(SETTINGS),
        false,
        &[("HTTP_AUTHORIZATION", &bearer(GOOD))],
    )?;
    check(
        got["user"] == false
            && got["errors"]["code"] == "ss_admin_unavailable"
            && got["errors"]["data"]["status"] == 501
            && got["errors"]["data"]["area"] == "tokens",
        || format!("{got}"),
    )
}

fn token_never_authenticates_elsewhere(h: &Harness) -> Result<(), String> {
    // wp/v2, the front end (no REST route) and a route that only starts like the namespace: nobody, and no 401;
    // the other checks (here the cookie nonce stand-in) answer as without a bearer.
    for route in [
        Some("/wp/v2/posts"),
        None,
        Some("/ss-admin-api/v10/router"),
        Some("/ss-admin-api/v1x"),
    ] {
        for token in [GOOD, EXPIRED] {
            let got = h.probe(route, true, &[("HTTP_AUTHORIZATION", &bearer(token))])?;
            check(
                got["user"] == false && got["errors"]["code"] == "rest_cookie_invalid_nonce",
                || format!("{route:?} {token}: {got}"),
            )?;
        }
    }
    Ok(())
}

fn token_request_trusts_https_admin_base(h: &Harness) -> Result<(), String> {
    let with = |token: Option<&str>, base: &str| {
        let mut headers = vec![("HTTP_X_SS_ADMIN_BASE", base.to_owned())];
        if let Some(token) = token {
            headers.push(("HTTP_AUTHORIZATION", bearer(token)));
        }
        let headers: Vec<(&str, &str)> = headers.iter().map(|(k, v)| (*k, v.as_str())).collect();
        h.probe(Some(SETTINGS), true, &headers)
    };
    let got = with(Some(GOOD), HUB_BASE)?;
    check(got["admin"] == format!("{HUB_BASE}options.php"), || {
        format!("{got}")
    })?;
    // Without a token, or with a refused one, the allow list still decides.
    for token in [None, Some(EXPIRED)] {
        let got = with(token, HUB_BASE)?;
        check(
            got["admin"] == "https://site.example/wp-admin/options.php",
            || format!("{token:?}: {got}"),
        )?;
    }
    // Only a plain absolute https URL.
    for bad in [
        "http://hub.example/admin/",
        "https://user@hub.example/admin/",
        "https://hub.example/admin/?next=/",
        "https://hub.example/admin/#top",
        "https://hub.example/a/../b/",
        "//hub.example/admin/",
        "/admin/",
    ] {
        let got = with(Some(GOOD), bad)?;
        check(
            got["admin"] == "https://site.example/wp-admin/options.php",
            || format!("{bad}: {got}"),
        )?;
    }
    // A base on the allow list is honoured as before, token or not.
    let got = with(None, "https://admin.example.com/app/")?;
    check(
        got["admin"] == "https://admin.example.com/app/options.php",
        || format!("{got}"),
    )
}

type Case = fn(&Harness) -> Result<(), String>;

const CASES: &[(&str, Case)] = &[
    (
        "token_authenticates_admin_api",
        token_authenticates_admin_api,
    ),
    (
        "token_keeps_its_scopes_for_the_request",
        token_keeps_its_scopes_for_the_request,
    ),
    ("refused_token_401", refused_token_401),
    ("unbound_tokens_501", unbound_tokens_501),
    (
        "token_never_authenticates_elsewhere",
        token_never_authenticates_elsewhere,
    ),
    (
        "token_request_trusts_https_admin_base",
        token_request_trusts_https_admin_base,
    ),
];

fn main() -> ExitCode {
    if let Err(err) = std::fs::create_dir_all(root()) {
        println!("FAILED: {err}");
        return ExitCode::FAILURE;
    }
    let container = Rc::new(Container::new());
    let hooks = WpHooksArea::new(container.clone(), Rc::new(MemoryHookStore::new()));
    let admin = AdminArea::new(container.clone(), Rc::new(|_| Value::Null));
    let env = [(
        speedyspec_admin::cors::ADMIN_ORIGINS_ENV.to_owned(),
        ORIGINS.to_owned(),
    )];
    let hosting = AdminHosting::from_env(&env).expect("a valid allow list");
    admin.set_hosting(hosting.with_admin_base());
    let areas: Vec<Rc<dyn NativeArea>> = vec![Rc::new(hooks), Rc::new(admin)];
    let php = match Php::boot(BootOptions {
        hooks: Rc::new(MemoryHooks::new()),
        preload: &[],
        areas,
        strip_native_under: Vec::new(),
    }) {
        Ok(php) => php,
        Err(err) => {
            println!("FAILED: boot: {err}");
            return ExitCode::FAILURE;
        }
    };
    let harness = Harness { php, container };
    let mut failed = 0;
    for (name, case) in CASES {
        match case(&harness) {
            Ok(()) => println!("ok: {name}"),
            Err(why) => {
                failed += 1;
                println!("FAILED: {name}: {why}");
            }
        }
    }
    drop(harness);
    let _ = std::fs::remove_dir_all(root());
    if failed == 0 {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}

//! The offline journal on the admin API worker, end to end over MySQL: the release switch's migration creates the
//! table, `POST journal` replays entries through the registered admin routes as the signed-in user, inside one
//! transaction per entry, and records each; `GET journal` lists the held ones and `discard` drops them. A resent entry
//! is `duplicate` (the claim's primary key refuses it, MySQL error 1062), a site's table is created on first use when
//! no migration made it (error 1146), and a route that fails after writing leaves nothing behind. A replayed entry
//! passes the REST server's whole pipeline, so a plugin's `rest_pre_dispatch` that blocks its route blocks it here
//! too. A worker without a database, or without the admin role, has none of it, and its router lists no feature.

mod support;

use std::path::{Path, PathBuf};

const MIGRATE: &str = "/ss-admin-api/v1/migrate";
/// The client's clock and the entry's time: the same instant, so the entry's as-of time is when it arrives.
const CLIENT_TIME: &str = "2026-12-01T00:00:00Z";

fn admin_role() -> (String, String) {
    ("SPEEDYSPEC_APP_ROLE".into(), "admin-api".into())
}

/// The REST classes the REST crate's tests copy from WordPress, required by path.
fn rest_classes() -> String {
    let wordpress =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../speedyspec-rest-php/tests/wordpress");
    [
        "class-wp-error.php",
        "class-wp-http-response.php",
        "class-wp-rest-response.php",
        "class-wp-rest-request.php",
    ]
    .iter()
    .map(|file| {
        format!(
            "require_once {:?};\n",
            wordpress.join(file).display().to_string()
        )
    })
    .collect()
}

/// The release's front controller, over the worker's database:
/// - `/seed`: the options, users and user meta tables, emptied; user 7 who may `read`; no journal table.
/// - `/state`: the journal's rows (`null` without the table) and user 7's `meta-box-order_*` meta.
/// - `/rest?method=&route=&query=&body=`: one REST request as user 7 (`user=0`: signed out), printed as JSON. A
///   plugin's `rest_pre_dispatch` blocks the screen preferences route with `block=1`, and its `rest_post_dispatch`
///   marks that route's answers `postDispatched`.
///
/// WordPress's few functions the native areas and the screen preferences call are small stand-ins; a
/// `wp_validate_redirect()` of a URL holding `boom` dies with 400, as a plugin's filter could.
fn script() -> String {
    let rest = rest_classes();
    format!(
        r#"<?php
function wp_installing( $is_installing = null ) {{ return false; }}
if ( ! function_exists( 'is_multisite' ) ) {{ function is_multisite() {{ return false; }} }}
if ( ! function_exists( 'get_current_blog_id' ) ) {{ function get_current_blog_id() {{ return 1; }} }}
function get_current_network_id() {{ return 1; }}
// get_translations_for_domain() is now the runtime's native, WordPress's own: a domain with nothing loaded asks
// $wp_textdomain_registry for a just-in-time path, then answers with WordPress's NOOP_Translations. The stand-in
// declares and sets both as wp-settings.php does, with no translations.
if ( ! class_exists( 'NOOP_Translations' ) ) {{
    class NOOP_Translations {{
        public function translate( $singular, $context = null ) {{ return $singular; }}
        public function translate_plural( $singular, $plural, $count, $context = null ) {{ return 1 === (int) $count ? $singular : $plural; }}
    }}
}}
if ( class_exists( 'WP_Textdomain_Registry' ) && ! isset( $GLOBALS['wp_textdomain_registry'] ) ) {{
    $GLOBALS['wp_textdomain_registry'] = new WP_Textdomain_Registry();
}}
if ( ! function_exists( 'get_translations_for_domain' ) ) {{
    function get_translations_for_domain( $domain ) {{
        return new class {{
            public function translate( $singular, $context = null ) {{ return $singular; }}
            public function translate_plural( $singular, $plural, $count, $context = null ) {{ return 1 === (int) $count ? $singular : $plural; }}
        }};
    }}
}}
function _deprecated_argument( $function_name, $version, $message = '' ) {{}}
function wp_die( $message = '', $title = '', $args = array() ) {{
    $handler = apply_filters( 'wp_die_handler', '_default_wp_die_handler' );
    call_user_func( $handler, $message, $title, $args );
    die();
}}
function _default_wp_die_handler( $message, $title = '', $args = array() ) {{ throw new Error( 'wp_die: ' . $message ); }}
function wp_using_ext_object_cache( $using = null ) {{ return false; }}
function is_main_site( $site_id = null, $network_id = null ) {{ return true; }}
function is_main_network( $network_id = null ) {{ return true; }}
function _doing_it_wrong( $function_name, $message, $version ) {{}}
function wp_parse_args( $args, $defaults = array() ) {{ return array_merge( (array) $defaults, (array) $args ); }}
if ( ! function_exists( 'get_locale' ) ) {{ function get_locale() {{ return 'en_US'; }} }}
if ( ! function_exists( 'sanitize_key' ) ) {{ function sanitize_key( $key ) {{ return preg_replace( '/[^a-z0-9_\-]/', '', strtolower( $key ) ); }} }}
if ( ! function_exists( 'wp_validate_redirect' ) ) {{
    function wp_validate_redirect( $location, $fallback = '' ) {{
        if ( false !== strpos( $location, 'boom' ) ) {{ wp_die( 'Not that referer.', '', array( 'response' => 400 ) ); }}
        return $location;
    }}
}}
{rest}
if ( ! function_exists( 'absint' ) ) {{ function absint( $maybeint ) {{ return abs( (int) $maybeint ); }} }}
if ( ! function_exists( 'wp_is_json_media_type' ) ) {{ function wp_is_json_media_type( $media_type ) {{ return 'application/json' === $media_type; }} }}
if ( ! function_exists( 'is_wp_error' ) ) {{ function is_wp_error( $thing ) {{ return $thing instanceof WP_Error; }} }}
global $wpdb;
$wpdb->set_prefix( getenv( 'TABLE_PREFIX' ) );
wp_cache_init();
$uri     = strtok( $_SERVER['REQUEST_URI'], '?' );
$journal = $wpdb->prefix . 'speedyspec_admin_journal';
if ( '/seed' === $uri ) {{
    $wpdb->query( "DROP TABLE IF EXISTS $journal" );
    $wpdb->query( "CREATE TABLE IF NOT EXISTS {{$wpdb->options}} (option_id bigint(20) unsigned NOT NULL auto_increment, option_name varchar(191) NOT NULL default '', option_value longtext NOT NULL, autoload varchar(20) NOT NULL default 'yes', PRIMARY KEY (option_id), UNIQUE KEY option_name (option_name), KEY autoload (autoload)) DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_unicode_520_ci" );
    $wpdb->query( "CREATE TABLE IF NOT EXISTS {{$wpdb->users}} (ID bigint(20) unsigned NOT NULL auto_increment, user_login varchar(60) NOT NULL default '', user_pass varchar(255) NOT NULL default '', user_nicename varchar(50) NOT NULL default '', user_email varchar(100) NOT NULL default '', user_url varchar(100) NOT NULL default '', user_registered datetime NOT NULL default '0000-00-00 00:00:00', user_activation_key varchar(255) NOT NULL default '', user_status int(11) NOT NULL default '0', display_name varchar(250) NOT NULL default '', PRIMARY KEY (ID), KEY user_login_key (user_login), KEY user_nicename (user_nicename), KEY user_email (user_email)) DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_unicode_520_ci" );
    $wpdb->query( "CREATE TABLE IF NOT EXISTS {{$wpdb->usermeta}} (umeta_id bigint(20) unsigned NOT NULL auto_increment, user_id bigint(20) unsigned NOT NULL default '0', meta_key varchar(255) default NULL, meta_value longtext, PRIMARY KEY (umeta_id), KEY user_id (user_id), KEY meta_key (meta_key(191))) DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_unicode_520_ci" );
    $wpdb->query( "DELETE FROM {{$wpdb->options}}" );
    $wpdb->query( "DELETE FROM {{$wpdb->users}}" );
    $wpdb->query( "DELETE FROM {{$wpdb->usermeta}}" );
    $wpdb->insert( $wpdb->users, array( 'ID' => 7, 'user_login' => 'offline', 'user_nicename' => 'offline', 'user_email' => 'offline@example.org', 'user_registered' => '2026-01-01 00:00:00', 'display_name' => 'Offline' ) );
    $wpdb->insert( $wpdb->usermeta, array( 'user_id' => 7, 'meta_key' => $wpdb->prefix . 'capabilities', 'meta_value' => serialize( array( 'journal_reader' => true ) ) ) );
    add_role( 'journal_reader', 'Journal reader', array( 'read' => true ) );
    echo 'seeded';
    return;
}}
if ( '/state' === $uri ) {{
    $exists = (int) $wpdb->get_var( "SELECT COUNT(*) FROM information_schema.tables WHERE table_schema = DATABASE() AND table_name = '$journal'" );
    echo json_encode( array(
        'journal' => $exists ? $wpdb->get_results( "SELECT id, status FROM $journal ORDER BY id", ARRAY_A ) : null,
        'meta'    => $wpdb->get_results( "SELECT meta_key, meta_value FROM {{$wpdb->usermeta}} WHERE user_id = 7 AND meta_key LIKE 'meta-box-order%' ORDER BY meta_key", ARRAY_A ),
    ) );
    return;
}}
function journal_test_user( $user_id ) {{ return '0' === ( $_GET['user'] ?? '7' ) ? 0 : 7; }}
add_filter( 'determine_current_user', 'journal_test_user' );
function journal_test_pre_dispatch( $result, $server, $request ) {{
    if ( isset( $_GET['block'] ) && false !== strpos( $request->get_route(), 'screen-preferences' ) ) {{
        return new WP_Error( 'acme_blocked', 'Blocked by a plugin.', array( 'status' => 403 ) );
    }}
    return $result;
}}
add_filter( 'rest_pre_dispatch', 'journal_test_pre_dispatch', 10, 3 );
function journal_test_post_dispatch( $response, $server, $request ) {{
    if ( false !== strpos( $request->get_route(), 'screen-preferences' ) && $response->get_status() < 400 ) {{
        $data                   = $response->get_data();
        $data['postDispatched'] = true;
        $response->set_data( $data );
    }}
    return $response;
}}
add_filter( 'rest_post_dispatch', 'journal_test_post_dispatch', 10, 3 );
$GLOBALS['current_user'] = null;
do_action( 'init' );
$server  = new WP_REST_Server();
$request = new WP_REST_Request( $_GET['method'], $_GET['route'] );
if ( isset( $_GET['query'] ) ) {{ $request->set_query_params( json_decode( $_GET['query'], true ) ); }}
if ( isset( $_GET['body'] ) ) {{ $request->set_body_params( json_decode( $_GET['body'], true ) ); }}
$response = $server->dispatch( $request );
echo json_encode( array( 'status' => $response->get_status(), 'data' => $response->get_data(), 'headers' => $response->get_headers() ) );
"#
    )
}

/// `text` percent-encoded for a query string.
fn encode(text: &str) -> String {
    text.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                (b as char).to_string()
            }
            _ => format!("%{b:02X}"),
        })
        .collect()
}

/// An admin API worker over MySQL serving [`script`], seeded.
struct App {
    _dir: tempfile::TempDir,
    worker: support::Worker,
    index: PathBuf,
}

impl App {
    /// `None` without `SPEEDYSPEC_TEST_MYSQL_URL`.
    async fn start(prefix: &str) -> Option<App> {
        let mut env = support::mysql_env(prefix)?;
        env.push(admin_role());
        let dir = tempfile::tempdir().unwrap();
        let app = support::release(dir.path(), "app", &script());
        let mut worker = support::spawn(dir.path(), &app, None, &env);
        worker.ready().await;
        let app = App {
            index: app.join("index.php"),
            _dir: dir,
            worker,
        };
        let seeded = app.php("/seed").await;
        assert_eq!(seeded, "seeded");
        Some(app)
    }

    async fn php(&self, uri: &str) -> String {
        let query = uri.split_once('?').map_or("", |(_, q)| q);
        let answer = self
            .worker
            .request("GET", &self.index, uri, &[("QUERY_STRING", query)])
            .await;
        answer.body().to_string()
    }

    /// The server's own `POST` of the migrate path.
    async fn migrate(&self) -> serde_json::Value {
        let answer = self
            .worker
            .request("POST", &self.index, MIGRATE, &[("REMOTE_ADDR", "")])
            .await;
        assert_eq!(answer.status(), 200, "{}", answer.stdout);
        serde_json::from_str(answer.body()).unwrap()
    }

    /// One REST request as user 7: `{status, data, headers}`.
    async fn rest(
        &self,
        method: &str,
        route: &str,
        body: Option<serde_json::Value>,
    ) -> serde_json::Value {
        let mut uri = format!("/rest?method={method}&route={}", encode(route));
        if let Some(body) = body {
            uri.push_str(&format!("&body={}", encode(&body.to_string())));
        }
        let text = self.php(&uri).await;
        serde_json::from_str(&text).unwrap_or_else(|_| panic!("{route}: {text}"))
    }

    /// `POST journal` with `entries`: the results.
    async fn submit(&self, entries: serde_json::Value) -> Vec<serde_json::Value> {
        self.submit_with(entries, "").await
    }

    /// [`App::submit`] with `extra` added to the front controller's query (`&block=1`).
    async fn submit_with(&self, entries: serde_json::Value, extra: &str) -> Vec<serde_json::Value> {
        let body = serde_json::json!({ "entries": entries }).to_string();
        let uri = format!(
            "/rest?method=POST&route={}&body={}{extra}",
            encode("/ss-admin-api/v1/journal"),
            encode(&body)
        );
        let text = self.php(&uri).await;
        let got: serde_json::Value =
            serde_json::from_str(&text).unwrap_or_else(|_| panic!("{text}"));
        assert_eq!(got["status"], 200, "{got}");
        got["data"]["results"]
            .as_array()
            .unwrap_or_else(|| panic!("{got}"))
            .clone()
    }

    async fn state(&self) -> serde_json::Value {
        let text = self.php("/state").await;
        serde_json::from_str(&text).unwrap_or_else(|_| panic!("{text}"))
    }
}

/// An entry calling `route` with `params`.
fn entry(id: &str, route: &str, params: serde_json::Value) -> serde_json::Value {
    serde_json::json!({
        "id": id,
        "route": route,
        "params": params,
        "createdAt": CLIENT_TIME,
        "clientNow": CLIENT_TIME,
    })
}

/// A screen preferences entry, posted as the shell's runtime posts it: no `base`, the screen in the path, the boxes'
/// order in the body, and `referer` when given.
fn preferences(id: &str, side: &str, referer: Option<&str>) -> serde_json::Value {
    let mut body = serde_json::json!({ "order": { "side": [side] } });
    if let Some(referer) = referer {
        body["referer"] = referer.into();
    }
    entry(
        id,
        "ss-admin-api/screen-preferences",
        serde_json::json!({ "path": { "screen": "dashboard" }, "body": body }),
    )
}

fn skip() {
    println!("skip: SPEEDYSPEC_TEST_MYSQL_URL is not set");
}

#[tokio::test(flavor = "current_thread")]
async fn migrate_then_journal_roundtrip() {
    let Some(app) = App::start("journalrt_").await else {
        return skip();
    };
    assert_eq!(
        app.migrate().await["migrations"]["admin-journal"],
        "changed"
    );
    assert_eq!(app.state().await["journal"], serde_json::json!([]));
    // A route this release does not have: refused, held for a later release.
    let id = "6f1c2b4a-8d3e-4f5a-9b6c-7d8e9f0a1b2c";
    let results = app
        .submit(serde_json::json!([entry(
            id,
            "ss-admin-api/not-yet",
            serde_json::json!({ "body": { "x": 1 } }),
        )]))
        .await;
    assert_eq!(results.len(), 1, "{results:?}");
    assert_eq!(results[0]["id"], id, "{results:?}");
    assert_eq!(results[0]["status"], "refused", "{results:?}");
    assert_eq!(
        results[0]["error"]["code"], "ss_admin_unavailable",
        "{results:?}"
    );
    assert_eq!(results[0]["error"]["data"]["area"], "route", "{results:?}");
    // GET lists it.
    let got = app.rest("GET", "/ss-admin-api/v1/journal", None).await;
    assert_eq!(got["status"], 200, "{got}");
    let listed = got["data"].as_array().unwrap_or_else(|| panic!("{got}"));
    assert_eq!(listed.len(), 1, "{got}");
    assert_eq!(listed[0]["id"], id, "{got}");
    assert_eq!(listed[0]["status"], "refused", "{got}");
    assert_eq!(got["headers"]["X-WP-Total"], "1", "{got}");
    // Discarded, it is gone from the list.
    let got = app
        .rest(
            "POST",
            &format!("/ss-admin-api/v1/journal/{id}/discard"),
            None,
        )
        .await;
    assert_eq!(got["status"], 200, "{got}");
    let got = app.rest("GET", "/ss-admin-api/v1/journal", None).await;
    assert_eq!(got["data"], serde_json::json!([]), "{got}");
    // Signed out: 401.
    let text = app
        .php(&format!(
            "/rest?user=0&method=GET&route={}",
            encode("/ss-admin-api/v1/journal")
        ))
        .await;
    let got: serde_json::Value = serde_json::from_str(&text).unwrap_or_else(|_| panic!("{text}"));
    assert_eq!(got["status"], 401, "{got}");
}

#[tokio::test(flavor = "current_thread")]
async fn resend_is_duplicate() {
    let Some(app) = App::start("journaldup_").await else {
        return skip();
    };
    app.migrate().await;
    let id = "0a9b8c7d-6e5f-4a3b-8c2d-1e0f9a8b7c6d";
    let sent = serde_json::json!([preferences(id, "submitdiv", None)]);
    let first = app.submit(sent.clone()).await;
    assert_eq!(first[0]["status"], "applied", "{first:?}");
    // The claim's insert is refused by the primary key (1062, a constraint): the stored answer, nothing run again.
    let again = app.submit(sent).await;
    assert_eq!(again[0]["id"], id, "{again:?}");
    assert_eq!(again[0]["status"], "duplicate", "{again:?}");
    assert_eq!(again[0]["result"], first[0]["result"], "{again:?}");
    let state = app.state().await;
    assert_eq!(
        state["journal"],
        serde_json::json!([{ "id": id, "status": "applied" }]),
        "{state}"
    );
}

#[tokio::test(flavor = "current_thread")]
async fn entry_to_existing_route_applies() {
    let Some(app) = App::start("journalapply_").await else {
        return skip();
    };
    app.migrate().await;
    let id = "1b2c3d4e-5f60-4718-9a0b-c1d2e3f40516";
    let results = app
        .submit(serde_json::json!([preferences(id, "submitdiv", None)]))
        .await;
    assert_eq!(results[0]["status"], "applied", "{results:?}");
    assert_eq!(results[0]["result"]["status"], 200, "{results:?}");
    assert_eq!(
        results[0]["result"]["body"]["order"],
        serde_json::json!({ "side": ["submitdiv"] }),
        "{results:?}"
    );
    let state = app.state().await;
    let meta = state["meta"].as_array().unwrap();
    assert_eq!(meta.len(), 1, "{state}");
    assert_eq!(meta[0]["meta_key"], "meta-box-order_dashboard", "{state}");
    assert!(
        meta[0]["meta_value"]
            .as_str()
            .unwrap()
            .contains("submitdiv"),
        "{state}"
    );
    assert_eq!(
        state["journal"],
        serde_json::json!([{ "id": id, "status": "applied" }]),
        "{state}"
    );
}

/// A site whose table no migration made (a subsite, or a site added later): the store's first query is refused with
/// MySQL's 1146 naming the table, so it creates the table and goes on.
#[tokio::test(flavor = "current_thread")]
async fn journal_creates_its_table_on_first_use() {
    let Some(app) = App::start("journalfirst_").await else {
        return skip();
    };
    assert_eq!(app.state().await["journal"], serde_json::Value::Null);
    let id = "2c3d4e5f-6071-4829-8a1b-2c3d4e5f6071";
    let results = app
        .submit(serde_json::json!([preferences(id, "submitdiv", None)]))
        .await;
    assert_eq!(results[0]["status"], "applied", "{results:?}");
    let state = app.state().await;
    assert_eq!(
        state["journal"],
        serde_json::json!([{ "id": id, "status": "applied" }]),
        "{state}"
    );
}

/// A route that writes, then fails (a plugin's redirect filter dies with 400): the entry's transaction rolls its
/// write back, the entry is recorded `failed`, and the next entry in the batch still runs.
#[tokio::test(flavor = "current_thread")]
async fn failed_entry_rolls_back() {
    let Some(app) = App::start("journalfail_").await else {
        return skip();
    };
    app.migrate().await;
    let failing = "3d4e5f60-7182-4930-9b2c-3d4e5f607182";
    let next = "4e5f6071-8293-4a41-8c3d-4e5f60718293";
    let results = app
        .submit(serde_json::json!([
            preferences(failing, "linksubmitdiv", Some("https://site.test/boom")),
            entry(
                next,
                "ss-admin-api/not-yet",
                serde_json::json!({ "body": { "x": 1 } })
            ),
        ]))
        .await;
    assert_eq!(results[0]["id"], failing, "{results:?}");
    assert_eq!(results[0]["status"], "failed", "{results:?}");
    assert_eq!(results[0]["error"]["data"]["status"], 400, "{results:?}");
    assert_eq!(results[1]["status"], "refused", "{results:?}");
    let state = app.state().await;
    // The meta the route wrote before it failed is gone.
    assert_eq!(state["meta"], serde_json::json!([]), "{state}");
    assert_eq!(
        state["journal"],
        serde_json::json!([
            { "id": failing, "status": "failed" },
            { "id": next, "status": "refused" },
        ]),
        "{state}"
    );
}

/// A replayed entry passes the REST server's whole pipeline: a plugin's `rest_pre_dispatch` that blocks the route
/// fails the entry with its answer, nothing saved; unblocked, `rest_post_dispatch` sees (and marks) the reply.
#[tokio::test(flavor = "current_thread")]
async fn replay_runs_the_rest_pipeline() {
    let Some(app) = App::start("journalhooks_").await else {
        return skip();
    };
    app.migrate().await;
    let blocked = "5f607182-93a4-4b52-9d4e-5f6071829304";
    let results = app
        .submit_with(
            serde_json::json!([preferences(blocked, "submitdiv", None)]),
            "&block=1",
        )
        .await;
    assert_eq!(results[0]["status"], "failed", "{results:?}");
    assert_eq!(results[0]["error"]["code"], "acme_blocked", "{results:?}");
    assert_eq!(results[0]["error"]["data"]["status"], 403, "{results:?}");
    assert_eq!(app.state().await["meta"], serde_json::json!([]));
    let applied = "60718293-a4b5-4c63-8e5f-607182930415";
    let results = app
        .submit(serde_json::json!([preferences(applied, "submitdiv", None)]))
        .await;
    assert_eq!(results[0]["status"], "applied", "{results:?}");
    assert_eq!(
        results[0]["result"]["body"]["postDispatched"], true,
        "{results:?}"
    );
}

// ---- Without a database --------------------------------------------------------------------------------------------

/// One `GET` of `route` through `WP_REST_Server` as user 7 who may `read`, with the helpers the router calls as small
/// stand-ins, printed as JSON.
fn probe(route: &str) -> String {
    let rest = rest_classes();
    format!(
        r#"<?php
{rest}
function get_current_user_id() {{ return 7; }}
function is_user_logged_in() {{ return true; }}
if ( ! function_exists( 'absint' ) ) {{ function absint( $maybeint ) {{ return abs( (int) $maybeint ); }} }}
if ( ! function_exists( 'wp_is_json_media_type' ) ) {{ function wp_is_json_media_type( $media_type ) {{ return 'application/json' === $media_type; }} }}
if ( ! function_exists( 'is_wp_error' ) ) {{ function is_wp_error( $thing ) {{ return $thing instanceof WP_Error; }} }}
if ( ! function_exists( '__' ) ) {{ function __( $text, $domain = 'default' ) {{ return $text; }} }}
if ( ! function_exists( 'wp_strip_all_tags' ) ) {{ function wp_strip_all_tags( $text ) {{ return trim( strip_tags( $text ) ); }} }}
if ( ! function_exists( 'wp_kses_post' ) ) {{ function wp_kses_post( $html ) {{ return $html; }} }}
if ( ! function_exists( 'home_url' ) ) {{ function home_url( $path = '' ) {{ return 'https://site.test' . $path; }} }}
if ( ! function_exists( 'site_url' ) ) {{ function site_url( $path = '' ) {{ return 'https://site.test' . $path; }} }}
if ( ! function_exists( 'is_rtl' ) ) {{ function is_rtl() {{ return false; }} }}
if ( ! function_exists( 'is_multisite' ) ) {{ function is_multisite() {{ return false; }} }}
if ( ! function_exists( 'wp_timezone_string' ) ) {{ function wp_timezone_string() {{ return 'UTC'; }} }}
if ( ! function_exists( 'wp_generate_uuid4' ) ) {{ function wp_generate_uuid4() {{ return uniqid( '', true ); }} }}
if ( ! function_exists( 'user_can' ) ) {{ function user_can( $user, $cap ) {{ return 7 === (int) $user && 'read' === $cap; }} }}
if ( ! function_exists( 'current_user_can' ) ) {{ function current_user_can( $cap ) {{ return 'read' === $cap; }} }}
$GLOBALS['probe_options'] = [ 'date_format' => 'Y-m-d', 'time_format' => 'H:i', 'start_of_week' => '1' ];
if ( ! function_exists( 'get_option' ) ) {{ function get_option( $name, $default = false ) {{ return $GLOBALS['probe_options'][ $name ] ?? $default; }} }}
if ( ! function_exists( 'update_option' ) ) {{ function update_option( $name, $value, $autoload = null ) {{ $GLOBALS['probe_options'][ $name ] = $value; return true; }} }}
do_action( 'admin_menu', '' );
do_action( 'init' );
$server   = new WP_REST_Server();
$request  = new WP_REST_Request( 'GET', '{route}' );
$response = $server->dispatch( $request );
echo json_encode( [ 'status' => $response->get_status(), 'data' => $response->get_data() ] );
"#
    )
}

async fn dispatch(env: &[(String, String)], route: &str) -> serde_json::Value {
    let dir = tempfile::tempdir().unwrap();
    let app = support::release(dir.path(), "app", &probe(route));
    let mut worker = support::spawn(dir.path(), &app, None, env);
    worker.ready().await;
    let answer = worker.get(&app.join("index.php"), "/").await;
    serde_json::from_str(answer.body())
        .unwrap_or_else(|_| panic!("{}\n{}", answer.stdout, worker.stderr_text()))
}

/// The router names the journal only where it can work: the admin API's worker without a database does not register
/// it, so `features` holds only `live`. (With a database the route is registered, as the MySQL tests above show, and
/// the router lists it as `journal`: the shell's router test pins that.)
#[tokio::test(flavor = "current_thread")]
async fn router_features_omit_journal_without_a_database() {
    let got = dispatch(&[admin_role()], "/ss-admin-api/v1/router").await;
    assert_eq!(got["status"], 200, "{got}");
    assert_eq!(
        got["data"]["features"],
        serde_json::json!(["live"]),
        "{got}"
    );
}

#[tokio::test(flavor = "current_thread")]
async fn journal_hidden_on_public_worker() {
    let got = dispatch(&[], "/ss-admin-api/v1/journal").await;
    assert_eq!(got["status"], 404, "{got}");
    assert_eq!(got["data"]["code"], "rest_no_route", "{got}");
    // Nor does the admin API's worker without a database: with no store the journal is not registered.
    let got = dispatch(&[admin_role()], "/ss-admin-api/v1/journal").await;
    assert_eq!(got["status"], 404, "{got}");
    assert_eq!(got["data"]["code"], "rest_no_route", "{got}");
}

//! The content routes through the admin API worker, end to end: the Rust route, the PHP helpers it reads
//! (`$_FILES`), and what it leaves of the request.

mod support;

/// WordPress's REST request and response classes (the REST crate's test copies), a signed-in user 7 whose
/// capabilities are `$GLOBALS['probe_caps']`, the few WordPress functions the route calls as stand-ins, then `$body`
/// (PHP that dispatches and echoes).
fn script(body: &str) -> String {
    let wordpress = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../speedyspec-rest-php/tests/wordpress");
    let requires: String = [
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
    .collect();
    format!(
        r#"<?php
{requires}
if ( ! function_exists( 'absint' ) ) {{ function absint( $maybeint ) {{ return abs( (int) $maybeint ); }} }}
if ( ! function_exists( 'wp_is_json_media_type' ) ) {{ function wp_is_json_media_type( $media_type ) {{ return 'application/json' === $media_type; }} }}
function is_user_logged_in() {{ return true; }}
function get_current_user_id() {{ return 7; }}
if ( ! function_exists( 'is_wp_error' ) ) {{ function is_wp_error( $thing ) {{ return $thing instanceof WP_Error; }} }}
if ( ! function_exists( '__' ) ) {{ function __( $text, $domain = 'default' ) {{ return $text; }} }}
if ( ! function_exists( 'wp_strip_all_tags' ) ) {{ function wp_strip_all_tags( $text ) {{ return trim( strip_tags( $text ) ); }} }}
$GLOBALS['probe_caps'] = [];
if ( ! function_exists( 'user_can' ) ) {{ function user_can( $user, $cap ) {{ return 7 === (int) $user && in_array( $cap, $GLOBALS['probe_caps'], true ); }} }}
if ( ! function_exists( 'current_user_can' ) ) {{ function current_user_can( $cap ) {{ return in_array( $cap, $GLOBALS['probe_caps'], true ); }} }}
do_action( 'init' );
$server = new WP_REST_Server();
function probe_upload( $server ) {{
    $request = new WP_REST_Request( 'POST', '/ss-admin-api/v1/media/upload' );
    $request->set_body_params( $_POST );
    $request->set_file_params( $_FILES );
    $response = $server->dispatch( $request );
    return [ 'status' => $response->get_status(), 'data' => $response->get_data() ];
}}
{body}
"#
    )
}

/// `media/upload` keeps the multipart `$_POST` and `$_FILES` (no write scope empties them), reads the file's name
/// from `$_FILES` (a multi-file field's array of names is none), refuses a user who may not upload with the upload's
/// failure, and answers 501 `uploads` while no upload area is bound, before the file is stored.
///
/// The posted field reaching a `wp_handle_upload_prefilter` callback is observed in admin-php's harness
/// (`die_capture_until_prefilters`): no `Uploads` is bound in the runtime yet, so the route stops at its 501 here.
#[tokio::test(flavor = "current_thread")]
async fn media_upload_keeps_post_and_files() {
    let body = r#"
$_POST  = [ 'post_id' => '5', 'acme_field' => 'kept' ];
$_FILES = [ 'async-upload' => [ 'name' => 'a.png', 'type' => 'image/png', 'tmp_name' => '/tmp/none', 'error' => 0, 'size' => 3 ] ];
$sent   = serialize( [ $_POST, $_FILES ] );
$out    = [];

$out['refused'] = probe_upload( $server );
$out['refused_kept'] = serialize( [ $_POST, $_FILES ] ) === $sent;

$_FILES['async-upload']['name'] = [ 'a.png', 'b.png' ];
$out['many'] = probe_upload( $server );
$_FILES['async-upload']['name'] = 'a.png';

$GLOBALS['probe_caps'] = [ 'upload_files' ];
$out['unbound'] = probe_upload( $server );
$out['unbound_kept'] = serialize( [ $_POST, $_FILES ] ) === $sent;
echo json_encode( $out );
"#;
    let dir = tempfile::tempdir().unwrap();
    let app = support::release(dir.path(), "app", &script(body));
    let env = [("SPEEDYSPEC_APP_ROLE".to_owned(), "admin-api".to_owned())];
    let mut worker = support::spawn(dir.path(), &app, None, &env);
    worker.ready().await;
    let answer = worker.get(&app.join("index.php"), "/").await;
    let got: serde_json::Value = serde_json::from_str(answer.body())
        .unwrap_or_else(|_| panic!("{}\n{}", answer.stdout, worker.stderr_text()));

    let failed = |status: u16, name: &str, detail: &str| {
        serde_json::json!({
            "status": status,
            "data": {
                "code": "upload_failed",
                "message": format!("\u{201c}{name}\u{201d} has failed to upload."),
                "data": { "status": status, "detail": detail },
            },
        })
    };
    let refused = "Sorry, you are not allowed to upload files.";
    assert_eq!(got["refused"], failed(403, "a.png", refused), "{got}");
    assert_eq!(got["refused_kept"], true, "{got}");
    assert_eq!(got["many"], failed(403, "", refused), "{got}");
    assert_eq!(got["unbound"]["status"], 501, "{got}");
    assert_eq!(
        got["unbound"]["data"]["code"], "ss_admin_unavailable",
        "{got}"
    );
    assert_eq!(got["unbound"]["data"]["data"]["area"], "uploads", "{got}");
    assert_eq!(got["unbound_kept"], true, "{got}");
}

/// An administrator's `manage_links` follows the Link Manager switch, as `map_meta_cap()` maps it in the users area's
/// identity, the one the content routes check through: with `link_manager_enabled` off, `DELETE links/{id}` answers
/// 403 `link_forbidden` before any links port is asked; with it on, the check passes and the route answers 501
/// `links` (no links area is bound in the runtime yet). Needs the test MySQL (`SPEEDYSPEC_TEST_MYSQL_URL`).
#[tokio::test(flavor = "current_thread")]
async fn manage_links_follows_link_manager_enabled() {
    let Some(mut env) = support::mysql_env("adminlinks_") else {
        println!("skip: SPEEDYSPEC_TEST_MYSQL_URL is not set");
        return;
    };
    env.push(("SPEEDYSPEC_APP_ROLE".to_owned(), "admin-api".to_owned()));
    let manifest = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let wordpress = manifest.join("../speedyspec-rest-php/tests/wordpress");
    let requires: String = [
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
    .collect();
    let stubs = manifest.join("tests/fixtures/wordpress-stubs.php");
    let code = format!(
        r#"<?php
require_once {stubs:?};
{requires}
if ( ! function_exists( 'absint' ) ) {{ function absint( $maybeint ) {{ return abs( (int) $maybeint ); }} }}
if ( ! function_exists( 'wp_is_json_media_type' ) ) {{ function wp_is_json_media_type( $media_type ) {{ return 'application/json' === $media_type; }} }}
if ( ! function_exists( 'is_wp_error' ) ) {{ function is_wp_error( $thing ) {{ return $thing instanceof WP_Error; }} }}
if ( ! function_exists( 'wp_strip_all_tags' ) ) {{ function wp_strip_all_tags( $text ) {{ return trim( strip_tags( $text ) ); }} }}
if ( ! function_exists( 'get_locale' ) ) {{ function get_locale() {{ return 'en_US'; }} }}
global $wpdb;
$wpdb->set_prefix( getenv( 'TABLE_PREFIX' ) );
wp_cache_init();
$wpdb->query( "CREATE TABLE IF NOT EXISTS {{$wpdb->options}} (option_id bigint(20) unsigned NOT NULL auto_increment, option_name varchar(191) NOT NULL default '', option_value longtext NOT NULL, autoload varchar(20) NOT NULL default 'yes', PRIMARY KEY (option_id), UNIQUE KEY option_name (option_name), KEY autoload (autoload)) DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_unicode_520_ci" );
$wpdb->query( "CREATE TABLE IF NOT EXISTS {{$wpdb->users}} (ID bigint(20) unsigned NOT NULL auto_increment, user_login varchar(60) NOT NULL default '', user_pass varchar(255) NOT NULL default '', user_nicename varchar(50) NOT NULL default '', user_email varchar(100) NOT NULL default '', user_url varchar(100) NOT NULL default '', user_registered datetime NOT NULL default '0000-00-00 00:00:00', user_activation_key varchar(255) NOT NULL default '', user_status int(11) NOT NULL default '0', display_name varchar(250) NOT NULL default '', PRIMARY KEY (ID), KEY user_login_key (user_login), KEY user_nicename (user_nicename), KEY user_email (user_email)) DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_unicode_520_ci" );
$wpdb->query( "CREATE TABLE IF NOT EXISTS {{$wpdb->usermeta}} (umeta_id bigint(20) unsigned NOT NULL auto_increment, user_id bigint(20) unsigned NOT NULL default '0', meta_key varchar(255) default NULL, meta_value longtext, PRIMARY KEY (umeta_id), KEY user_id (user_id), KEY meta_key (meta_key(191))) DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_unicode_520_ci" );
$wpdb->query( "DELETE FROM {{$wpdb->users}}" );
$wpdb->query( "DELETE FROM {{$wpdb->usermeta}}" );
$wpdb->insert( $wpdb->users, array( 'ID' => 1, 'user_login' => 'admin', 'user_nicename' => 'admin', 'user_email' => 'admin@example.org', 'user_registered' => '2026-01-01 00:00:00', 'display_name' => 'Admin' ) );
$wpdb->insert( $wpdb->usermeta, array( 'user_id' => 1, 'meta_key' => $wpdb->prefix . 'capabilities', 'meta_value' => serialize( array( 'administrator' => true ) ) ) );
delete_option( $wpdb->prefix . 'user_roles' );
add_role( 'administrator', 'Administrator', array( 'manage_links' => true, 'manage_options' => true ) );
function links_probe_current_user( $user_id ) {{ return 1; }}
add_filter( 'determine_current_user', 'links_probe_current_user' );
$GLOBALS['current_user'] = null;
do_action( 'init' );
$server = new WP_REST_Server();
function links_probe_delete( $server ) {{
    $response = $server->dispatch( new WP_REST_Request( 'DELETE', '/ss-admin-api/v1/links/5' ) );
    return [ 'status' => $response->get_status(), 'data' => $response->get_data() ];
}}
$out = [];
update_option( 'link_manager_enabled', 0 );
$out['off'] = links_probe_delete( $server );
update_option( 'link_manager_enabled', 1 );
$out['on'] = links_probe_delete( $server );
echo json_encode( $out );
"#
    );
    let dir = tempfile::tempdir().unwrap();
    let app = support::release(dir.path(), "app", &code);
    let mut worker = support::spawn(dir.path(), &app, None, &env);
    worker.ready().await;
    let answer = worker.get(&app.join("index.php"), "/").await;
    let got: serde_json::Value = serde_json::from_str(answer.body())
        .unwrap_or_else(|_| panic!("{}\n{}", answer.stdout, worker.stderr_text()));

    assert_eq!(
        got["off"],
        serde_json::json!({
            "status": 403,
            "data": {
                "code": "link_forbidden",
                "message": "Sorry, you are not allowed to edit the links for this site.",
                "data": { "status": 403 },
            },
        }),
        "{got}"
    );
    assert_eq!(got["on"]["status"], 501, "{got}");
    assert_eq!(got["on"]["data"]["code"], "ss_admin_unavailable", "{got}");
    assert_eq!(got["on"]["data"]["data"]["area"], "links", "{got}");
}

/// Every Dashboard route sets the admin context flags first, as `wp_admin_maybe_define_admin_context()` does: on a
/// multisite, `context=network` makes `is_network_admin()` true (`WP_NETWORK_ADMIN`), `context=user`
/// `is_user_admin()` (`WP_USER_ADMIN`), no context `is_blog_admin()` (`WP_BLOG_ADMIN`); a `WP_BLOG_ADMIN` a plugin
/// defined first is kept. Each case is its own request (constants live for one). The three Dashboards are registered,
/// so `GET dashboard` passes its check and answers 200; no lane binds the dashboard setup or the screens in the
/// worker yet, so it answers the default data with `dashboard` unavailable (after the controller's `wp_parse_str`
/// filter, stubbed here as WordPress defines it), enters no screen, and the flags are read
/// after the dispatch rather than in a `current_screen` callback.
#[tokio::test(flavor = "current_thread")]
async fn dashboard_admin_context_flags() {
    let body = r#"
if ( ! function_exists( 'is_multisite' ) ) { function is_multisite() { return true; } }
if ( ! function_exists( 'admin_url' ) ) { function admin_url( $path = '' ) { return 'http://x.test/wp-admin/' . $path; } }
if ( ! function_exists( 'wp_parse_str' ) ) { function wp_parse_str( $input, &$result ) { parse_str( (string) $input, $result ); $result = apply_filters( 'wp_parse_str', $result ); } }
$GLOBALS['probe_caps'] = [ 'read', 'manage_network', 'exist' ];
$GLOBALS['parsed'] = [];
function probe_parsed( $result ) { $GLOBALS['parsed'][] = $result; return $result; }
add_filter( 'wp_parse_str', 'probe_parsed' );
foreach ( [ 'index.php' => 'read', 'network/index.php' => 'manage_network', 'user/index.php' => 'exist' ] as $path => $cap ) {
    register_admin_page( $path, [ 'title' => 'Dashboard', 'capability' => $cap, 'component' => 'core/dashboard' ] );
}
$case = isset( $_GET['case'] ) ? $_GET['case'] : '';
if ( 'preset' === $case ) {
    define( 'WP_BLOG_ADMIN', false );
}
$request = new WP_REST_Request( 'GET', '/ss-admin-api/v1/dashboard' );
if ( 'network' === $case || 'user' === $case ) {
    $request->set_query_params( [ 'context' => $case ] );
} else {
    $request->set_query_params( [ 'path' => 'index.php?n[]=1&welcome=1' ] );
}
$response = $server->dispatch( $request );
$data = $response->get_data();
echo json_encode( [
    'status'           => $response->get_status(),
    'unavailable'      => is_array( $data ) && isset( $data['unavailable'] ) ? $data['unavailable'] : null,
    'parsed'           => $GLOBALS['parsed'],
    'is_admin'         => defined( 'WP_ADMIN' ) && WP_ADMIN,
    'is_network_admin' => defined( 'WP_NETWORK_ADMIN' ) && WP_NETWORK_ADMIN,
    'is_user_admin'    => defined( 'WP_USER_ADMIN' ) && WP_USER_ADMIN,
    'is_blog_admin'    => defined( 'WP_BLOG_ADMIN' ) && WP_BLOG_ADMIN,
] );
"#;
    let dir = tempfile::tempdir().unwrap();
    let app = support::release(dir.path(), "app", &script(body));
    let env = [("SPEEDYSPEC_APP_ROLE".to_owned(), "admin-api".to_owned())];
    let mut worker = support::spawn(dir.path(), &app, None, &env);
    worker.ready().await;
    let mut got = serde_json::Map::new();
    for case in ["network", "user", "none", "preset"] {
        let query = format!("case={case}");
        let answer = worker
            .get_with(
                &app.join("index.php"),
                &format!("/?{query}"),
                &[("QUERY_STRING", &query)],
            )
            .await;
        let value: serde_json::Value = serde_json::from_str(answer.body())
            .unwrap_or_else(|_| panic!("{case}: {}\n{}", answer.stdout, worker.stderr_text()));
        got.insert(case.to_owned(), value);
    }
    let flags = |network: bool, user: bool, blog: bool| {
        serde_json::json!({
            "is_admin": true,
            "is_network_admin": network,
            "is_user_admin": user,
            "is_blog_admin": blog,
        })
    };
    for (case, want) in [
        ("network", flags(true, false, false)),
        ("user", flags(false, true, false)),
        ("none", flags(false, false, true)),
        ("preset", flags(false, false, false)),
    ] {
        let mut seen = got[case].clone();
        let status = seen
            .as_object_mut()
            .and_then(|o| o.remove("status"))
            .unwrap_or_default();
        let unavailable = seen
            .as_object_mut()
            .and_then(|o| o.remove("unavailable"))
            .unwrap_or_default();
        // The controller's `wp_parse_str()` ran once, on the path's query, before the unbound Dashboard's answer.
        let parsed = seen
            .as_object_mut()
            .and_then(|o| o.remove("parsed"))
            .unwrap_or_default();
        let want_parsed = if case == "network" || case == "user" {
            serde_json::json!([[]])
        } else {
            serde_json::json!([{"n": ["1"], "welcome": "1"}])
        };
        assert_eq!(parsed, want_parsed, "{case}: {got:?}");
        assert_eq!(seen, want, "{case} (status {status}): {got:?}");
        assert_eq!(status, 200, "{case}: {got:?}");
        assert_eq!(
            unavailable,
            serde_json::json!(["dashboard"]),
            "{case}: {got:?}"
        );
    }
}

/// The unbound Dashboard answers the reference's defaults (`wp_admin_get_dashboard()`, dashboard-page.php:87-102):
/// `layout.contexts`, `boxes`, `widgets`, `pluginWidgets` and `help` are `(object) array()`, so `{}` once encoded
/// (lists stay `[]`). `assets.ajaxurl` is `_wp_admin_root_relative( admin_url( 'admin-ajax.php' ) )['url']` under
/// Ruling R5 as Jacob amended it (2026-12-10): root-relative when the admin base (`X-SS-Admin-Base`) is on the site's
/// origin or when there is none (the admin is then the site's own `/wp-admin/`), as the reference makes it, and
/// absolute when the base is on another origin.
#[tokio::test(flavor = "current_thread")]
async fn dashboard_unbound_defaults_are_objects() {
    let body = r#"
if ( ! function_exists( 'site_url' ) ) { function site_url( $path = '' ) { return 'http://x.test/' . ltrim( $path, '/' ); } }
if ( ! function_exists( 'home_url' ) ) { function home_url( $path = '' ) { return 'http://x.test/' . ltrim( $path, '/' ); } }
if ( ! function_exists( 'admin_url' ) ) { function admin_url( $path = '' ) { return apply_filters( 'admin_url', 'http://x.test/wp-admin/' . $path, $path, null, null ); } }
if ( ! function_exists( 'wp_parse_url' ) ) { function wp_parse_url( $url, $component = -1 ) { return parse_url( $url, $component ); } }
$GLOBALS['probe_caps'] = [ 'read' ];
register_admin_page( 'index.php', [ 'title' => 'Dashboard', 'capability' => 'read', 'component' => 'core/dashboard' ] );
$response = $server->dispatch( new WP_REST_Request( 'GET', '/ss-admin-api/v1/dashboard' ) );
echo json_encode( [ 'status' => $response->get_status(), 'data' => $response->get_data() ] );
"#;
    let dir = tempfile::tempdir().unwrap();
    let app = support::release(dir.path(), "app", &script(body));
    let env = [
        ("SPEEDYSPEC_APP_ROLE".to_owned(), "admin-api".to_owned()),
        (
            "SPEEDYSPEC_ADMIN_ORIGINS".to_owned(),
            "http://x.test,http://admin.test".to_owned(),
        ),
    ];
    let mut worker = support::spawn(dir.path(), &app, None, &env);
    worker.ready().await;
    for (base, ajaxurl) in [
        (Some("http://x.test/wp-admin/"), "/wp-admin/admin-ajax.php"),
        (None, "/wp-admin/admin-ajax.php"),
        (
            Some("http://admin.test/app/"),
            "http://x.test/wp-admin/admin-ajax.php",
        ),
    ] {
        let extra: Vec<(&str, &str)> = base
            .map(|b| ("HTTP_X_SS_ADMIN_BASE", b))
            .into_iter()
            .collect();
        let answer = worker.get_with(&app.join("index.php"), "/", &extra).await;
        let got: serde_json::Value = serde_json::from_str(answer.body())
            .unwrap_or_else(|_| panic!("{}\n{}", answer.stdout, worker.stderr_text()));
        assert_eq!(got["status"], 200, "{got}");
        let data = &got["data"];
        assert_eq!(
            data["unavailable"],
            serde_json::json!(["dashboard"]),
            "{got}"
        );
        for pointer in [
            "/layout/contexts",
            "/boxes",
            "/widgets",
            "/pluginWidgets",
            "/help",
        ] {
            assert_eq!(
                data.pointer(pointer),
                Some(&serde_json::json!({})),
                "{pointer}: {got}"
            );
        }
        assert_eq!(data["columnChoices"], serde_json::json!([]), "{got}");
        assert_eq!(data["assets"]["scripts"], serde_json::json!([]), "{got}");
        assert_eq!(data["assets"]["ajaxurl"], ajaxurl, "{base:?}: {got}");
    }
}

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

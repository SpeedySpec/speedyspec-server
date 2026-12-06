//! The admin shell's PHP edge: several `Set-Cookie` lines sent through [`PhpResponseCookies`] are all served (none
//! replaces another), and no `ss-admin-api/v1` route keeps `allow_batch` after `rest_endpoints`.

use std::cell::RefCell;

use speedyspec_admin_php::{
    AdminArea, AdminHosting, PhpResponseCookies, PhpShellHelpers, PhpShellHooks,
};
use speedyspec_admin_shell::{ResponseCookies, ShellFailure, ShellHelpers, ShellHooks};
use speedyspec_operation_contracts::Value;
use speedyspec_php::{NativeArea, Php};
use speedyspec_wp_users_contracts::UserId;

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

/// Filters that throw, die and pass, and a `home_url()` whose filter a case makes throw.
const FAILING: &str = r#"
if ( ! function_exists( '_default_wp_die_handler' ) ) { function _default_wp_die_handler( $m, $t = '', $a = array() ) { echo 'died'; } }
if ( ! function_exists( 'wp_die' ) ) {
    function wp_die( $message = '', $title = '', $args = array() ) {
        $handler = apply_filters( 'wp_die_handler', '_default_wp_die_handler' );
        call_user_func( $handler, $message, $title, $args );
        die();
    }
}
if ( ! function_exists( 'get_userdata' ) ) { function get_userdata( $id ) { return (object) array( 'ID' => $id ); } }
if ( ! function_exists( 'home_url' ) ) { function home_url( $path = '' ) { return apply_filters( 'home_url', 'http://x.test/' . $path ); } }
function probe_throw( $v ) { throw new RuntimeException( 'boom' ); }
function probe_die( $v ) { wp_die( 'Not <b>today</b>.', '', array( 'response' => 403 ) ); }
function probe_user( $v, $requested, $user ) { return $v . '|' . $requested . '|' . ( is_object( $user ) ? $user->ID : 'none' ); }
add_filter( 'probe_throw', 'probe_throw' );
add_filter( 'probe_die', 'probe_die' );
add_filter( 'probe_user', 'probe_user', 10, 3 );
"#;

pub fn shell_hooks_surface_throws_and_dies(php: &Php, _: &AdminArea) -> Result<(), String> {
    php.eval("shell-failing", FAILING)
        .map_err(|e| e.to_string())?;
    let hooks = PhpShellHooks;
    let thrown = hooks.apply_filters("probe_throw", &[Value::from("x")]);
    let died = hooks.apply_filters("probe_die", &[Value::Int(5)]);
    let passed = hooks.apply_filters_with_user(
        "probe_user",
        &[Value::from("a"), Value::from("b")],
        UserId(7),
    );
    let helpers = PhpShellHelpers::new(AdminHosting::default());
    let home = helpers.home_url("x");
    let fine = helpers.take_failure();
    php.eval(
        "shell-failing-home",
        "add_filter( 'home_url', 'probe_throw' );",
    )
    .map_err(|e| e.to_string())?;
    let broken = helpers.home_url("x");
    let failure = helpers.take_failure();
    let again = helpers.take_failure();
    reset(php)?;
    check(matches!(thrown, Err(ShellFailure::Thrown { .. })), || {
        format!("a throwing filter: {thrown:?}")
    })?;
    check(
        died == Err(ShellFailure::Died {
            message: "Not <b>today</b>.".into(),
            status: 403,
        }),
        || format!("a dying filter: {died:?}"),
    )?;
    check(passed == Ok(Value::from("a|b|7")), || {
        format!("the user given: {passed:?}")
    })?;
    check(home == "http://x.test/x" && fine.is_none(), || {
        format!("{home} {fine:?}")
    })?;
    check(
        broken.is_empty()
            && matches!(failure, Some(ShellFailure::Thrown { .. }))
            && again.is_none(),
        || format!("a throwing helper: {broken:?} {failure:?} {again:?}"),
    )
}

/// The screen preferences' helpers in PHP: `sanitize_key()` with its filter, the user option name from
/// `$wpdb->get_blog_prefix()`, and the registered post types' and taxonomies' names.
pub fn screen_preference_helpers(php: &Php, _: &AdminArea) -> Result<(), String> {
    php.eval(
        "shell-screen-preferences",
        r#"
        if ( ! function_exists( 'sanitize_key' ) ) {
            function sanitize_key( $key ) {
                $raw = $key;
                $key = preg_replace( '/[^a-z0-9_\-]/', '', strtolower( $key ) );
                return apply_filters( 'sanitize_key', $key, $raw );
            }
        }
        $GLOBALS['wpdb'] = new class { public function get_blog_prefix() { return 'wp_3_'; } };
        test_post_type( 'book' );
        test_taxonomy( 'genre', array( 'book' ) );
        "#,
    )
    .map_err(|e| e.to_string())?;
    let helpers = PhpShellHelpers::new(AdminHosting::default());
    let key = helpers.sanitize_key("Edit-Post_x y");
    let option = helpers.user_option_name("meta_box_reordering");
    let post_types = helpers.post_types();
    let taxonomies = helpers.taxonomies();
    let fine = helpers.take_failure();
    php.eval("shell-failing", FAILING)
        .map_err(|e| e.to_string())?;
    php.eval(
        "shell-screen-preferences-die",
        "add_filter( 'sanitize_key', 'probe_die' );",
    )
    .map_err(|e| e.to_string())?;
    let refused = helpers.sanitize_key("x");
    let failure = helpers.take_failure();
    reset(php)?;
    check(key == "edit-post_xy", || format!("sanitize_key: {key}"))?;
    check(option == "wp_3_meta_box_reordering", || {
        format!("user option name: {option}")
    })?;
    check(post_types == ["book"] && taxonomies == ["genre"], || {
        format!("{post_types:?} {taxonomies:?}")
    })?;
    check(fine.is_none(), || format!("{fine:?}"))?;
    check(
        refused.is_empty() && matches!(failure, Some(ShellFailure::Died { status: 403, .. })),
        || format!("a dying sanitize_key filter: {refused:?} {failure:?}"),
    )
}

/// The translations route's helpers: `WP_LANG_DIR`, the theme directories, `rest_url()`, and a script's translations
/// read with `determine_locale()` answering the requested locale only while they are read (the filter is removed
/// after).
pub fn translation_helpers(php: &Php, _: &AdminArea) -> Result<(), String> {
    php.eval(
        "shell-translations",
        r#"
        if ( ! defined( 'WP_LANG_DIR' ) ) { define( 'WP_LANG_DIR', '/wp/lang' ); }
        if ( ! function_exists( 'get_template_directory' ) ) { function get_template_directory() { return '/wp/themes/parent'; } }
        if ( ! function_exists( 'get_stylesheet_directory' ) ) { function get_stylesheet_directory() { return '/wp/themes/child'; } }
        if ( ! function_exists( 'rest_url' ) ) { function rest_url() { return 'https://site.test/wp-json/'; } }
        if ( ! function_exists( 'determine_locale' ) ) {
            function determine_locale() {
                $locale = apply_filters( 'pre_determine_locale', null );
                return $locale ? $locale : 'en_US';
            }
        }
        if ( ! function_exists( '_load_script_textdomain_from_src' ) ) {
            function _load_script_textdomain_from_src( $handle, $src, $domain, $path, $is_module ) {
                if ( 'none' === $handle ) {
                    return false;
                }
                return json_encode( array( determine_locale(), $handle, $src, $domain, $path, $is_module ) );
            }
        }
        "#,
    )
    .map_err(|e| e.to_string())?;
    let helpers = PhpShellHelpers::new(AdminHosting::default());
    let json = helpers.script_textdomain(
        "acme-editor",
        "https://site.test/a.js",
        "acme",
        "/srv/l",
        "es_ES",
    );
    let none = helpers.script_textdomain("none", "https://site.test/a.js", "acme", "", "es_ES");
    let after = php
        .eval("shell-translations-after", "return determine_locale();")
        .map_err(|e| e.to_string())?;
    let dirs = (
        helpers.lang_dir(),
        helpers.template_directory(),
        helpers.stylesheet_directory(),
        helpers.rest_url(),
    );
    let failure = helpers.take_failure();
    reset(php)?;
    check(
        json.as_deref()
            == Some(
                r#"["es_ES","acme-editor","https:\/\/site.test\/a.js","acme","\/srv\/l",false]"#,
            ),
        || format!("script translations: {json:?}"),
    )?;
    check(none.is_none(), || format!("false: {none:?}"))?;
    check(
        matches!(&after, speedyspec_hooks::Value::Str(s) if s == "en_US"),
        || format!("the locale after: {after:?}"),
    )?;
    check(
        dirs == (
            "/wp/lang".to_owned(),
            "/wp/themes/parent".to_owned(),
            "/wp/themes/child".to_owned(),
            "https://site.test/wp-json/".to_owned(),
        ),
        || format!("{dirs:?}"),
    )?;
    check(failure.is_none(), || format!("{failure:?}"))
}

/// [`PhpMetadata`] through WordPress's own meta functions (faked here): a write slashed for `update_metadata()`, read
/// back unslashed, an array kept with its keys, and `get_metadata_raw()`'s `null` as none.
pub fn php_metadata_through_wordpress(php: &Php, _: &AdminArea) -> Result<(), String> {
    use speedyspec_admin_php::PhpMetadata;
    use speedyspec_php_serialize::{PhpKey, PhpValue};
    use speedyspec_wp_meta_contracts::{MetaKey, MetaType, Metadata, ObjectId, UpdateOutcome};

    php.eval(
        "shell-metadata",
        r#"
        if ( ! function_exists( 'update_metadata' ) ) {
            function update_metadata( $type, $id, $key, $value, $prev = '' ) {
                $GLOBALS['test_meta'][ $type ][ $id ][ $key ] = stripslashes_deep( $value );
                return true;
            }
            function get_metadata( $type, $id, $key = '', $single = false ) {
                $value = $GLOBALS['test_meta'][ $type ][ $id ][ $key ] ?? null;
                return null === $value ? ( $single ? '' : array() ) : ( $single ? $value : array( $value ) );
            }
            function get_metadata_raw( $type, $id, $key = '', $single = false ) {
                return $GLOBALS['test_meta'][ $type ][ $id ][ $key ] ?? null;
            }
            function metadata_exists( $type, $id, $key ) {
                return isset( $GLOBALS['test_meta'][ $type ][ $id ][ $key ] );
            }
        }
        if ( ! function_exists( 'stripslashes_deep' ) ) {
            function stripslashes_deep( $value ) {
                return is_array( $value ) ? array_map( 'stripslashes_deep', $value ) : ( is_string( $value ) ? stripslashes( $value ) : $value );
            }
        }
        $GLOBALS['test_meta'] = array();
        "#,
    )
    .map_err(|e| e.to_string())?;
    let meta = PhpMetadata;
    let user = MetaType::new("user").unwrap();
    let key = MetaKey::from("closedpostboxes_dashboard");
    let stored = PhpValue::Array(vec![
        (PhpKey::Int(0), PhpValue::Str(b"it\\'s".to_vec())),
        (PhpKey::Int(2), PhpValue::Str(b"b".to_vec())),
    ]);
    let updated = meta
        .update(&user, ObjectId(7), &key, stored, None)
        .map_err(|e| e.to_string())?;
    let read = meta
        .get(&user, ObjectId(7), Some(&key), true)
        .map_err(|e| e.to_string())?;
    let exists = meta
        .exists(&user, ObjectId(7), &key)
        .map_err(|e| e.to_string())?;
    let missing = meta
        .get_raw(&user, ObjectId(8), Some(&key), true)
        .map_err(|e| e.to_string())?;
    reset(php)?;
    check(updated == UpdateOutcome::Updated, || format!("{updated:?}"))?;
    check(
        read == PhpValue::Array(vec![
            (PhpKey::Int(0), PhpValue::Str(b"it's".to_vec())),
            (PhpKey::Int(2), PhpValue::Str(b"b".to_vec())),
        ]),
        || format!("read back: {read:?}"),
    )?;
    check(exists && missing.is_none(), || {
        format!("{exists} {missing:?}")
    })
}

/// `now()`: the admin clock's second when one is given (inside a journal replay, the entry's as-of time), else PHP's
/// `time()`.
pub fn now_reads_the_admin_clock(_: &Php, _: &AdminArea) -> Result<(), String> {
    struct AsOf;
    impl speedyspec_admin_journal_contracts::AdminClock for AsOf {
        fn now_ms(&self) -> i64 {
            1_796_284_800_999
        }
        fn as_of_ms(&self) -> Option<i64> {
            Some(1_796_284_800_999)
        }
    }
    let seconds = || {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_secs() as i64)
    };
    let clocked = PhpShellHelpers::new(AdminHosting::default()).with_clock(std::rc::Rc::new(AsOf));
    let before = seconds();
    let system = PhpShellHelpers::new(AdminHosting::default()).now();
    let after = seconds();
    check(clocked.now() == 1_796_284_800, || {
        format!("the clock's second: {}", clocked.now())
    })?;
    check((before..=after).contains(&system), || {
        format!("time(): {system} outside {before}..={after}")
    })
}

//! Sessions and sign-in, native, in a worker with the password area bound, over the prepared release with
//! `compat/users-auth`' fixture loaded: the pluggables, the user.php functions and the session token classes have
//! WordPress 7.2-RC2's shape and come from the area's files; a `session_token_manager` subclass's storage is what
//! the final methods and the Rust rules reach; `determine_current_user` runs in RC2's order with the admin's bearer
//! after the cookie callbacks; a REST request signed in by cookie needs its nonce (owner decision 4); the admin's
//! carrier cookie signs nobody in; `Authentication` captures its cookies instead of sending them; an application
//! password's session fails closed while `WP_Application_Passwords` isn't declared; the cookie constants are per
//! request; the `Set-Cookie` line matches PHP's own; a PHP-bound `AuthCookieValidator` is what `wp_signon()` and
//! `determine_current_user` reach; the sign-in's outside calls are bound to real code, never the contracts'
//! neutral defaults; and a shim that fails to install is logged.
//!
//! No assertion message, log line or failure detail here holds a token, a cookie value, an HMAC, a password, a hash
//! or a `Set-Cookie` line: a check that compares one reports only whether it matched. PHP boots once per process
//! (`harness = false`); each case is a request.
//!
//! Needs MySQL (`SPEEDYSPEC_TEST_MYSQL_URL`); without it the test reports that it was skipped.

mod support;

use std::rc::Rc;

use sha2::{Digest, Sha256};
use speedyspec_php::Php;
use speedyspec_php_ext::Value;
use speedyspec_php_serialize::{PhpKey, PhpValue};
use speedyspec_secrets_contracts::{
    SECRETS_STORE, Scope, Secret, SecretName, SecretsError, SecretsStore, Zeroizing,
};
use speedyspec_wp_users::set_cookie_line;
use speedyspec_wp_users_contracts::{
    AUTHENTICATION, Authentication, Credentials, SESSION_MANAGER, SessionManager, SetCookie,
    USER_SESSIONS, UserError, UserId, UserSessions,
};

/// The fixture's administrator's id, as PHP code.
const ADMIN: &str = "speedyspec_compat_auth_user('admin')";

/// What every case runs after the fixture: `compat_users_auth_begin()` (the keys, `home` and `siteurl`, and the cookie
/// constants, as wp-settings.php defines them) and a `GET` request.
const BEGIN: &str = "compat_users_auth_begin(); $_SERVER['REQUEST_METHOD'] = 'GET'; $_COOKIE = array(); $_POST = array();";

/// The RC2 signatures `functions_are_whole` compares: each parameter's name, `=` and its default as JSON, and a `#`
/// before a `#[\SensitiveParameter]` one.
const SIGNATURES: [(&str, &str); 21] = [
    ("wp_authenticate", "username,#password"),
    ("wp_logout", ""),
    ("wp_validate_auth_cookie", "cookie=\"\",scheme=\"\""),
    (
        "wp_generate_auth_cookie",
        "user_id,expiration,scheme=\"auth\",token=\"\"",
    ),
    ("wp_parse_auth_cookie", "cookie=\"\",scheme=\"\""),
    (
        "wp_set_auth_cookie",
        "user_id,remember=false,secure=\"\",token=\"\"",
    ),
    ("wp_clear_auth_cookie", ""),
    ("auth_redirect", ""),
    ("wp_signon", "credentials=[],secure_cookie=\"\""),
    (
        "wp_authenticate_username_password",
        "user,username,#password",
    ),
    ("wp_authenticate_email_password", "user,email,#password"),
    ("wp_authenticate_cookie", "user,username,#password"),
    ("wp_authenticate_spam_check", "user"),
    ("wp_validate_logged_in_cookie", "user_id"),
    ("wp_get_session_token", ""),
    ("wp_get_all_sessions", ""),
    ("wp_destroy_current_session", ""),
    ("wp_destroy_other_sessions", ""),
    ("wp_destroy_all_sessions", ""),
    ("wp_cookie_constants", ""),
    ("ms_cookie_constants", ""),
];

/// `WP_Session_Tokens`' members as RC2 declares them: `name:modifiers(parameters)`, in declaration order.
const SESSION_TOKENS: &str = "__construct:protected(user_id)|get_instance:final public static(user_id)|\
hash_token:private(token)|get:final public(token)|verify:final public(token)|create:final public(expiration)|\
update:final public(token,session)|destroy:final public(token)|destroy_others:final public(token_to_keep)|\
is_still_valid:final protected(session)|destroy_all:final public()|destroy_all_for_all_users:final public static()|\
get_all:final public()|get_sessions:abstract protected()|get_session:abstract protected(verifier)|\
update_session:abstract protected(verifier,session=null)|destroy_other_sessions:abstract protected(verifier)|\
destroy_all_sessions:abstract protected()|drop_sessions:public static()";

/// `WP_User_Meta_Session_Tokens`' own members as RC2 declares them.
const USER_META_SESSION_TOKENS: &str = "get_sessions:protected()|prepare_session:protected(session)|\
get_session:protected(verifier)|update_session:protected(verifier,session=null)|\
update_sessions:protected(sessions)|destroy_other_sessions:protected(verifier)|destroy_all_sessions:protected()|\
drop_sessions:public static()";

/// PHP that describes a class's own members as [`SESSION_TOKENS`] does.
const DESCRIBE: &str = "$describe = function (string $class): string { $out = array(); \
    foreach ((new ReflectionClass($class))->getMethods() as $m) { if ($m->getDeclaringClass()->getName() !== $class) { continue; } \
        $params = array(); foreach ($m->getParameters() as $p) { $params[] = $p->getName() \
            . ($p->isDefaultValueAvailable() ? '=' . json_encode($p->getDefaultValue()) : ''); } \
        $out[] = $m->getName() . ':' . implode(' ', Reflection::getModifierNames($m->getModifiers())) \
            . '(' . implode(',', $params) . ')'; } \
    return implode('|', $out); };";

fn main() {
    let Some(url) = support::mysql("users_auth") else {
        return;
    };
    let booted = support::boot(&url);
    let php = &booted.php;
    let root = support::prepared();
    let single = format!(
        "{} {BEGIN}",
        support::area_fixture_code("users-auth", &root, false)
    );
    let multi = format!(
        "{} {BEGIN}",
        support::area_fixture_code("users-auth", &root, true)
    );
    let bare = support::area_setup_code("users-auth", &root, false);
    let mut failures = 0;

    functions_are_whole(php, &single, &mut failures);
    subclass_storage_runs(php, &single, &mut failures);
    determine_current_user_order(php, &bare, &mut failures);
    cookie_rest_needs_nonce(php, &single, &root, &mut failures);
    carrier_cookie_never_signs_in(php, &single, &mut failures);
    authentication_captures_cookies(&booted, &single, &mut failures);
    rust_surfaces_use_the_named_manager(&booted, &single, &mut failures);
    php_session_api_reaches_the_bound_store(&booted, &single, &mut failures);
    empty_credentials_never_sign_on(&booted, &single, &mut failures);
    application_password_session_fails_closed_without_class(&booted, &single, &mut failures);
    constants_per_request(php, &bare, &mut failures);
    stand_in_cookie_is_refused(&booted, &bare, &mut failures);
    line_matches_php(php, &mut failures);
    rebinding_a_pluggable(php, &single, &mut failures);
    outside_calls_are_bound(php, &single, &multi, &mut failures);
    install_failure_is_logged(&booted, &mut failures);

    php.restart_request().unwrap();
    support::finish(failures);
}

/// Every declared function's signature is RC2's (`Tests_Pluggable_Signatures`' check: names, defaults and
/// `#[\SensitiveParameter]`), from the area's `auth.php`; the session token classes have RC2's members and modifiers,
/// from `sessions.php`.
fn functions_are_whole(php: &Php, setup: &str, failures: &mut usize) {
    let expected = SIGNATURES
        .iter()
        .map(|(f, sig)| format!("'{f}' => '{}'", sig.replace('\'', "\\'")))
        .collect::<Vec<_>>()
        .join(", ");
    support::yes(
        php,
        setup,
        failures,
        "functions_are_whole",
        &format!(
            "$sig = function (ReflectionFunction $f): string {{ $out = array(); foreach ($f->getParameters() as $p) {{ \
                 $out[] = (array() !== $p->getAttributes('SensitiveParameter') ? '#' : '') . $p->getName() \
                     . ($p->isDefaultValueAvailable() ? '=' . json_encode($p->getDefaultValue()) : ''); }} \
                 return implode(',', $out); }}; \
             foreach (array({expected}) as $f => $want) {{ $r = new ReflectionFunction($f); \
                 if ($sig($r) !== $want || 'speedyspec://wp-users-auth' !== $r->getFileName()) {{ \
                     return 'function ' . $f . ': ' . $sig($r) . ' ' . $r->getFileName(); }} }} \
             {DESCRIBE} \
             $tokens = new ReflectionClass('WP_Session_Tokens'); $meta = new ReflectionClass('WP_User_Meta_Session_Tokens'); \
             if ('speedyspec://wp-users-sessions' !== $tokens->getFileName() || 'speedyspec://wp-users-sessions' !== $meta->getFileName()) {{ \
                 return 'classes from ' . $tokens->getFileName(); }} \
             if (!$tokens->isAbstract() || array() === $tokens->getAttributes('AllowDynamicProperties') \
                 || !$tokens->getProperty('user_id')->isProtected() || $meta->isFinal() || $meta->isAbstract() \
                 || 'WP_Session_Tokens' !== $meta->getParentClass()->getName()) {{ return 'class modifiers'; }} \
             if ({tokens:?} !== $describe('WP_Session_Tokens')) {{ return $describe('WP_Session_Tokens'); }} \
             if ({meta:?} !== $describe('WP_User_Meta_Session_Tokens')) {{ return $describe('WP_User_Meta_Session_Tokens'); }} \
             return true;",
            tokens = SESSION_TOKENS,
            meta = USER_META_SESSION_TOKENS,
        ),
    );
}

/// A `session_token_manager` subclass (the fixture's `SpeedySpec_Compat_Session_Tokens`, which keeps sessions in
/// memory) is the store the final methods, the Rust rules (`wp_generate_auth_cookie()` creating a session,
/// `wp_validate_auth_cookie()` verifying it) and `wp_logout()` reach; `destroy_all_for_all_users()` calls its
/// `drop_sessions()`. WordPress's own `session_tokens` row is never written.
fn subclass_storage_runs(php: &Php, setup: &str, failures: &mut usize) {
    support::yes(
        php,
        setup,
        failures,
        "subclass_storage_runs",
        &format!(
            "add_filter('session_token_manager', fn () => 'SpeedySpec_Compat_Session_Tokens'); $id = {ADMIN}; \
             $m = WP_Session_Tokens::get_instance($id); \
             if (!$m instanceof SpeedySpec_Compat_Session_Tokens) {{ return 'manager ' . get_class($m); }} \
             $token = $m->create(time() + 3600); \
             $store = SpeedySpec_Compat_Session_Tokens::$store[$id] ?? array(); \
             if (43 !== strlen($token) || array(hash('sha256', $token)) !== array_keys($store) || !$m->verify($token) \
                 || $m->verify('nope') || 1 !== count($m->get_all())) {{ return 'final methods'; }} \
             $cookie = wp_generate_auth_cookie($id, time() + 3600, 'logged_in'); \
             if (2 !== count(SpeedySpec_Compat_Session_Tokens::$store[$id])) {{ return 'the rules did not create there'; }} \
             $_COOKIE[LOGGED_IN_COOKIE] = $cookie; \
             if ($id !== wp_validate_auth_cookie('', 'logged_in')) {{ return 'the rules did not verify there'; }} \
             if ('' !== (string) get_user_meta($id, 'session_tokens', true)) {{ return 'wrote session_tokens'; }} \
             wp_set_current_user($id); header_remove(); wp_logout(); \
             $set = array_filter(headers_list(), fn ($h) => str_starts_with($h, 'Set-Cookie:')); header_remove(); \
             if (17 !== count($set) || 1 !== count(SpeedySpec_Compat_Session_Tokens::$store[$id])) {{ return 'logout'; }} \
             WP_Session_Tokens::destroy_all_for_all_users(); \
             return array() === SpeedySpec_Compat_Session_Tokens::$store;"
        ),
    );
}

/// `determine_current_user` in a worker: `wp_validate_auth_cookie` at 10, then `wp_validate_logged_in_cookie` at 20,
/// then the admin's bearer (`_ss_admin_bearer_determine_current_user`, also at 20, added by an area that starts after
/// the users area), so a cookie wins as in WordPress. An earlier truthy answer reaching `wp_validate_auth_cookie` is
/// discarded with `auth_cookie_malformed`.
///
/// Runs without the fixture's own `determine_current_user` lines: the callbacks are the area's.
fn determine_current_user_order(php: &Php, bare: &str, failures: &mut usize) {
    support::postamble(
        "function _ss_admin_bearer_determine_current_user($user) { $GLOBALS['bearer_saw'][] = $user; return $user; } \
         add_filter('determine_current_user', '_ss_admin_bearer_determine_current_user', 20);",
    );
    support::yes(
        php,
        bare,
        failures,
        "determine_current_user_order",
        "foreach (SPEEDYSPEC_COMPAT_AUTH_KEYS as $k => $v) { define($k, $v); } \
         update_option('home', 'http://example.org'); update_option('siteurl', 'http://example.org'); \
         populate_roles(); $id = speedyspec_compat_auth_new_user('admin', 'administrator'); \
         wp_cookie_constants(); $_SERVER['REQUEST_METHOD'] = 'GET'; $_COOKIE = array(); \
         if (10 !== has_filter('determine_current_user', 'wp_validate_auth_cookie') \
             || 20 !== has_filter('determine_current_user', 'wp_validate_logged_in_cookie')) { return 'priorities'; } \
         $malformed = array(); add_action('auth_cookie_malformed', function ($cookie, $scheme) use (&$malformed) { $malformed[] = array($cookie, $scheme); }, 10, 2); \
         $GLOBALS['bearer_saw'] = array(); \
         if (false !== apply_filters('determine_current_user', 999) || array(false) !== $GLOBALS['bearer_saw'] \
             || array(array(999, '')) !== $malformed) { return 'a truthy earlier answer'; } \
         $_COOKIE[LOGGED_IN_COOKIE] = wp_generate_auth_cookie($id, time() + 3600, 'logged_in'); \
         $GLOBALS['bearer_saw'] = array(); \
         return $id === apply_filters('determine_current_user', false) && array($id) === $GLOBALS['bearer_saw'];",
    );
    support::postamble("");
}

/// Owner decision 4: a REST request signed in by cookie demands a `wp_rest` nonce. With rest-api.php loaded, the area
/// wires `rest_cookie_collect_status` (five actions) and `rest_cookie_check_errors` (at 100); no nonce is user 0, a
/// bad one `rest_cookie_invalid_nonce` (403), a good one signs in. Without either function on a REST request, the
/// cookie callbacks answer `false`.
///
/// Each case runs in WordPress's order (review I3): the cookie is validated first, as `WP::init()` does, and
/// `REST_REQUEST` is defined only afterwards, as `rest_api_loaded()` does on `parse_request`; the request is a REST
/// request by its path or its `rest_route`.
fn cookie_rest_needs_nonce(php: &Php, setup: &str, root: &std::path::Path, failures: &mut usize) {
    let rest = format!(
        "require_once {}; wp_cookie_constants(); $_SERVER['REQUEST_URI'] = '/wp-json/wp/v2/users/me'; \
         $GLOBALS['wp_rest_server'] = new class {{ public $sent = array(); public function send_header($k, $v) {{ $this->sent[] = $k; }} }}; \
         $id = {ADMIN}; $_COOKIE[LOGGED_IN_COOKIE] = speedyspec_compat_auth_make_cookie(array('scheme' => 'logged_in')); \
         speedyspec_compat_auth_preset_sessions(array('admin' => array('A' => 3600))); $GLOBALS['current_user'] = null;",
        support::literal(&root.join("wp-includes/rest-api.php").display().to_string())
    );
    for (name, code) in [
        (
            "cookie_rest_needs_nonce: wired",
            "return 10 === has_action('auth_cookie_valid', 'rest_cookie_collect_status') \
                 && 10 === has_action('auth_cookie_malformed', 'rest_cookie_collect_status') \
                 && 10 === has_action('auth_cookie_expired', 'rest_cookie_collect_status') \
                 && 10 === has_action('auth_cookie_bad_username', 'rest_cookie_collect_status') \
                 && 10 === has_action('auth_cookie_bad_hash', 'rest_cookie_collect_status') \
                 && 100 === has_filter('rest_authentication_errors', 'rest_cookie_check_errors');",
        ),
        (
            "cookie_rest_needs_nonce: no nonce is nobody",
            "$before = get_current_user_id(); define('REST_REQUEST', true); \
             $result = apply_filters('rest_authentication_errors', null); \
             return $id === $before && true === $result && 0 === get_current_user_id();",
        ),
        (
            "cookie_rest_needs_nonce: a bad nonce is refused",
            "get_current_user_id(); define('REST_REQUEST', true); $_SERVER['HTTP_X_WP_NONCE'] = 'bad'; \
             $result = apply_filters('rest_authentication_errors', null); unset($_SERVER['HTTP_X_WP_NONCE']); \
             return $result instanceof WP_Error && 'rest_cookie_invalid_nonce' === $result->get_error_code() \
                 && array('status' => 403) === $result->get_error_data();",
        ),
        (
            "cookie_rest_needs_nonce: a good nonce signs in",
            "get_current_user_id(); define('REST_REQUEST', true); $_SERVER['HTTP_X_WP_NONCE'] = wp_create_nonce('wp_rest'); \
             $result = apply_filters('rest_authentication_errors', null); unset($_SERVER['HTTP_X_WP_NONCE']); \
             return true === $result && $id === get_current_user_id() \
                 && array('X-WP-Nonce') === $GLOBALS['wp_rest_server']->sent;",
        ),
    ] {
        support::yes(php, setup, failures, name, &format!("{rest} {code}"));
    }
    // A REST request without rest-api.php: the cookie callbacks sign nobody in, though nothing has defined
    // REST_REQUEST yet (WP::init() validates first). The request says it is one: its path under the REST prefix (with
    // or without index.php, below the home path) or its rest_route. The control, an admin page, signs in.
    for (name, request, home, signs_in) in [
        (
            "undeclared refuses: path",
            "$_SERVER['REQUEST_URI'] = '/wp-json/wp/v2/users/me';",
            "",
            false,
        ),
        (
            "undeclared refuses: index.php path",
            "$_SERVER['REQUEST_URI'] = '/index.php/wp-json/';",
            "",
            false,
        ),
        (
            "undeclared refuses: rest_route",
            "$_SERVER['REQUEST_URI'] = '/?rest_route=/wp/v2/users/me'; $_GET['rest_route'] = '/wp/v2/users/me';",
            "",
            false,
        ),
        (
            "undeclared refuses: below the home path",
            "$_SERVER['REQUEST_URI'] = '/blog/wp-json/wp/v2/users/me';",
            "/blog",
            false,
        ),
        (
            "undeclared control: an admin page",
            "$_SERVER['REQUEST_URI'] = '/wp-admin/';",
            "",
            true,
        ),
        (
            "undeclared control: the prefix outside the home path",
            "$_SERVER['REQUEST_URI'] = '/wp-json/wp/v2/users/me';",
            "/blog",
            true,
        ),
    ] {
        let expect = if signs_in {
            "$id === get_current_user_id() && $id === wp_validate_auth_cookie($cookie, 'logged_in')"
        } else {
            "0 === get_current_user_id() && false === wp_validate_auth_cookie($cookie, 'logged_in') \
             && false === wp_validate_logged_in_cookie(false)"
        };
        support::yes(
            php,
            setup,
            failures,
            &format!("cookie_rest_needs_nonce: {name}"),
            &format!(
                "update_option('home', 'http://example.org{home}'); {request} $id = {ADMIN}; \
                 speedyspec_compat_auth_preset_sessions(array('admin' => array('A' => 3600))); \
                 $cookie = speedyspec_compat_auth_make_cookie(array('scheme' => 'logged_in')); $_COOKIE[LOGGED_IN_COOKIE] = $cookie; \
                 $GLOBALS['current_user'] = null; \
                 return !defined('REST_REQUEST') && function_exists('rest_cookie_check_errors') === false && {expect};"
            ),
        );
    }
}

/// The admin's carrier cookie (`ss_admin_session_*`) signs in nobody inside WordPress, even holding a valid auth or
/// logged-in cookie's value.
fn carrier_cookie_never_signs_in(php: &Php, setup: &str, failures: &mut usize) {
    support::yes(
        php,
        setup,
        failures,
        "carrier_cookie_never_signs_in",
        "speedyspec_compat_auth_preset_sessions(array('admin' => array('A' => 3600))); \
         $_COOKIE = array('ss_admin_session_abc' => speedyspec_compat_auth_make_cookie(array('scheme' => 'logged_in')), \
             'ss_admin_session_auth' => speedyspec_compat_auth_make_cookie(array())); \
         $GLOBALS['current_user'] = null; \
         return 0 === get_current_user_id() && false === apply_filters('determine_current_user', false) \
             && false === wp_validate_auth_cookie('', 'auth') && false === wp_validate_auth_cookie('', 'logged_in');",
    );
}

/// The cookie's value from a `Set-Cookie` line, `rawurldecode`d.
fn line_value(line: &str) -> Vec<u8> {
    let value = line
        .trim_start_matches("Set-Cookie: ")
        .split_once('=')
        .map_or("", |(_, rest)| rest.split(';').next().unwrap_or(""));
    let bytes = value.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && i + 2 < bytes.len()
            && let Ok(b) = u8::from_str_radix(&value[i + 1..i + 3], 16)
        {
            out.push(b);
            i += 3;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    out
}

/// A line with its `Max-Age` taken out, for comparing lines made a second apart.
fn without_max_age(line: &str) -> String {
    line.split("; ")
        .filter(|part| !part.starts_with("Max-Age="))
        .collect::<Vec<_>>()
        .join("; ")
}

/// The sha256 of a session token, lowercase hex: its verifier.
fn verifier_of(token: &[u8]) -> String {
    Sha256::digest(token)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// The session token inside a logged-in cookie's line (`login|expiration|token|hmac`).
fn token_of(line: &str) -> Vec<u8> {
    line_value(line)
        .split(|b| *b == b'|')
        .nth(2)
        .map(<[u8]>::to_vec)
        .unwrap_or_default()
}

/// Review Focus 5: `Authentication::sign_on` with cookies returns exactly RC2's lines (the ones `wp_set_auth_cookie()`
/// sends for the same token), sends none and leaves `headers_list()` empty; without cookies it returns none, and
/// `send_auth_cookies` sees `false` for that call only; `log_out` returns the 17 clearing lines and destroys only the
/// request cookie's session. `NativeUserSessions` works on verifiers.
fn authentication_captures_cookies(booted: &support::Booted, setup: &str, failures: &mut usize) {
    let php = &booted.php;
    let auth = booted
        .container
        .make_port::<dyn Authentication>(AUTHENTICATION);
    let sessions = booted
        .container
        .make_port::<dyn UserSessions>(USER_SESSIONS);
    let (Ok(auth), Ok(sessions)) = (auth, sessions) else {
        support::check(
            failures,
            "authentication_captures_cookies",
            false,
            "Authentication or UserSessions is not bound",
        );
        return;
    };
    let eval = |code: &str| php.eval("speedyspec://users/auth_case", code);
    let int = |code: &str| match eval(code) {
        Ok(Value::Int(i)) => i,
        _ => -1,
    };
    php.restart_request().unwrap();
    if let Err(e) = eval(setup) {
        support::check(failures, "authentication_captures_cookies", false, e);
        return;
    }
    let admin = int(&format!("return {ADMIN};"));
    let credentials = |cookies: bool| Credentials {
        login: "admin".into(),
        password: "compat-password".into(),
        remember: false,
        secure: false,
        cookies,
    };

    // With cookies: three lines (COOKIEPATH and SITECOOKIEPATH are both '/'), none sent, and the same lines PHP's own
    // wp_set_auth_cookie() sends for that session's token. Each line holds the expiration, so the comparison runs
    // again when PHP's clock ticked between the two.
    let mut attempt = None;
    for _ in 0..3 {
        let before = int("header_remove(); return time();");
        let signed = auth.sign_on(&credentials(true));
        let headers = int(
            "return count(array_filter(headers_list(), fn ($h) => str_starts_with($h, 'Set-Cookie:')));",
        );
        let Ok(signed) = signed else {
            support::check(
                failures,
                "authentication_captures_cookies: sign_on",
                false,
                signed.err(),
            );
            return;
        };
        let token = signed
            .set_cookies
            .get(2)
            .map(|l| token_of(l))
            .unwrap_or_default();
        let sent = eval(&format!(
            "header_remove(); wp_set_auth_cookie({admin}, false, false, {}); \
             $out = array_values(array_filter(headers_list(), fn ($h) => str_starts_with($h, 'Set-Cookie:'))); \
             header_remove(); return $out;",
            support::literal(&String::from_utf8_lossy(&token))
        ));
        let after = int("return time();");
        let php_lines: Vec<String> = match sent {
            Ok(Value::Array(items)) => items
                .into_iter()
                .filter_map(|(_, v)| match v {
                    Value::Str(s) => Some(s),
                    _ => None,
                })
                .collect(),
            _ => Vec::new(),
        };
        attempt = Some((signed, headers, token, php_lines));
        if before == after {
            break;
        }
    }
    let Some((signed, headers, token, php_lines)) = attempt else {
        return;
    };
    let lines = signed.set_cookies.clone();
    let stored = matches!(
        eval(&format!(
            "return in_array('{}', array_keys(get_user_meta({admin}, 'session_tokens', true) ?: array()), true);",
            signed.session.verifier
        )),
        Ok(Value::Bool(true))
    );
    support::check(
        failures,
        "authentication_captures_cookies: captured, not sent",
        signed.user == UserId(admin)
            && lines.len() == 3
            && headers == 0
            && verifier_of(&token) == signed.session.verifier
            && stored,
        (signed.user, lines.len(), headers, stored),
    );
    let same = php_lines.len() == lines.len()
        && php_lines
            .iter()
            .zip(&lines)
            .all(|(a, b)| without_max_age(a) == without_max_age(b));
    support::check(
        failures,
        "authentication_captures_cookies: RC2's lines",
        same,
        "the captured lines differ from wp_set_auth_cookie()'s (values not shown)",
    );

    // Without cookies: no line and nothing sent; send_auth_cookies answers false for that call only, so PHP's own
    // wp_set_auth_cookie() sends its three lines afterwards.
    eval("header_remove(); return true;").ok();
    let quiet = auth.sign_on(&credentials(false));
    let after = eval(
        "$during = count(array_filter(headers_list(), fn ($h) => str_starts_with($h, 'Set-Cookie:'))); header_remove(); \
         wp_set_auth_cookie(speedyspec_compat_auth_user('admin'), false, false, 'x'); \
         $sent = count(array_filter(headers_list(), fn ($h) => str_starts_with($h, 'Set-Cookie:'))); header_remove(); \
         return 0 === $during && 3 === $sent;",
    );
    support::check(
        failures,
        "authentication_captures_cookies: no cookies",
        quiet.as_ref().is_ok_and(|s| s.set_cookies.is_empty())
            && matches!(after, Ok(Value::Bool(true))),
        (quiet.as_ref().map(|s| s.set_cookies.len()).ok(), &after),
    );

    // log_out: the 17 lines; only the request cookie's session is destroyed.
    let other = auth.sign_on(&credentials(false));
    let kept = other.map(|s| s.session.verifier).unwrap_or_default();
    let cookie = line_value(lines.get(2).map_or("", String::as_str));
    eval(&format!(
        "$_COOKIE[LOGGED_IN_COOKIE] = {}; header_remove(); return true;",
        support::literal(&String::from_utf8_lossy(&cookie))
    ))
    .ok();
    let out = auth.log_out(UserId(admin));
    let left = eval(&format!(
        "$left = array_keys(get_user_meta({admin}, 'session_tokens', true) ?: array()); \
         return count(array_filter(headers_list(), fn ($h) => str_starts_with($h, 'Set-Cookie:'))) . ':' . implode(',', $left);"
    ));
    let left = match left {
        Ok(Value::Str(s)) => s,
        _ => String::new(),
    };
    let destroyed = !left.contains(&signed.session.verifier);
    support::check(
        failures,
        "authentication_captures_cookies: log_out",
        out.as_ref().is_ok_and(|l| l.len() == 17)
            && left.starts_with("0:")
            && destroyed
            && left.contains(&kept),
        (
            out.as_ref().map(Vec::len).ok(),
            left.starts_with("0:"),
            destroyed,
        ),
    );

    // The admin's sessions surface works on verifiers: destroy_others keeps the one named.
    let third = auth.sign_on(&credentials(false));
    let ok = sessions.destroy_others(UserId(admin), &kept).is_ok();
    let only = eval(&format!(
        "return array_keys(get_user_meta({admin}, 'session_tokens', true) ?: array()) === array('{kept}');"
    ));
    let all = sessions.destroy_all(UserId(admin)).is_ok();
    let none = eval(&format!(
        "return '' === get_user_meta({admin}, 'session_tokens', true);"
    ));
    support::check(
        failures,
        "authentication_captures_cookies: user sessions",
        third.is_ok()
            && ok
            && matches!(only, Ok(Value::Bool(true)))
            && all
            && matches!(none, Ok(Value::Bool(true))),
        (ok, &only, all, &none),
    );

    // The Rust surface's small answers.
    let name = auth.logged_in_cookie_name();
    let name_ok = matches!(
        eval(&format!(
            "return LOGGED_IN_COOKIE === {};",
            support::literal(&name)
        )),
        Ok(Value::Bool(true))
    );
    support::check(
        failures,
        "authentication_captures_cookies: logged_in_cookie_name",
        name_ok,
        &name,
    );
}

/// The Rust surfaces read and revoke sessions in the store `session_token_manager` names, where the sign-in made them
/// (review I1): under a subclass manager a fresh session is active, `end_session`, `destroy_others` and `destroy_all`
/// remove it from the subclass's store, and user meta is never written.
fn rust_surfaces_use_the_named_manager(
    booted: &support::Booted,
    setup: &str,
    failures: &mut usize,
) {
    let php = &booted.php;
    let name = "rust_surfaces_use_the_named_manager";
    let (Ok(auth), Ok(sessions)) = (
        booted
            .container
            .make_port::<dyn Authentication>(AUTHENTICATION),
        booted
            .container
            .make_port::<dyn UserSessions>(USER_SESSIONS),
    ) else {
        support::check(
            failures,
            name,
            false,
            "Authentication or UserSessions is not bound",
        );
        return;
    };
    let eval = |code: &str| php.eval("speedyspec://users/auth_case", code);
    php.restart_request().unwrap();
    if let Err(e) = eval(&format!(
        "{setup} add_filter('session_token_manager', fn () => 'SpeedySpec_Compat_Session_Tokens');"
    )) {
        support::check(failures, name, false, e);
        return;
    }
    let admin = match eval(&format!("return {ADMIN};")) {
        Ok(Value::Int(i)) => UserId(i),
        _ => {
            support::check(failures, name, false, "no admin");
            return;
        }
    };
    let credentials = Credentials {
        login: "admin".into(),
        password: "compat-password".into(),
        remember: false,
        secure: false,
        cookies: false,
    };
    // The subclass store's verifiers for the admin, and whether user meta was left alone.
    let stored = |want: &[&str]| {
        let mut want: Vec<String> = want.iter().map(|v| format!("'{v}'")).collect();
        want.sort();
        matches!(
            eval(&format!(
                "$have = array_keys(SpeedySpec_Compat_Session_Tokens::$store[{id}] ?? array()); sort($have); \
                 $want = array({want}); sort($want); \
                 return $have === $want && '' === (string) get_user_meta({id}, 'session_tokens', true);",
                id = admin.0,
                want = want.join(", ")
            )),
            Ok(Value::Bool(true))
        )
    };
    let verifier = |signed: Result<speedyspec_wp_users_contracts::SignedIn, _>| {
        signed.map(|s| s.session.verifier).unwrap_or_default()
    };
    let (first, second) = (
        verifier(auth.sign_on(&credentials)),
        verifier(auth.sign_on(&credentials)),
    );
    let made = !first.is_empty() && !second.is_empty() && stored(&[&first, &second]);
    let active = matches!(auth.session_active(admin, &first), Ok(true))
        && matches!(auth.session_active(admin, "no-such-verifier"), Ok(false));
    let ended = auth.end_session(admin, &first).is_ok()
        && matches!(auth.session_active(admin, &first), Ok(false))
        && stored(&[&second]);
    let third = verifier(auth.sign_on(&credentials));
    let others = sessions.destroy_others(admin, &third).is_ok() && stored(&[&third]);
    let everywhere = sessions.destroy_all(admin).is_ok()
        && stored(&[])
        && matches!(auth.session_active(admin, &third), Ok(false));
    support::check(
        failures,
        name,
        made && active && ended && others && everywhere,
        (made, active, ended, others, everywhere),
    );
}

/// A store bound at `SESSION_MANAGER` that records each call (method and user, and whether a verifier was the one
/// asked for), keeps one session under [`KEPT_TOKEN`]'s verifier, and stores nothing else.
struct RecordingSessions {
    calls: std::cell::RefCell<Vec<String>>,
}

/// The session token the recording store holds a session for: a fixture literal, not a secret.
const KEPT_TOKEN: &str = "speedyspec-compat-kept-token";

impl RecordingSessions {
    fn record(&self, call: &str, user: UserId, verifier: Option<&str>) {
        let named = verifier.map_or("", |v| {
            if v == verifier_of(KEPT_TOKEN.as_bytes()) {
                ":kept"
            } else {
                ":other"
            }
        });
        self.calls
            .borrow_mut()
            .push(format!("{call}({}){named}", user.0));
    }

    fn session() -> PhpValue {
        PhpValue::Array(vec![(
            PhpKey::Str(b"expiration".to_vec()),
            PhpValue::Int(i64::from(i32::MAX)),
        )])
    }
}

impl SessionManager for RecordingSessions {
    fn get_sessions(&self, user: UserId) -> Result<PhpValue, UserError> {
        self.record("get_sessions", user, None);
        Ok(PhpValue::Array(vec![(
            PhpKey::Str(verifier_of(KEPT_TOKEN.as_bytes()).into_bytes()),
            Self::session(),
        )]))
    }

    fn get_session(&self, user: UserId, verifier: &str) -> Result<Option<PhpValue>, UserError> {
        self.record("get_session", user, Some(verifier));
        Ok((verifier == verifier_of(KEPT_TOKEN.as_bytes())).then(Self::session))
    }

    fn update_session(
        &self,
        user: UserId,
        verifier: &str,
        _session: Option<PhpValue>,
    ) -> Result<(), UserError> {
        self.record("update_session", user, Some(verifier));
        Ok(())
    }

    fn destroy_other_sessions(&self, user: UserId, verifier: &str) -> Result<(), UserError> {
        self.record("destroy_other_sessions", user, Some(verifier));
        Ok(())
    }

    fn destroy_all_sessions(&self, user: UserId) -> Result<(), UserError> {
        self.record("destroy_all_sessions", user, None);
        Ok(())
    }

    fn drop_sessions(&self) -> Result<(), UserError> {
        self.record("drop_sessions", UserId(0), None);
        Ok(())
    }
}

/// Final review I1: with another store bound at `SESSION_MANAGER`, PHP's session API over WordPress's own
/// `WP_User_Meta_Session_Tokens` reaches that store, as the Rust rules do: `wp_get_all_sessions()`,
/// `wp_destroy_other_sessions()` (keeping the request's session), `wp_destroy_all_sessions()`, `destroy()` and
/// `WP_Session_Tokens::destroy_all_for_all_users()`. The `session_tokens` user meta row is never read or written.
fn php_session_api_reaches_the_bound_store(
    booted: &support::Booted,
    setup: &str,
    failures: &mut usize,
) {
    let (php, container) = (&booted.php, &booted.container);
    let name = "php_session_api_reaches_the_bound_store";
    let Ok(default) = container.make_port::<dyn SessionManager>(SESSION_MANAGER) else {
        support::check(failures, name, false, "SessionManager is not bound");
        return;
    };
    let recording = Rc::new(RecordingSessions {
        calls: std::cell::RefCell::new(Vec::new()),
    });
    let bound: Rc<dyn SessionManager> = recording.clone();
    container.bind_port::<dyn SessionManager>(SESSION_MANAGER, move |_, _| Ok(bound.clone()));
    php.restart_request().unwrap();
    let answer = php.eval("speedyspec://users/setup", setup).and_then(|_| {
        php.eval(
            "speedyspec://users/auth_case",
            &format!(
                "$id = {ADMIN}; update_user_meta($id, 'session_tokens', array('row' => array('expiration' => 1)));                  $reads = 0; add_filter('get_user_metadata', function ($v, $object, $key) use (&$reads) {{                      if ('session_tokens' === $key) {{ $reads++; }} return $v; }}, 10, 3);                  wp_set_current_user($id);                  $_COOKIE[LOGGED_IN_COOKIE] = 'admin|' . (time() + 3600) . '|{KEPT_TOKEN}|0';                  $all = wp_get_all_sessions();                  wp_destroy_other_sessions();                  wp_destroy_all_sessions();                  WP_Session_Tokens::get_instance($id)->destroy('{KEPT_TOKEN}');                  WP_Session_Tokens::destroy_all_for_all_users();                  remove_all_filters('get_user_metadata');                  $row = get_user_meta($id, 'session_tokens', true);                  return 1 === count($all) && 0 === $reads && is_array($row) && array_keys($row) === array('row');"
            ),
        )
    });
    container.bind_port::<dyn SessionManager>(SESSION_MANAGER, move |_, _| Ok(default.clone()));
    let admin = php
        .eval("speedyspec://users/auth_case", &format!("return {ADMIN};"))
        .ok();
    let calls = recording.calls.borrow().clone();
    let id = match admin {
        Some(Value::Int(i)) => i,
        _ => -1,
    };
    let want = vec![
        format!("get_sessions({id})"),
        format!("get_session({id}):kept"),
        format!("destroy_other_sessions({id}):kept"),
        format!("destroy_all_sessions({id})"),
        format!("update_session({id}):kept"),
        "drop_sessions(0)".to_string(),
    ];
    support::check(
        failures,
        name,
        matches!(answer, Ok(Value::Bool(true))) && calls == want,
        (answer.map(|v| matches!(v, Value::Bool(true))), calls),
    );
}

/// Final review M4: the Rust sign-on is a credential sign-on, so an empty login or an empty password (after
/// `sanitize_user()` or `trim()`, PHP's `empty()`) is refused as RC2's callbacks refuse it without a cookie
/// (`empty_username`, else `empty_password`), even while the request holds a valid auth cookie that `wp_signon()`'s
/// `wp_authenticate_cookie` would sign in from. No session is made. The control signs on with both fields.
fn empty_credentials_never_sign_on(booted: &support::Booted, setup: &str, failures: &mut usize) {
    let php = &booted.php;
    let Ok(auth) = booted
        .container
        .make_port::<dyn Authentication>(AUTHENTICATION)
    else {
        support::check(
            failures,
            "empty_credentials_never_sign_on",
            false,
            "Authentication is not bound",
        );
        return;
    };
    let cases = [
        ("empty login", "", "compat-password", Some("empty_username")),
        ("empty password", "admin", "", Some("empty_password")),
        ("blank password", "admin", " \t", Some("empty_password")),
        ("zero password", "admin", "0", Some("empty_password")),
        ("both empty", "", "", Some("empty_username")),
        ("control", "admin", "compat-password", None),
    ];
    for (case, login, password, refused) in cases {
        let name = format!("empty_credentials_never_sign_on: {case}");
        php.restart_request().unwrap();
        let sessions = |code: &str| {
            php.eval("speedyspec://users/auth_case", code)
                .ok()
                .and_then(|v| match v {
                    Value::Int(i) => Some(i),
                    _ => None,
                })
        };
        let ready = php.eval("speedyspec://users/setup", setup).and_then(|_| {
            php.eval(
                "speedyspec://users/auth_case",
                "speedyspec_compat_auth_preset_sessions(array('admin' => array('A' => 3600))); \
                 $_COOKIE = array(AUTH_COOKIE => speedyspec_compat_auth_make_cookie(array()), \
                     SECURE_AUTH_COOKIE => speedyspec_compat_auth_make_cookie(array('scheme' => 'secure_auth'))); \
                 return true;",
            )
        });
        if let Err(e) = ready {
            support::check(failures, &name, false, e);
            continue;
        }
        let count =
            format!("return count(get_user_meta({ADMIN}, 'session_tokens', true) ?: array());");
        let before = sessions(&count);
        let answer = auth.sign_on(&Credentials {
            login: login.into(),
            password: password.into(),
            remember: false,
            secure: false,
            cookies: false,
        });
        let after = sessions(&count);
        let ok = match (refused, &answer) {
            (Some(code), Err(failure)) => {
                failure.code == code && !failure.message.is_empty() && before == after
            }
            (None, Ok(_)) => after.zip(before).is_some_and(|(a, b)| a == b + 1),
            _ => false,
        };
        support::check(
            failures,
            &name,
            ok,
            (
                answer.map(|_| "signed in").map_err(|f| f.code),
                before,
                after,
            ),
        );
    }
}

/// A Secrets store that is down: `wp_salt()` answers a per-request stand-in.
struct Unavailable;

impl SecretsStore for Unavailable {
    fn get(&self, _: &Scope, _: &SecretName) -> Result<Option<Secret>, SecretsError> {
        Err(SecretsError::Unavailable(
            "the guide's backend is down".into(),
        ))
    }

    fn get_or_create(
        &self,
        _: &Scope,
        _: &SecretName,
        _: &dyn Fn() -> Result<Zeroizing<Vec<u8>>, SecretsError>,
    ) -> Result<Secret, SecretsError> {
        Err(SecretsError::Unavailable(
            "the guide's backend is down".into(),
        ))
    }
}

/// Carry-over 2, through the worker's own wiring (review I4): with the Secrets API down, `wp_salt( 'logged_in' )`
/// answers a stand-in, and a cookie whose HMAC matches under that stand-in (made by `wp_generate_auth_cookie()` in the
/// same request) is refused through `auth_cookie_bad_hash`. That holds only while the cookie rules' stand-in check
/// reads the `SaltCache` the hasher filled. The control, with the Secrets API up, signs the same cookie in.
fn stand_in_cookie_is_refused(booted: &support::Booted, bare: &str, failures: &mut usize) {
    let (php, container) = (&booted.php, &booted.container);
    for (name, down) in [
        ("stand_in_cookie_is_refused: control", false),
        ("stand_in_cookie_is_refused: stand-in", true),
    ] {
        let store = container
            .make_port::<dyn SecretsStore>(SECRETS_STORE)
            .expect("the Secrets area binds its store");
        if down {
            let failing: Rc<dyn SecretsStore> = Rc::new(Unavailable);
            container.bind_port::<dyn SecretsStore>(SECRETS_STORE, move |_, _| Ok(failing.clone()));
        }
        support::fresh_secrets(container);
        php.restart_request().unwrap();
        // Only booleans and counts come back: never the cookie or a key.
        let answer = php.eval("speedyspec://users/setup", bare).and_then(|_| {
            php.eval(
                "speedyspec://users/auth_case",
                &format!(
                    "update_option('home', 'http://example.org'); update_option('siteurl', 'http://example.org'); \
                     populate_roles(); $id = speedyspec_compat_auth_new_user('admin', 'administrator'); \
                     wp_cookie_constants(); $_SERVER['REQUEST_METHOD'] = 'GET'; $_COOKIE = array(); \
                     $bad = 0; add_action('auth_cookie_bad_hash', function () use (&$bad) {{ $bad++; }}); \
                     $valid = 0; add_action('auth_cookie_valid', function () use (&$valid) {{ $valid++; }}); \
                     $cookie = wp_generate_auth_cookie($id, time() + 3600, 'logged_in'); \
                     $got = wp_validate_auth_cookie($cookie, 'logged_in'); \
                     return {};",
                    if down {
                        "false === $got && 1 === $bad && 0 === $valid"
                    } else {
                        "$id === $got && 0 === $bad && 1 === $valid"
                    }
                ),
            )
        });
        container.bind_port::<dyn SecretsStore>(SECRETS_STORE, move |_, _| Ok(store.clone()));
        support::check(
            failures,
            name,
            matches!(answer, Ok(Value::Bool(true))),
            answer.map(|v| matches!(v, Value::Bool(true))),
        );
    }
}

/// Owner decision 3: an application-password session fails closed while `WP_Application_Passwords` isn't declared;
/// a plain session in the same request is active.
fn application_password_session_fails_closed_without_class(
    booted: &support::Booted,
    setup: &str,
    failures: &mut usize,
) {
    let php = &booted.php;
    let Ok(auth) = booted
        .container
        .make_port::<dyn Authentication>(AUTHENTICATION)
    else {
        support::check(
            failures,
            "application_password_session_fails_closed_without_class",
            false,
            "Authentication is not bound",
        );
        return;
    };
    php.restart_request().unwrap();
    if php.eval("speedyspec://users/auth_case", setup).is_err() {
        support::check(
            failures,
            "application_password_session_fails_closed_without_class",
            false,
            "setup",
        );
        return;
    }
    let admin = match php.eval("speedyspec://users/auth_case", &format!("return {ADMIN};")) {
        Ok(Value::Int(i)) => i,
        _ => -1,
    };
    let app =
        auth.application_password_session(UserId(admin), "0b8f5d6e-1111-4222-8333-944455556666");
    let plain = auth.sign_on(&Credentials {
        login: "admin".into(),
        password: "compat-password".into(),
        remember: false,
        secure: false,
        cookies: false,
    });
    let stored = php.eval(
        "speedyspec://users/auth_case",
        &format!(
            "$s = get_user_meta({admin}, 'session_tokens', true); $found = array_filter($s, fn ($x) => isset($x['ss_application_password'])); \
             return 1 === count($found) && '0b8f5d6e-1111-4222-8333-944455556666' === array_values($found)[0]['ss_application_password'];"
        ),
    );
    // A request without WordPress's application passwords class: no setup, so nothing declares it; only the
    // fixture's table prefix is set, so the session store reads the same rows.
    php.restart_request().unwrap();
    let declared = php.eval(
        "speedyspec://users/auth_case",
        "if (isset($GLOBALS['wpdb'])) { $GLOBALS['wpdb']->set_prefix('wp_'); } $GLOBALS['table_prefix'] = 'wp_'; \
         return class_exists('WP_Application_Passwords', false);",
    );
    let (app_active, plain_active) = match (&app, &plain) {
        (Ok(app), Ok(plain)) => (
            auth.session_active(UserId(admin), &app.session.verifier),
            auth.session_active(UserId(admin), &plain.session.verifier),
        ),
        _ => (Ok(true), Ok(false)),
    };
    support::check(
        failures,
        "application_password_session_fails_closed_without_class",
        app.as_ref().is_ok_and(|s| s.set_cookies.is_empty())
            && matches!(stored, Ok(Value::Bool(true)))
            && matches!(declared, Ok(Value::Bool(false)))
            && matches!(app_active, Ok(false))
            && matches!(plain_active, Ok(true)),
        (
            app.as_ref().map(|s| s.user).map_err(|e| e.code.clone()),
            &stored,
            &declared,
            &app_active,
            &plain_active,
        ),
    );
}

/// The cookie constants are per request: two requests for two sites on one worker each get their own `COOKIEHASH`
/// and paths; a constant `wp-config.php` defined first wins; an undefined `WP_PLUGIN_URL` is derived as
/// `wp_plugin_directory_constants()` would, without defining it.
fn constants_per_request(php: &Php, bare: &str, failures: &mut usize) {
    for (site, home, path) in [
        ("a", "http://a.example", "/"),
        ("b", "http://b.example/blog", "/blog/"),
    ] {
        support::yes(
            php,
            bare,
            failures,
            &format!("constants_per_request: {site}"),
            &format!(
                "update_option('home', '{home}'); update_option('siteurl', '{home}'); define('COOKIE_DOMAIN', 'fixed.example'); \
                 $was = defined('COOKIEHASH'); wp_cookie_constants(); \
                 $plugins = preg_replace('|https?://[^/]+|i', '', defined('WP_CONTENT_URL') ? WP_CONTENT_URL . '/plugins' : '{home}/wp-content/plugins'); \
                 return !$was && md5('{home}') === COOKIEHASH && 'wordpress_logged_in_' . md5('{home}') === LOGGED_IN_COOKIE \
                     && '{path}' === COOKIEPATH && '{path}' === SITECOOKIEPATH && '{path}wp-admin' === ADMIN_COOKIE_PATH \
                     && $plugins === PLUGINS_COOKIE_PATH && !defined('WP_PLUGIN_URL') && 'fixed.example' === COOKIE_DOMAIN;"
            ),
        );
    }
}

/// Task 4's check, in the embedded PHP: for each `setcookie()` shape RC2 makes, the line `set_cookie_line::format`
/// writes is the one PHP's own `setcookie()` writes into `headers_list()`, at the clock PHP used.
fn line_matches_php(php: &Php, failures: &mut usize) {
    let shapes = |now: i64| {
        let c =
            |name: &str, value: &str, expires: i64, path: &str, domain: &str, secure, httponly| {
                SetCookie {
                    name: name.as_bytes().to_vec(),
                    value: value.as_bytes().to_vec(),
                    expires,
                    path: path.as_bytes().to_vec(),
                    domain: domain.as_bytes().to_vec(),
                    secure,
                    httponly,
                }
            };
        vec![
            c(
                "wordpress_x",
                " ",
                now - 31_536_000,
                "/wp-admin",
                ".example.org",
                false,
                false,
            ),
            c(
                "wp-settings-1",
                " ",
                now - 31_536_000,
                "/",
                "",
                false,
                false,
            ),
            c(
                "wordpress_x",
                "admin|1767398400|tok|mac",
                0,
                "/wp-content/plugins",
                "",
                false,
                true,
            ),
            c(
                "wordpress_sec_x",
                "admin|1767398400|tok|mac",
                0,
                "/wp-admin",
                "",
                true,
                true,
            ),
            c(
                "wordpress_logged_in_x",
                "admin|1768435200|tok|mac",
                now + 1_252_800,
                "/",
                "",
                true,
                true,
            ),
            c(
                "wordpress_logged_in_x",
                "a b+c/d?e",
                now + 1_252_800,
                "/blog/",
                ".example.org",
                false,
                true,
            ),
            c("n", "v", now - 10, "/", "", false, false),
        ]
    };
    for _ in 0..3 {
        php.restart_request().unwrap();
        let mut code = String::from("header_remove(); $before = time();");
        for (i, s) in shapes(0).iter().enumerate() {
            let expires = if s.expires == 0 {
                "0".to_owned()
            } else {
                format!("$before + ({})", s.expires)
            };
            code.push_str(&format!(
                " setcookie({}, {}, {expires}, {}, {}, {}, {}); // {i}",
                support::literal(&String::from_utf8_lossy(&s.name)),
                support::literal(&String::from_utf8_lossy(&s.value)),
                support::literal(&String::from_utf8_lossy(&s.path)),
                support::literal(&String::from_utf8_lossy(&s.domain)),
                s.secure,
                s.httponly
            ));
            code.push('\n');
        }
        code.push_str(
            "$lines = array_values(array_filter(headers_list(), fn ($h) => str_starts_with($h, 'Set-Cookie:'))); \
             header_remove(); return array($before, time(), $lines);",
        );
        let Ok(Value::Array(answer)) = php.eval("speedyspec://users/line_matches_php", &code)
        else {
            support::check(failures, "line_matches_php", false, "the PHP side failed");
            return;
        };
        let get = |i: i64| {
            answer
                .iter()
                .find(|(k, _)| *k == speedyspec_php_ext::Key::Int(i))
                .map(|(_, v)| v.clone())
        };
        let (Some(Value::Int(before)), Some(Value::Int(after)), Some(Value::Array(lines))) =
            (get(0), get(1), get(2))
        else {
            support::check(failures, "line_matches_php", false, "the PHP answer");
            return;
        };
        if before != after {
            continue; // PHP's clock ticked during the request: run again.
        }
        let ours: Vec<String> = shapes(before)
            .iter()
            .map(|s| {
                String::from_utf8_lossy(set_cookie_line::format(s, before).expose()).into_owned()
            })
            .collect();
        let theirs: Vec<String> = lines
            .into_iter()
            .filter_map(|(_, v)| match v {
                Value::Str(s) => Some(s),
                _ => None,
            })
            .collect();
        let differing: Vec<usize> = (0..ours.len().max(theirs.len()))
            .filter(|i| ours.get(*i) != theirs.get(*i))
            .collect();
        support::check(
            failures,
            "line_matches_php",
            differing.is_empty(),
            ("the shapes whose lines differ", differing),
        );
        return;
    }
    support::check(
        failures,
        "line_matches_php",
        false,
        "PHP's clock kept ticking",
    );
}

/// A PHP object bound at `AUTH_COOKIE_VALIDATOR` is what `wp_signon()` (through `wp_authenticate_cookie`) and
/// `determine_current_user` (through `wp_validate_auth_cookie`, given the filter's `false` as RC2 passes it) reach.
fn rebinding_a_pluggable(php: &Php, setup: &str, failures: &mut usize) {
    support::yes(
        php,
        setup,
        failures,
        "rebinding_a_pluggable",
        &format!(
            "final class Guide_Validator implements SpeedySpec\\WpUsers\\AuthCookieValidator {{ \
                 public static $seen = array(); \
                 public function validate($cookie, $scheme) {{ self::$seen[] = array($cookie, $scheme); return {ADMIN}; }} }} \
             SpeedySpec\\Container\\Container::getInstance()->bind('SpeedySpec\\WpUsers\\AuthCookieValidator', fn () => new Guide_Validator(), true); \
             $id = {ADMIN}; header_remove(); $user = wp_signon(array()); header_remove(); \
             if (!$user instanceof WP_User || $id !== $user->ID || array(array('', '')) !== Guide_Validator::$seen) {{ \
                 return 'wp_signon'; }} \
             Guide_Validator::$seen = array(); $_COOKIE[LOGGED_IN_COOKIE] = 'x'; \
             $found = apply_filters('determine_current_user', false); \
             return $id === $found && array(array(false, '')) === Guide_Validator::$seen;"
        ),
    );
}

/// Carry-over 1: the sign-in's five outside calls are bound to real code, never the contracts' neutral defaults.
/// Each check fails while its port answers the default.
fn outside_calls_are_bound(php: &Php, single: &str, multi: &str, failures: &mut usize) {
    // ErrorObjects::error_code: an empty field's code fires no wp_login_failed; an unknown login's does.
    support::yes(
        php,
        single,
        failures,
        "outside_calls_are_bound: error_code",
        "$failed = array(); add_action('wp_login_failed', function ($name, $error) use (&$failed) { $failed[] = $error->get_error_code(); }, 10, 2); \
         wp_authenticate('', ''); wp_authenticate('nobody', 'x'); return array('invalid_username') === $failed;",
    );
    // Sites::is_user_spammy: a spam-flagged user on multisite is refused.
    support::yes(
        php,
        multi,
        failures,
        "outside_calls_are_bound: is_user_spammy",
        "$user = wp_authenticate('spammer', SPEEDYSPEC_COMPAT_AUTH_PASSWORD); \
         return $user instanceof WP_Error && 'spammer_account' === $user->get_error_code();",
    );
    // RequestValues::is_blog_admin and is_network_admin: a logged_in cookie signs nobody in in the admin.
    for (name, constant) in [
        ("is_blog_admin", "WP_BLOG_ADMIN"),
        ("is_network_admin", "WP_NETWORK_ADMIN"),
    ] {
        support::yes(
            php,
            single,
            failures,
            &format!("outside_calls_are_bound: {name}"),
            &format!(
                "speedyspec_compat_auth_preset_sessions(array('admin' => array('A' => 3600))); \
                 $_COOKIE[LOGGED_IN_COOKIE] = speedyspec_compat_auth_make_cookie(array('scheme' => 'logged_in')); \
                 $outside = wp_validate_logged_in_cookie(false); define('{constant}', true); \
                 return {ADMIN} === $outside && false === wp_validate_logged_in_cookie(false);"
            ),
        );
    }
    // UserProfiles::user_option: a user whose use_ssl option is on is sent to https from wp-admin.
    support::yes(
        php,
        single,
        failures,
        "outside_calls_are_bound: user_option",
        &format!(
            "update_user_meta({ADMIN}, 'use_ssl', 1); speedyspec_compat_auth_preset_sessions(array('admin' => array('A' => 3600))); \
             $_COOKIE[AUTH_COOKIE] = speedyspec_compat_auth_make_cookie(array()); \
             $_SERVER['REQUEST_URI'] = '/wp-admin/'; $_SERVER['HTTP_HOST'] = 'example.org'; \
             add_filter('x_redirect_by', 'speedyspec_compat_auth_redirect_stop', PHP_INT_MAX, 3); \
             try {{ auth_redirect(); return 'returned'; }} \
             catch (SpeedySpecCompatAuthStop $stop) {{ return 'https://example.org/wp-admin/' === $stop->report['location']; }}"
        ),
    );
}

/// A file the area installs after keys.php failing (`sessions.php`, then `auth.php`) is logged, naming the file, and
/// leaves the request without the area's sign-in.
fn install_failure_is_logged(booted: &support::Booted, failures: &mut usize) {
    let php = &booted.php;
    for (file, declared) in [
        ("installing the session tokens failed", "session_manager"),
        (
            "installing the sessions and sign-in failed",
            "redirect_exit",
        ),
    ] {
        support::preamble(&format!(
            "namespace SpeedySpec\\WpUsers\\Php {{ function {declared}() {{}} }}"
        ));
        let event = speedyspec_wp_users_php::AUTH_INSTALL_FAILED;
        let before = support::logged(&booted.log, event);
        let restarted = php.restart_request();
        support::preamble("");
        let lines: Vec<String> = booted
            .log
            .borrow()
            .iter()
            .filter(|(e, _)| e == event)
            .map(|(_, d)| d.clone())
            .collect();
        let native = php.eval(
            "speedyspec://users/auth_installed",
            "return function_exists('wp_signon');",
        );
        support::check(
            failures,
            &format!("install_failure_is_logged: {declared}"),
            restarted.is_ok()
                && lines.len() == before + 1
                && lines.last().is_some_and(|d| d.contains(file))
                && matches!(native, Ok(Value::Bool(false))),
            (
                restarted.is_ok(),
                lines.len() - before,
                lines.last(),
                &native,
            ),
        );
    }
}

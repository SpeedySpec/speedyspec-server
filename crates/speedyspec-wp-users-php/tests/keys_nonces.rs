//! pluggable.php's keys, nonces and referer checks, native, in a worker with the Secrets area on memory storage and a
//! fixed master key, over the prepared release with `compat/users-keys`' fixture loaded: the seven functions have
//! WordPress 7.2-RC2's shape and come from the area's file, every port's PHP interface is declared, a nonce made as a user (or logged out) verifies as that
//! user only, the keys live in the Secrets API and never in an option row, the referer checks stop through
//! `wp_die()`'s handler as RC2 stops, and the admin shell's `Nonces` agree with the PHP functions.
//!
//! The in-process stops (a `wp_nonce_ays()` that returns, then `die`; a `wp_die` handler that dies) end the request
//! with nothing after the call run, and the shutdown functions still get every error as RC2 raises it. The admin
//! shell's `Nonces::create` logs what it can't make. Rust's `Keys` honour a PHP-bound `SaltSource`. With the Secrets
//! API down, the keys fail closed: per-request stand-ins never stored, no nonce verifying, `Keys` refusing, and one
//! `users_keys_unavailable` line per request with no key in it. PHP boots once per
//! process (`harness = false`); each case is a request.
//!
//! Needs MySQL (`SPEEDYSPEC_TEST_MYSQL_URL`); without it the test reports that it was skipped.

mod support;

use std::rc::Rc;

use speedyspec_php_ext::Value;
use speedyspec_secrets_contracts::{
    SECRETS_STORE, Scope, Secret, SecretName, SecretsError, SecretsStore, Zeroizing,
};
use speedyspec_wp_users::KEYS_UNAVAILABLE;
use speedyspec_wp_users_contracts::{KEYS, Keys, NONCES, Nonces, UserError};

/// The fixture's administrator's id, as PHP code.
const ADMIN: &str = "$GLOBALS['speedyspec_compat_keys_ids']['user:admin']";

fn main() {
    let Some(url) = support::mysql("users_keys_nonces") else {
        return;
    };
    let booted = support::boot(&url);
    let php = &booted.php;
    let container = &booted.container;
    let root = support::prepared();
    let single = support::area_fixture_code("users-keys", &root, false);
    let multi = support::area_fixture_code("users-keys", &root, true);
    let mut failures = 0;

    // Each half of the file starts from an empty secrets storage, as a fresh install starts with no key rows.
    support::fresh_secrets(container);
    support::yes(
        php,
        &single,
        &mut failures,
        "functions_are_whole",
        "$sig = function ($f) { $out = array(); foreach ($f->getParameters() as $p) { \
             $out[] = $p->getName() . ($p->isDefaultValueAvailable() ? '=' . var_export($p->getDefaultValue(), true) : ''); } \
             return implode(',', $out); }; \
         $functions = array('check_admin_referer' => \"action=-1,query_arg='_wpnonce'\", \
             'check_ajax_referer' => 'action=-1,query_arg=false,stop=true', 'wp_nonce_tick' => 'action=-1', \
             'wp_verify_nonce' => 'nonce,action=-1', 'wp_create_nonce' => 'action=-1', \"wp_salt\" => \"scheme='auth'\", \
             'wp_hash' => \"data,scheme='auth',algo='md5'\"); \
         foreach ($functions as $f => $want) { $r = new ReflectionFunction($f); \
             if ($sig($r) !== $want || 'speedyspec://wp-users-keys' !== $r->getFileName()) { \
                 return 'function ' . $f . ': ' . $sig($r) . ' ' . $r->getFileName(); } } \
         foreach (array('SaltSource', 'KeyedHasher', 'NonceTick', 'NonceCreator', 'NonceVerifier', 'AdminRefererCheck', \
             'AjaxRefererCheck', 'SessionTokenSource', 'HashHmac', 'Redirects', 'Stops') as $port) { \
             if (!interface_exists(sprintf('SpeedySpec\\WpUsers\\%s', $port), false)) { return 'no interface ' . $port; } } \
         return true;",
    );

    // The engine-error native the area raises PHP's own warnings through is not PHP's to call.
    support::yes(
        php,
        &single,
        &mut failures,
        "engine_error_is_private",
        "try { SpeedySpec\\WpUsers\\Native\\engine_error(2, 'guide'); return 'returned'; } \
         catch (Error $e) { return str_contains($e->getMessage(), 'private to the users area') ?: $e->getMessage(); }",
    );

    for (name, who) in [
        ("round_trip_administrator", ADMIN),
        ("round_trip_logged_out", "0"),
    ] {
        support::yes(
            php,
            &single,
            &mut failures,
            name,
            &format!(
                "wp_set_current_user({who}); \
                 $nonce = wp_create_nonce('guide-action'); \
                 $checks = array( \
                     1 === wp_verify_nonce($nonce, 'guide-action'), \
                     false === wp_verify_nonce($nonce, 'another-action'), \
                     false === wp_verify_nonce(strrev($nonce), 'guide-action'), \
                     false === wp_verify_nonce('', 'guide-action'), \
                     10 === strlen($nonce), \
                     $nonce === wp_create_nonce('guide-action'), \
                     wp_hash('guide-data') === hash_hmac('md5', 'guide-data', wp_salt()), \
                     wp_hash('guide-data', 'nonce', 'sha256') === hash_hmac('sha256', 'guide-data', wp_salt('nonce')), \
                     wp_salt('auth') === wp_salt('auth'), \
                     wp_salt('auth') !== wp_salt('logged_in'), \
                     ceil(time() / (DAY_IN_SECONDS / 2)) === wp_nonce_tick('guide-action')); \
                 wp_set_current_user({who} ? 0 : {ADMIN}); \
                 $checks[] = false === wp_verify_nonce($nonce, 'guide-action'); \
                 return !in_array(false, $checks, true) ?: var_export($checks, true);"
            ),
        );
    }

    support::fresh_secrets(container);
    support::yes(
        php,
        &single,
        &mut failures,
        "no_option_rows_single_site",
        "wp_salt('auth'); wp_create_nonce('guide'); wp_cache_flush(); \
         $checks = array(false === get_option('auth_key'), false === get_option('nonce_salt'), \
             false === get_site_option('auth_key'), \
             null !== SpeedySpec\\Secrets\\get_secret('speedyspec.salt.auth_key'), \
             null !== SpeedySpec\\Secrets\\get_secret('speedyspec.salt.nonce_salt')); \
         return !in_array(false, $checks, true) ?: var_export($checks, true);",
    );
    support::fresh_secrets(container);
    support::yes(
        php,
        &multi,
        &mut failures,
        "no_option_rows_multisite",
        "wp_salt('auth'); wp_create_nonce('guide'); wp_cache_flush(); \
         $checks = array(false === get_site_option('auth_key'), false === get_site_option('nonce_salt'), \
             null !== SpeedySpec\\Secrets\\get_network_secret('speedyspec.salt.auth_key'), \
             null !== SpeedySpec\\Secrets\\get_network_secret('speedyspec.salt.nonce_salt')); \
         return !in_array(false, $checks, true) ?: var_export($checks, true);",
    );

    support::fresh_secrets(container);
    support::yes(
        php,
        &single,
        &mut failures,
        "stops_admin_referer",
        "$seen = array(); add_action('check_admin_referer', function ($action, $result) use (&$seen) { \
             $seen[] = array($action, $result); }, 10, 2); \
         $_REQUEST = array('_wpnonce' => 'not-a-nonce'); \
         try { check_admin_referer('x'); return 'returned'; } \
         catch (SpeedySpecCompatKeysStop $stop) { \
             return 403 === $stop->status && array(array('x', false)) === $seen \
                 && str_contains((string) $stop->stop_message, 'The link you followed has expired.') \
                 ?: var_export(array($stop->status, $seen), true); }",
    );
    support::yes(
        php,
        &single,
        &mut failures,
        "stops_ajax_referer",
        "add_filter('wp_doing_ajax', '__return_true'); $seen = array(); \
         add_action('check_ajax_referer', function ($action, $result) use (&$seen) { \
             $seen[] = array($action, $result); }, 10, 2); \
         $_REQUEST = array('_ajax_nonce' => 'not-a-nonce'); \
         try { check_ajax_referer('x', false, true); return 'returned'; } \
         catch (SpeedySpecCompatKeysStop $stop) { \
             return 403 === $stop->status && -1 === $stop->stop_message && array(array('x', false)) === $seen \
                 ?: var_export(array($stop->status, $stop->stop_message, $seen), true); }",
    );

    // The admin shell's nonces, from the container, agree with the PHP functions both ways.
    support::fresh_secrets(container);
    php.restart_request().unwrap();
    php.eval("speedyspec://users/setup", &single).unwrap();
    php.eval(
        "speedyspec://users/as",
        &format!("wp_set_current_user({ADMIN}); return true;"),
    )
    .unwrap();
    let nonces = container
        .make_port::<dyn Nonces>(NONCES)
        .expect("the area binds the nonces");
    let made = nonces.create("guide-admin");
    let php_made = php.eval(
        "speedyspec://users/nonce",
        "return wp_create_nonce('guide-admin');",
    );
    let verified_by_php = php.eval(
        "speedyspec://users/verify",
        &format!(
            "return wp_verify_nonce({}, 'guide-admin');",
            support::literal(&made)
        ),
    );
    let php_nonce = match &php_made {
        Ok(Value::Str(s)) => s.clone(),
        _ => String::new(),
    };
    let answers = (
        matches!(&php_made, Ok(Value::Str(s)) if *s == made),
        matches!(verified_by_php, Ok(Value::Int(1))),
        nonces.verify(&php_nonce, "guide-admin") == Some(1),
        nonces.verify(&php_nonce, "another").is_none(),
        nonces.verify("", "guide-admin").is_none(),
    );
    // The nonces are never printed: only whether each check held.
    support::check(
        &mut failures,
        "admin_nonces",
        answers == (true, true, true, true, true),
        answers,
    );

    // ----- The stops that end the request in-process: PHP's `die` reached through the `Die` port
    // (`SpeedySpec\WpUsers\Php\stop()`). Nothing after the call runs, and the shutdown functions that run after it
    // get every error as RC2 raises it: the stop is silent only while it unwinds. (A bare `die( '-1' )` outside Ajax
    // ends the worker's process: Task 9's worker test, `ajax_die`, covers it.)
    // The report file is this process's own, so two runs on one machine never share it.
    let report = std::env::temp_dir().join(format!(
        "speedyspec-users-keys-shutdown-{}.json",
        std::process::id()
    ));
    for (name, handler) in [
        // wp_nonce_ays()'s wp_die() returns; RC2 then calls die().
        (
            "die_after_a_returning_nonce_ays",
            "function guide_die_handler() { return 'guide_returning_die'; } \
            function guide_returning_die($message, $title = '', $args = array()) { $GLOBALS['guide_died'][] = 'returned'; }",
        ),
        // The wp_die handler itself ends the request, as WordPress's default handler does.
        (
            "die_in_the_wp_die_handler",
            "function guide_die_handler() { return 'guide_dying_die'; } \
            function guide_dying_die($message, $title = '', $args = array()) { $GLOBALS['guide_died'][] = 'died'; die(); }",
        ),
    ] {
        let _ = std::fs::remove_file(&report);
        support::fresh_secrets(container);
        php.restart_request().unwrap();
        php.eval("speedyspec://users/setup", &single).unwrap();
        let code = format!(
            "{handler} add_filter('wp_die_handler', 'guide_die_handler', 99); \
             $GLOBALS['guide_died'] = array(); \
             register_shutdown_function(function () {{ \
                 $out = array('died' => $GLOBALS['guide_died'], 'after' => isset($GLOBALS['guide_after'])); \
                 try {{ wp_hash('guide', 'auth', 'not-an-algorithm'); $out['hash'] = 'returned'; }} \
                 catch (InvalidArgumentException $e) {{ $out['hash'] = get_class($e); }} \
                 add_filter('nonce_life', '__return_zero'); \
                 try {{ wp_nonce_tick('guide'); $out['tick'] = 'returned'; }} \
                 catch (DivisionByZeroError $e) {{ $out['tick'] = get_class($e); }} \
                 remove_filter('nonce_life', '__return_zero'); \
                 $out['verify'] = wp_verify_nonce(wp_create_nonce('guide'), 'guide'); \
                 file_put_contents({}, json_encode($out)); \
             }}); \
             $_REQUEST = array('_wpnonce' => 'not-a-nonce'); \
             check_admin_referer('guide'); \
             $GLOBALS['guide_after'] = true; \
             return 'returned';",
            support::literal(&report.display().to_string())
        );
        let ended = php.eval("speedyspec://users/case", &code);
        // The shutdown functions run as the request ends.
        php.restart_request().unwrap();
        let seen = std::fs::read_to_string(&report).unwrap_or_default();
        let want_died = if name == "die_after_a_returning_nonce_ays" {
            "returned"
        } else {
            "died"
        };
        let want = format!(
            "{{\"died\":[\"{want_died}\"],\"after\":false,\"hash\":\"InvalidArgumentException\",\
             \"tick\":\"DivisionByZeroError\",\"verify\":1}}"
        );
        support::check(
            &mut failures,
            name,
            seen == want && matches!(ended, Err(speedyspec_php::PhpError::Exit(_))),
            (&seen, ended.as_ref().map_err(|e| e.to_string())),
        );
    }
    let _ = std::fs::remove_file(&report);
    // Ajax: wp_die( -1, 403 ) that returns lets check_ajax_referer() return false, as RC2 does (no die after it).
    support::yes(
        php,
        &single,
        &mut failures,
        "ajax_referer_returns_after_a_returning_wp_die",
        "function guide_ajax_handler() { return 'guide_ajax_returning'; } \
         function guide_ajax_returning($message, $title = '', $args = array()) { $GLOBALS['guide_ajax'][] = array($message, $args); } \
         add_filter('wp_die_ajax_handler', 'guide_ajax_handler', 99); add_filter('wp_doing_ajax', '__return_true'); \
         $_REQUEST = array('_ajax_nonce' => 'not-a-nonce'); \
         $r = check_ajax_referer('guide', false, true); \
         return false === $r && array(array(-1, array('response' => 403))) === $GLOBALS['guide_ajax'] \
             ?: var_export(array($r, $GLOBALS['guide_ajax']), true);",
    );

    // ----- The admin shell's Nonces: a nonce that can't be made is "", and its cause goes to the area's log.
    support::fresh_secrets(container);
    php.restart_request().unwrap();
    php.eval("speedyspec://users/setup", &single).unwrap();
    php.eval(
        "speedyspec://users/throwing_life",
        "function guide_life_throws() { throw new RuntimeException('guide nonce_life failed'); } \
         add_filter('nonce_life', 'guide_life_throws'); return true;",
    )
    .unwrap();
    let before = support::logged(&booted.log, speedyspec_wp_users_php::NONCE_FAILED);
    let made = nonces.create("guide-admin");
    let lines: Vec<String> = booted
        .log
        .borrow()
        .iter()
        .filter(|(e, _)| e == speedyspec_wp_users_php::NONCE_FAILED)
        .map(|(_, d)| d.clone())
        .collect();
    let after_php = php.eval(
        "speedyspec://users/after",
        "remove_filter('nonce_life', 'guide_life_throws'); return 10 === strlen(wp_create_nonce('guide-admin'));",
    );
    support::check(
        &mut failures,
        "admin_nonce_failure_is_logged",
        made.is_empty()
            && lines.len() == before + 1
            && lines
                .last()
                .is_some_and(|d| d.contains("guide nonce_life failed"))
            && matches!(after_php, Ok(Value::Bool(true))),
        (made.len(), lines.len() - before, &after_php),
    );

    // ----- Keys from Rust honour a PHP-bound SaltSource, as wp_salt() and wp_hash() do.
    php.restart_request().unwrap();
    php.eval("speedyspec://users/setup", &single).unwrap();
    php.eval(
        "speedyspec://users/bind_salt",
        "final class Guide_Rust_Salt implements SpeedySpec\\WpUsers\\SaltSource { \
             public function wp_salt($scheme) { return 'guide-salt-' . $scheme; } } \
         SpeedySpec\\Container\\Container::getInstance()->bind('SpeedySpec\\WpUsers\\SaltSource', fn () => new Guide_Rust_Salt(), true); \
         return true;",
    )
    .unwrap();
    let keys = container
        .make_port::<dyn Keys>(KEYS)
        .expect("the area binds the keys");
    let bound_salt = keys.salt("auth").map(|k| k.expose() == b"guide-salt-auth");
    let bound_hash = keys.hash(b"guide", "auth", "md5");
    let php_hash = php.eval(
        "speedyspec://users/hash",
        "return hash_hmac('md5', 'guide', 'guide-salt-auth') === wp_hash('guide');",
    );
    let want_hash = php.eval(
        "speedyspec://users/want",
        "return hash_hmac('md5', 'guide', 'guide-salt-auth');",
    );
    support::check(
        &mut failures,
        "rust_keys_honour_a_bound_salt_source",
        matches!(bound_salt, Ok(true))
            && matches!(&want_hash, Ok(Value::Str(w)) if bound_hash.as_deref().ok() == Some(w.as_str()))
            && matches!(php_hash, Ok(Value::Bool(true))),
        (bound_salt.is_ok(), bound_hash.is_ok()),
    );

    // ----- Keys from Rust refuse an empty key: a PHP-bound SaltSource or a `salt` filter answering a falsy value is
    // `UserError::Secrets`, never an empty HMAC key. The PHP door stays RC2's: wp_salt() answers what it was given.
    for (name, code) in [
        (
            "rust_keys_refuse_an_empty_bound_salt_source",
            "final class Guide_Empty_Salt implements SpeedySpec\\WpUsers\\SaltSource { \
                 public function wp_salt($scheme) { return ''; } } \
             SpeedySpec\\Container\\Container::getInstance()->bind('SpeedySpec\\WpUsers\\SaltSource', fn () => new Guide_Empty_Salt(), true); \
             return '' === wp_salt('auth');",
        ),
        (
            "rust_keys_refuse_a_zero_salt_filter",
            "function guide_zero_salt($salt) { return '0'; } add_filter('salt', 'guide_zero_salt'); \
             return '0' === wp_salt('auth');",
        ),
        (
            "rust_keys_refuse_a_null_salt_filter",
            "function guide_null_salt($salt) { return null; } add_filter('salt', 'guide_null_salt'); \
             return null === wp_salt('auth');",
        ),
        (
            "rust_keys_refuse_a_false_salt_filter",
            "function guide_false_salt($salt) { return false; } add_filter('salt', 'guide_false_salt'); \
             return false === wp_salt('auth');",
        ),
    ] {
        support::fresh_secrets(container);
        php.restart_request().unwrap();
        php.eval("speedyspec://users/setup", &single).unwrap();
        let php_door = php.eval("speedyspec://users/empty_salt", code);
        let refused = |answer: Result<(), UserError>| matches!(answer, Err(UserError::Secrets(_)));
        let salt = refused(keys.salt("auth").map(|_| ()));
        let hash = refused(keys.hash(b"guide", "auth", "md5").map(|_| ()));
        support::check(
            &mut failures,
            name,
            matches!(php_door, Ok(Value::Bool(true))) && salt && hash,
            (php_door.as_ref().map_err(|e| e.to_string()), salt, hash),
        );
    }

    // ----- Keys::available() first thing in a request: it computes the four schemes without the `salt` filter, so it
    // answers from the Secrets API, not from what the request happened to compute, and a later wp_salt() fires the
    // one `salt` call RC2 makes.
    for (name, down) in [
        ("available_first_with_secrets_up", false),
        ("available_first_with_secrets_down", true),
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
        php.eval("speedyspec://users/setup", &single).unwrap();
        php.eval(
            "speedyspec://users/count_salt",
            "function guide_count_salt($salt, $scheme) { $GLOBALS['guide_salts'][] = $scheme; return $salt; } \
             $GLOBALS['guide_salts'] = array(); add_filter('salt', 'guide_count_salt', 10, 2); return true;",
        )
        .unwrap();
        let before = support::logged(&booted.log, KEYS_UNAVAILABLE);
        let available = keys.available();
        let during = php.eval(
            "speedyspec://users/salts_seen",
            "return implode(',', $GLOBALS['guide_salts']);",
        );
        let later = php.eval(
            "speedyspec://users/later_salt",
            "$salt = wp_salt('auth'); $seen = implode(',', $GLOBALS['guide_salts']); \
             return $seen . ':' . strlen($salt) . ':' . (int) ($salt === wp_salt('auth'));",
        );
        let logged = support::logged(&booted.log, KEYS_UNAVAILABLE) - before;
        container.bind_port::<dyn SecretsStore>(SECRETS_STORE, move |_, _| Ok(store.clone()));
        support::check(
            &mut failures,
            name,
            matches!(available, Ok(a) if a != down)
                && matches!(&during, Ok(Value::Str(s)) if s.is_empty())
                && matches!(&later, Ok(Value::Str(s)) if s == "auth:128:1")
                && logged == usize::from(down),
            (&available, &during, &later, logged),
        );
    }

    // ----- Fail closed: with no Secrets API, each request has stand-in keys of its own that are never stored, a
    // nonce never verifies (not even in its own request), Rust's Keys refuse, and the area logs the failure once per
    // request, with no key in it.
    let store = container
        .make_port::<dyn SecretsStore>(SECRETS_STORE)
        .expect("the Secrets area binds its store");
    let failing: Rc<dyn SecretsStore> = Rc::new(Unavailable);
    container.bind_port::<dyn SecretsStore>(SECRETS_STORE, move |_, _| Ok(failing.clone()));
    let mut previous: Option<(String, String)> = None;
    for request in ["first", "second"] {
        support::fresh_secrets(container);
        php.restart_request().unwrap();
        php.eval("speedyspec://users/setup", &single).unwrap();
        let before = support::logged(&booted.log, KEYS_UNAVAILABLE);
        let earlier = previous
            .as_ref()
            .map(|(_, nonce)| support::literal(nonce))
            .unwrap_or_else(|| "null".into());
        let answer = php.eval(
            "speedyspec://users/fail_closed",
            &format!(
                "wp_set_current_user({ADMIN}); $salt = wp_salt('auth'); $nonce = wp_create_nonce('guide'); \
                 $checks = array(128 === strlen($salt), $salt === wp_salt('auth'), $salt !== wp_salt('nonce'), \
                     false === wp_verify_nonce($nonce, 'guide'), \
                     null === {earlier} || false === wp_verify_nonce({earlier}, 'guide'), \
                     false === get_site_option('auth_key'), false === get_option('auth_key'), \
                     null === SpeedySpec\\Secrets\\get_secret('speedyspec.salt.auth_key')); \
                 return in_array(false, $checks, true) ? array_keys($checks, false, true) : array($salt, $nonce);"
            ),
        );
        let (salt, nonce) = match &answer {
            Ok(Value::Array(pair)) if pair.len() == 2 => match (&pair[0].1, &pair[1].1) {
                (Value::Str(salt), Value::Str(nonce)) => (salt.clone(), nonce.clone()),
                _ => (String::new(), String::new()),
            },
            _ => (String::new(), String::new()),
        };
        let rust_salt = keys.salt("auth").is_err();
        let rust_hash = keys.hash(b"guide", "nonce", "md5").is_err();
        let available = keys.available();
        let lines: Vec<String> = booted
            .log
            .borrow()
            .iter()
            .filter(|(e, _)| e == KEYS_UNAVAILABLE)
            .map(|(_, d)| d.clone())
            .collect();
        let fresh = &lines[before..];
        let differs = previous.as_ref().is_none_or(|(s, _)| *s != salt);
        // Only whether each check held is printed: never the stand-in itself.
        let held = (
            !salt.is_empty(),
            differs,
            rust_salt,
            rust_hash,
            matches!(available, Ok(false)),
            fresh.len() == 1,
            salt.len() == 128
                && fresh
                    .iter()
                    .all(|d| !d.contains(&salt[..64]) && !d.contains(&salt[64..])),
        );
        support::check(
            &mut failures,
            &format!("fail_closed_{request}_request"),
            held == (true, true, true, true, true, true, true),
            (held, answer.as_ref().err().map(|e| e.to_string())),
        );
        previous = Some((salt, nonce));
    }
    container.bind_port::<dyn SecretsStore>(SECRETS_STORE, move |_, _| Ok(store.clone()));

    // ----- A file the area installs before keys.php fails: the request goes on without keys.php (pluggable.php's own
    // keys would then run over the option rows), and the area's log says so, naming the file, as it does for keys.php.
    for (file, declared) in [
        ("installing the roles and capabilities failed", "vars"),
        (
            "installing WP_User and the user functions failed",
            "user_props",
        ),
        ("installing the current-user functions failed", "set_global"),
        (
            "installing WP_User_Query and the user counts failed",
            "query_props",
        ),
        ("installing the user write functions failed", "insert_data"),
        ("installing the keys and nonces failed", "stop"),
    ] {
        support::preamble(&format!(
            "namespace SpeedySpec\\WpUsers\\Php {{ function {declared}() {{}} }}"
        ));
        let before = support::logged(&booted.log, speedyspec_wp_users_php::KEYS_INSTALL_FAILED);
        let restarted = php.restart_request();
        support::preamble("");
        let lines: Vec<String> = booted
            .log
            .borrow()
            .iter()
            .filter(|(e, _)| e == speedyspec_wp_users_php::KEYS_INSTALL_FAILED)
            .map(|(_, d)| d.clone())
            .collect();
        let native = php.eval(
            "speedyspec://users/keys_installed",
            "return function_exists('wp_salt');",
        );
        support::check(
            &mut failures,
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
    php.restart_request().unwrap();

    support::finish(failures);
}

/// A Secrets API whose backend never answers.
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

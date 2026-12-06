//! pluggable.php's keys, nonces and referer checks, native, in a worker with the Secrets area on memory storage and a
//! fixed master key, over the prepared release with `compat/users-keys`' fixture loaded: the seven functions have
//! WordPress 7.2-RC2's shape and come from the area's file, every port's PHP interface is declared, a nonce made as a user (or logged out) verifies as that
//! user only, the keys live in the Secrets API and never in an option row, the referer checks stop through
//! `wp_die()`'s handler as RC2 stops, and the admin shell's `Nonces` agree with the PHP functions. PHP boots once per
//! process (`harness = false`); each case is a request.
//!
//! Needs MySQL (`SPEEDYSPEC_TEST_MYSQL_URL`); without it the test reports that it was skipped.

mod support;

use speedyspec_php_ext::Value;
use speedyspec_wp_users_contracts::{NONCES, Nonces};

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

    support::finish(failures);
}

//! An exception thrown in a role, capability, user, key or nonce hook reaches the caller unchanged, and leaves what
//! WordPress leaves.
//!
//! Needs MySQL (`SPEEDYSPEC_TEST_MYSQL_URL`); without it the test reports that it was skipped.

mod support;

use speedyspec_php_serialize::{PhpKey, PhpValue, from_hook_value};
use speedyspec_wp_users_contracts::{CAPABILITIES, Capabilities};

fn main() {
    let Some(url) = support::mysql("users_errors") else {
        return;
    };
    let booted = support::boot(&url);
    let php = &booted.php;
    let setup = support::fixture_code(&support::prepared(), false);
    let mut failures = 0;
    let mut yes = |name: &str, code: &str| support::yes(php, &setup, &mut failures, name, code);
    let throws = |hook: &str, accepted: u8, call: &str| {
        format!(
            "class Guide_Thrown extends RuntimeException {{}} \
             function guide_throw(...$a) {{ throw new Guide_Thrown('from {hook}'); }} \
             add_filter('{hook}', 'guide_throw', 10, {accepted}); \
             try {{ {call}; return false; }} catch (Guide_Thrown $e) {{ return 'from {hook}' === $e->getMessage(); }}"
        )
    };
    yes(
        "map_meta_cap_throws",
        &throws("map_meta_cap", 4, "map_meta_cap('edit_posts', 1)"),
    );
    yes(
        "auth_meta_throws",
        &throws(
            "auth_post_meta_public_key",
            6,
            "map_meta_cap('edit_post_meta', 1, $GLOBALS['speedyspec_compat_caps_ids']['post:publish'], 'public_key')",
        ),
    );
    yes(
        "role_has_cap_throws",
        &throws("role_has_cap", 3, "get_role('author')->has_cap('read')"),
    );
    yes(
        "wp_roles_init_throws_after_the_objects",
        &format!(
            "{} ",
            throws("wp_roles_init", 1, "$GLOBALS['wp_roles']->init_roles()")
                .replace("return 'from wp_roles_init' === $e->getMessage();", "return 'from wp_roles_init' === $e->getMessage() && get_role('author') instanceof WP_Role;")
        ),
    );
    // Option filters that throw while roles are saved or read: the exception reaches the caller unchanged, and the
    // option keeps what it had (the filter runs before the write).
    yes(
        "pre_update_option_throws_from_add_role",
        &throws(
            "pre_update_option_wp_user_roles",
            3,
            "add_role('temp', 'Temp', array('read'))",
        )
        .replace(
            "return 'from pre_update_option_wp_user_roles' === $e->getMessage();",
            "return 'from pre_update_option_wp_user_roles' === $e->getMessage() && !isset(get_option('wp_user_roles')['temp']);",
        ),
    );
    yes(
        "option_filter_throws_from_new_roles",
        &throws("option_wp_user_roles", 2, "new WP_Roles()"),
    );
    // The super-admin actions, on multisite: a throw in grant_super_admin leaves site_admins alone; one in
    // revoked_super_admin comes after the write, as in WordPress.
    let multisite = support::fixture_code(&support::prepared(), true);
    let ed = "$GLOBALS['speedyspec_compat_caps_ids']['user:ed']";
    support::yes(
        php,
        &multisite,
        &mut failures,
        "grant_super_admin_throws_before_the_write",
        &throws("grant_super_admin", 1, &format!("grant_super_admin({ed})")).replace(
            "return 'from grant_super_admin' === $e->getMessage();",
            "return 'from grant_super_admin' === $e->getMessage() && !in_array('ed', get_super_admins(), true);",
        ),
    );
    support::yes(
        php,
        &multisite,
        &mut failures,
        "revoked_super_admin_throws_after_the_write",
        &format!("grant_super_admin({ed}); {}", throws("revoked_super_admin", 1, &format!("revoke_super_admin({ed})")))
            .replace(
                "return 'from revoked_super_admin' === $e->getMessage();",
                "return 'from revoked_super_admin' === $e->getMessage() && !in_array('ed', get_super_admins(), true);",
            ),
    );

    // The user read functions, over compat/users-read's fixture: a callback's exception reaches the caller unchanged.
    let root = support::prepared();
    let read = support::area_fixture_code("users-read", &root, false);
    let read_multisite = support::area_fixture_code("users-read", &root, true);
    let user = |label: &str| format!("$GLOBALS['speedyspec_compat_users_ids']['user:{label}']");
    let (ed, au) = (user("ed"), user("au"));
    for (name, setup, code) in [
        (
            "user_has_cap_throws",
            &read,
            throws("user_has_cap", 4, &format!("user_can({ed}, 'edit_posts')")),
        ),
        (
            "sanitize_user_throws_from_get_user_by",
            &read,
            throws("sanitize_user", 3, "get_user_by('login', 'ed')"),
        ),
        (
            "query_throws_inside_get_data_by",
            &read,
            throws("query", 1, &format!("WP_User::get_data_by('id', {ed})")),
        ),
        (
            "clean_user_cache_throws",
            &read,
            throws("clean_user_cache", 2, &format!("clean_user_cache({ed})")),
        ),
        (
            // Only multisite reaches the filter: a single site's answer returns before it (user.php L1097).
            "get_blogs_of_user_throws",
            &read_multisite,
            throws("get_blogs_of_user", 3, &format!("get_blogs_of_user({ed})")),
        ),
        (
            "can_add_user_to_blog_throws",
            &read_multisite,
            throws(
                "can_add_user_to_blog",
                4,
                &format!("add_user_to_blog(2, {au}, 'editor')"),
            ),
        ),
        (
            "set_user_role_throws",
            &read,
            throws(
                "set_user_role",
                3,
                &format!("(new WP_User({au}))->set_role('editor')"),
            ),
        ),
    ] {
        support::yes(php, setup, &mut failures, name, &code);
    }
    // An object whose serialize() output speedyspec-php-serialize can't read back (a class name that isn't UTF-8,
    // which PHP allows) is an Error, never a silent null that writes nothing.
    support::yes(
        php,
        &read,
        &mut failures,
        "unreadable_serialized_meta_throws",
        &format!(
            "eval(\"final class Guide_\\xE9 {{}}\"); $class = \"Guide_\\xE9\"; \
             try {{ update_user_meta({ed}, 'guide_k', new $class()); return false; }} \
             catch (Error $e) {{ return str_contains($e->getMessage(), 'serialize') \
                 && '' === get_user_meta({ed}, 'guide_k', true); }}"
        ),
    );

    // The current user, over compat/users-current's fixture: an exception from determine_current_user,
    // set_current_user, user_has_cap (inside current_user_can()) or switch_blog (inside current_user_can_for_site(),
    // thrown on the restore, so the site is back) reaches the caller unchanged.
    let current = support::area_fixture_code("users-current", &root, false);
    let current_multisite = support::area_fixture_code("users-current", &root, true);
    let named = |label: &str| format!("$GLOBALS['speedyspec_compat_users_ids']['user:{label}']");
    for (name, setup, code) in [
        (
            "determine_current_user_throws",
            &current,
            throws(
                "determine_current_user",
                1,
                "$GLOBALS['current_user'] = null; wp_get_current_user()",
            ),
        ),
        (
            "set_current_user_throws",
            &current,
            throws(
                "set_current_user",
                0,
                &format!("wp_set_current_user({})", named("admin")),
            ),
        ),
        (
            "user_has_cap_throws_inside_current_user_can",
            &current,
            throws(
                "user_has_cap",
                4,
                &format!(
                    "wp_set_current_user({}); current_user_can('edit_posts')",
                    named("ed")
                ),
            ),
        ),
        (
            "switch_blog_throws_inside_current_user_can_for_site",
            &current_multisite,
            format!(
                "class Guide_Thrown extends RuntimeException {{}} \
                 function guide_throw_on_restore($new, $old, $context) {{ if ('restore' === $context) {{ throw new Guide_Thrown('from switch_blog'); }} }} \
                 wp_set_current_user({}); add_action('switch_blog', 'guide_throw_on_restore', 10, 3); \
                 try {{ current_user_can_for_site(2, 'edit_posts'); return false; }} \
                 catch (Guide_Thrown $e) {{ return 'from switch_blog' === $e->getMessage() && 1 === get_current_blog_id(); }}",
                named("ed")
            ),
        ),
    ] {
        support::yes(php, setup, &mut failures, name, &code);
    }

    // A Rust caller of the capabilities port: a throwing callback answers an error, and the next call, with the
    // callback gone, answers normally (nothing from the first call is left parked).
    php.restart_request().unwrap();
    php.eval("speedyspec://users/setup", &setup).unwrap();
    php.eval(
        "speedyspec://users/throwing",
        "function guide_rust_throw($caps) { throw new RuntimeException('from map_meta_cap'); } \
         add_filter('map_meta_cap', 'guide_rust_throw'); return true;",
    )
    .unwrap();
    let capabilities = booted
        .container
        .make_port::<dyn Capabilities>(CAPABILITIES)
        .expect("bound");
    let cap = PhpValue::Str(b"edit_posts".to_vec());
    let first = capabilities.map_meta_cap(&cap, &PhpValue::Int(1), &[]);
    support::check(
        &mut failures,
        "rust_caller_gets_the_error",
        first.is_err(),
        &first,
    );
    php.eval(
        "speedyspec://users/unthrow",
        "remove_filter('map_meta_cap', 'guide_rust_throw'); return true;",
    )
    .unwrap();
    let second = capabilities.map_meta_cap(&cap, &PhpValue::Int(1), &[]);
    let edit_posts = PhpValue::Array(vec![(PhpKey::Int(0), cap.clone())]);
    support::check(
        &mut failures,
        "rust_caller_recovers",
        matches!(&second, Ok(v) if from_hook_value(v).ok() == Some(edit_posts.clone())),
        &second,
    );
    // The user query's hooks: each exception reaches the caller unchanged, and the object holds what RC2 had set.
    let query_setup = support::area_fixture_code("users-query", &support::prepared(), false);
    for (hook, accepted, holds) in [
        (
            "pre_get_users",
            1,
            "'ed' === $q->query_vars['search'] && null === $q->query_fields",
        ),
        (
            "user_search_columns",
            3,
            "is_string($q->query_orderby) && null === $q->request",
        ),
        (
            "get_meta_sql",
            6,
            "$q->meta_query instanceof WP_Meta_Query && null === $q->query_orderby",
        ),
        (
            "pre_user_query",
            1,
            "str_contains($q->query_where, 'user_login LIKE') && null === $q->request",
        ),
        ("users_pre_query", 2, "null === $q->request"),
        (
            "found_users_query",
            2,
            "is_string($q->request) && 0 === $q->get_total()",
        ),
    ] {
        let code = format!(
            "class Guide_Thrown extends RuntimeException {{}} \
             function guide_throw(...$a) {{ throw new Guide_Thrown('from {hook}'); }} \
             add_filter('{hook}', 'guide_throw', 10, {accepted}); \
             $q = new WP_User_Query(); \
             try {{ $q->prepare_query(array('search' => 'ed', 'meta_key' => 'rank', 'fields' => 'ID')); $q->query(); return false; }} \
             catch (Guide_Thrown $e) {{ return 'from {hook}' === $e->getMessage() && {holds}; }}"
        );
        support::yes(
            php,
            &query_setup,
            &mut failures,
            &format!("{hook}_throws"),
            &code,
        );
    }
    // The counts' hooks: each exception reaches the caller unchanged; a switch_blog exception inside count_users()
    // leaves the site switched, as WordPress leaves it.
    let multi_query = support::area_fixture_code("users-query", &support::prepared(), true);
    // switch_to_blog() fires switch_blog after switching, so its exception leaves site 2 current, as in WordPress.
    for (hook, accepted, call, blog) in [
        ("pre_count_users", 3, "count_users()", 1),
        ("wp_is_large_user_count", 3, "wp_is_large_user_count()", 1),
        ("get_usernumposts", 4, "count_user_posts(1)", 1),
        (
            "pre_count_many_users_posts",
            4,
            "count_many_users_posts(array(1))",
            1,
        ),
        ("switch_blog", 3, "count_users('time', 2)", 2),
    ] {
        let code = format!(
            "class Guide_Thrown extends RuntimeException {{}} \
             function guide_throw(...$a) {{ throw new Guide_Thrown('from {hook}'); }} \
             add_filter('{hook}', 'guide_throw', 10, {accepted}); \
             try {{ {call}; return false; }} \
             catch (Guide_Thrown $e) {{ return 'from {hook}' === $e->getMessage() && {blog} === get_current_blog_id(); }}"
        );
        support::yes(
            php,
            &multi_query,
            &mut failures,
            &format!("{hook}_throws"),
            &code,
        );
    }
    // The writes' hooks: each exception reaches the caller unchanged, and what RC2 had written before it stays.
    let write_setup = support::area_fixture_code("users-write", &support::prepared(), false);
    let ed = "$GLOBALS['speedyspec_compat_users_ids']['user:ed']";
    let au = "$GLOBALS['speedyspec_compat_users_ids']['user:au']";
    let new_user = "wp_insert_user(array('user_login' => 'g_err', 'user_pass' => 'x', \
                    'user_email' => 'g_err@example.org'))";
    let made = "username_exists('g_err')";
    for (hook, accepted, call, after) in [
        (
            "pre_user_login",
            1,
            new_user.to_owned(),
            format!("false === {made}"),
        ),
        (
            "wp_pre_insert_user_data",
            4,
            new_user.to_owned(),
            format!("false === {made}"),
        ),
        (
            "insert_user_meta",
            4,
            new_user.to_owned(),
            format!("is_int({made}) && '' === get_user_meta({made}, 'nickname', true)"),
        ),
        (
            "user_register",
            2,
            new_user.to_owned(),
            format!("array('subscriber') === get_userdata({made})->roles"),
        ),
        (
            "profile_update",
            3,
            format!("wp_update_user(array('ID' => {ed}, 'display_name' => 'Changed'))"),
            format!("'Changed' === get_userdata({ed})->display_name"),
        ),
        (
            "delete_user",
            3,
            format!("wp_delete_user({au})"),
            format!("false !== get_userdata({au})"),
        ),
        (
            "registration_errors",
            3,
            "register_new_user('g_reg', 'g_reg@example.org')".to_owned(),
            "false === username_exists('g_reg')".to_owned(),
        ),
        (
            "pre_wp_mail",
            2,
            format!("wp_update_user(array('ID' => {ed}, 'user_pass' => 'a-new-passphrase'))"),
            format!("wp_check_password('a-new-passphrase', get_userdata({ed})->user_pass, {ed})"),
        ),
    ] {
        let code = format!(
            "class Guide_Thrown extends RuntimeException {{}} \
             function guide_throw(...$a) {{ throw new Guide_Thrown('from {hook}'); }} \
             add_filter('{hook}', 'guide_throw', 10, {accepted}); \
             try {{ {call}; return false; }} \
             catch (Guide_Thrown $e) {{ remove_filter('{hook}', 'guide_throw', 10); \
                 return 'from {hook}' === $e->getMessage() && {after}; }}"
        );
        support::yes(
            php,
            &write_setup,
            &mut failures,
            &format!("{hook}_throws_from_the_writes"),
            &code,
        );
    }
    // The keys' and nonces' hooks: the very object thrown reaches the caller, through the native functions.
    let keys_setup = support::area_fixture_code("users-keys", &support::prepared(), false);
    support::yes(
        php,
        &keys_setup,
        &mut failures,
        "keys_are_the_areas",
        "return (new ReflectionFunction('wp_salt'))->getFileName() === 'speedyspec://wp-users-keys';",
    );
    let admin = "wp_set_current_user($GLOBALS['speedyspec_compat_keys_ids']['user:admin'])";
    for (hook, accepted, call) in [
        ("salt", 2, "wp_salt('auth')".to_owned()),
        ("nonce_life", 2, "wp_create_nonce('guide')".to_owned()),
        (
            "nonce_user_logged_out",
            2,
            "wp_set_current_user(0); wp_create_nonce('guide')".to_owned(),
        ),
        (
            "wp_verify_nonce_failed",
            4,
            format!("{admin}; wp_verify_nonce('not-a-nonce', 'guide')"),
        ),
        (
            "check_admin_referer",
            2,
            format!(
                "{admin}; $_REQUEST = array('_wpnonce' => wp_create_nonce('guide')); \
                 check_admin_referer('guide')"
            ),
        ),
        (
            "check_ajax_referer",
            2,
            format!(
                "{admin}; $_REQUEST = array('_ajax_nonce' => wp_create_nonce('guide')); \
                 check_ajax_referer('guide')"
            ),
        ),
    ] {
        let code = format!(
            "class Guide_Thrown extends RuntimeException {{}} \
             function guide_throw(...$a) {{ throw $GLOBALS['guide_thrown'] = new Guide_Thrown('from {hook}'); }} \
             add_filter('{hook}', 'guide_throw', 10, {accepted}); \
             try {{ {call}; return false; }} \
             catch (Guide_Thrown $e) {{ remove_filter('{hook}', 'guide_throw', 10); \
                 return $GLOBALS['guide_thrown'] === $e && 'from {hook}' === $e->getMessage(); }}"
        );
        support::yes(
            php,
            &keys_setup,
            &mut failures,
            &format!("{hook}_throws_from_the_keys"),
            &code,
        );
    }
    // A `speedyspec_secret_changed` callback that throws while the first wp_salt() creates a key: the one Secrets
    // path that doesn't fail closed. The very object reaches the caller, and the created secret stays stored.
    support::fresh_secrets(&booted.container);
    support::yes(
        php,
        &keys_setup,
        &mut failures,
        "speedyspec_secret_changed_throws_from_the_first_salt",
        "class Guide_Thrown extends RuntimeException {} \
         function guide_throw(...$a) { throw $GLOBALS['guide_thrown'] = new Guide_Thrown('from speedyspec_secret_changed'); } \
         add_action('speedyspec_secret_changed', 'guide_throw', 10, 6); \
         try { wp_salt('auth'); return 'returned'; } \
         catch (Guide_Thrown $e) { remove_action('speedyspec_secret_changed', 'guide_throw', 10); \
             return $GLOBALS['guide_thrown'] === $e && 'from speedyspec_secret_changed' === $e->getMessage() \
                 && null !== SpeedySpec\\Secrets\\get_secret('speedyspec.salt.auth_key') \
                 ?: 'the secret is not stored'; }",
    );
    support::finish(failures);
}

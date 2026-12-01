//! The parse natives in a bare worker: only stock `class-wp-query.php` is loaded, so no taxonomy, user, pluggable,
//! formatting, post or l10n function is declared, and every port to that code gives its contract's neutral answer
//! (the `No*` and `Plain*` adapters of `speedyspec-wp-query`).
//!
//! - Query vars naming a category, a tag, a custom taxonomy and an author leave `tax_query` null, `is_category` and
//!   `is_tax` false, `is_author` true, and nothing queried.
//! - An anonymous search keeps its `post_password = ''` clause.
//! - `p` makes a single post, as for post-only queries.
//! - Each port the container holds answers what its neutral adapter answers, for the same arguments.
//!
//! The run natives in the same bare worker (no comment, post, menu, formatting, l10n or MIME type function):
//!
//! - the home comment feed runs its comment SQL and finds no comments; a home query that is not a comment feed runs
//!   no comment SQL (RC2 L2841 needs `is_comment_feed && ! is_singular`);
//! - `post_name__in` goes through `sanitize_title_for_query`'s neutral, which fails closed (`IN ('','about')`);
//! - the sticky posts' nested `get_posts()` adds none, `post_mime_type` adds no `WHERE`, and `remove_all_filters()`
//!   undeclared is harmless;
//! - every port method the run side added (and each reused contract's method its adapters answer) is asked
//!   directly and answers what its neutral adapter answers; a list of the methods asked must name every one.
//!
//! Each case runs in a fresh request. Needs MySQL (`SPEEDYSPEC_TEST_MYSQL_URL`, database `<database>_query_fallbacks`).

mod support;

use std::rc::Rc;

use std::collections::BTreeSet;

use speedyspec_php_serialize::{PhpKey, PhpValue};
use speedyspec_wp_hooks_contracts::HookValue;
use speedyspec_wp_i18n_contracts::LocaleStrings;
use speedyspec_wp_posts_contracts::{Clock, PostQuery, PostStatuses, PostTypes};
use speedyspec_wp_query::{
    NoComments, NoHookRegistry, NoMenuItems, NoMimeTypes, NoObjectStrings, NoPostObjects,
    NoPostStatuses, NoPostTypes, NoRequest, NoStickies, NoTaxonomies, NoTerms, NoTranslations,
    NobodyLoggedIn, PlainFormatting, PlainObjects, PlainSqlText, PlainStrings, UtcClock,
};
use speedyspec_wp_query_contracts::{
    COMMENTS, Comments, Formatting, HookRegistry, MenuItems, Notices, ObjectStrings, ObjectValues,
    PostMimeTypes, PostObjects, QueryClock, Request, SqlText, TAX_QUERY, TERMS, TaxQuery, Terms,
    Translator, USERS, Users,
};
use speedyspec_wp_query_php::{
    CLOCK, FORMATTING, HOOK_REGISTRY, LOCALE_STRINGS, MENU_ITEMS, NOTICES, OBJECT_STRINGS,
    OBJECT_VALUES, POST_MIME_TYPES, POST_OBJECTS, POST_STATUSES, POST_TYPES, QUERY_CLOCK, REQUEST,
    SQL_TEXT, STICKY_POSTS, TRANSLATOR, from_php,
};

/// The natives' namespace, imported in each case.
const USE: &str = "use SpeedySpec\\WpQuery\\Native as N;";

/// The functions and classes the ports reach, none of which a bare worker declares.
const UNDECLARED: &str = r#"
    $functions = array('get_taxonomies', 'get_term', 'get_term_by', 'sanitize_term_field', '_make_cat_compat',
        'get_taxonomies_for_attachments', 'get_object_taxonomies', 'is_user_logged_in', 'get_current_user_id',
        'current_user_can', 'get_user_by', 'get_userdata', 'get_page_by_path', 'get_post', 'get_post_type_object',
        'is_admin', 'wp_is_serving_rest_request', 'wp_parse_args', 'sanitize_title_for_query', 'wp_basename', '_x');
    $declared = array_values(array_filter($functions, 'function_exists'));
    if (class_exists('WP_Tax_Query', false)) { $declared[] = 'WP_Tax_Query'; }
    if (!class_exists('WP_Query', false)) { $declared[] = 'no WP_Query'; }
"#;

fn main() {
    let Some(url) = support::mysql("query_fallbacks") else {
        return;
    };
    let booted = support::boot_stock_class(&url);
    let root = support::prepared_stock();
    let setup = support::bare_code(&root);
    let php = &booted.php;
    let mut failures = 0;
    let mut yes = |name: &str, code: &str| {
        let code = format!("{USE}\n{UNDECLARED}\n{code}");
        support::yes(php, &setup, &mut failures, name, &code)
    };

    yes(
        "nothing_wordpress_declares_is_loaded",
        "return array() === $declared ?: var_export($declared, true);",
    );

    yes(
        "taxonomy_vars_without_the_taxonomy_api",
        r#"
        if (array() !== $declared) { return var_export($declared, true); }
        $q = new WP_Query();
        N\query_parse_query($q, array('cat' => 5, 'tag' => 'a', 'testtax' => 'x', 'author_name' => 'u'));
        $object = N\query_get_queried_object($q);
        return (null === $q->tax_query && false === $q->is_category && false === $q->is_tax
            && false === $q->is_tag && true === $q->is_author && true === $q->is_archive
            && null === $object && null === $q->queried_object && 0 === N\query_get_queried_object_id($q))
            ?: var_export(array($q->tax_query, $q->is_category, $q->is_tax, $q->is_author, $object), true);
        "#,
    );

    yes(
        "anonymous_search_keeps_the_password_clause",
        r#"
        if (array() !== $declared) { return var_export($declared, true); }
        $sql = N\query_parse_search(new WP_Query(),
            array('s' => 'the foo bar', 'sentence' => '', 'exact' => '', 'search_columns' => array()), null);
        // Without _x() the stopwords are WordPress's English list: "the" is dropped, foo and bar searched.
        return (str_contains($sql, "AND (wp_posts.post_password = '')")
            && str_contains($sql, "wp_posts.post_title LIKE '{")
            && 6 === substr_count($sql, ' LIKE ') && !str_contains($sql, 'the'))
            ?: $sql;
        "#,
    );

    yes(
        "p_is_a_single_post",
        r#"
        if (array() !== $declared) { return var_export($declared, true); }
        $q = new WP_Query();
        N\query_parse_query($q, array('p' => '5'));
        return (5 === $q->query_vars['p'] && true === $q->is_single && true === $q->is_singular
            && false === $q->is_home && false === $q->is_404 && null === $q->tax_query
            && null === N\query_get_queried_object($q))
            ?: var_export(array($q->query_vars['p'], $q->is_single, $q->is_singular, $q->is_home), true);
        "#,
    );

    yes(
        "a_string_query_is_parsed_without_wp_parse_args",
        r#"
        if (array() !== $declared) { return var_export($declared, true); }
        // wp_parse_args() is not declared, so the helper does what it does: wp_parse_str() for a string.
        // A bare worker has no formatting area; every real worker's wp_parse_str() is native, so this stands in for
        // it (parse_str() is what it calls before its filter).
        if (!function_exists('wp_parse_str')) {
            eval('function wp_parse_str($input, &$result) { parse_str($input, $result); }');
        }
        $q = new WP_Query();
        N\query_parse_query($q, 'p=5&name=a');
        return (array('p' => '5', 'name' => 'a') === array('p' => (string) $q->query_vars['p'], 'name' => $q->query_vars['name'])
            && true === $q->is_single)
            ?: var_export($q->query_vars, true);
        "#,
    );

    yes(
        "parse_args_does_what_wp_parse_args_does",
        r#"
        if (array() !== $declared) { return var_export($declared, true); }
        // A bare worker has no formatting area; every real worker's wp_parse_str() is native, so this stands in for
        // it (parse_str() is what it calls before its filter).
        if (!function_exists('wp_parse_str')) {
            eval('function wp_parse_str($input, &$result) { parse_str($input, $result); }');
        }
        $o = new stdClass();
        $o->a = 1;
        $f = 'SpeedySpec\\WpQuery\\Php\\query_parse_args';
        return (array('x' => '1', 'y' => array('2')) === $f('x=1&y[]=2')
            && array('a' => 1) === $f($o)
            && array('k' => 'v') === $f(array('k' => 'v')))
            ?: 'wrong';
        "#,
    );

    ports_answer_neutrally(&booted, &setup, &mut failures);
    run_fallbacks(php, &setup, &mut failures);
    run_ports_answer_neutrally(&booted, &setup, &mut failures);
    // Last: it rebinds the registry port.
    remove_all_filters_undeclared_is_harmless(&booted, &setup, &mut failures);

    support::finish(failures);
}

/// Two answers are the same: the same value, or the same error.
fn eq<T: std::fmt::Debug>(ours: &T, neutral: &T) -> bool {
    format!("{ours:?}") == format!("{neutral:?}")
}

fn text(bytes: &[u8]) -> PhpValue {
    PhpValue::Str(bytes.to_vec())
}

/// Every port the parser reaches unported code through, asked directly in the bare worker, answers what its
/// neutral adapter answers.
fn ports_answer_neutrally(booted: &support::Booted, setup: &str, failures: &mut usize) {
    let php = &booted.php;
    php.restart_request().unwrap();
    php.eval("speedyspec://query/setup", setup).unwrap();
    let query = php
        .eval("speedyspec://query/case", "return new WP_Query();")
        .unwrap();
    let container = &booted.container;
    let values = [
        PhpValue::Null,
        PhpValue::Int(5),
        text(b"Cat-A"),
        PhpValue::Array(vec![(PhpKey::Int(0), text(b"x"))]),
    ];
    let mut same = |name: &str, ok: bool, detail: String| {
        support::check(failures, &format!("neutral: {name}"), ok, detail);
    };

    let tax: Rc<dyn TaxQuery> = container.make_port(TAX_QUERY).unwrap();
    let ours = tax.query_var_taxonomies();
    let neutral = NoTaxonomies.query_var_taxonomies();
    same(
        "query_var_taxonomies",
        eq(&ours, &neutral),
        format!("{ours:?}"),
    );
    for value in &values {
        let ours = tax.build(value);
        let neutral = NoTaxonomies.build(value);
        same("build", eq(&ours, &neutral), format!("{ours:?}"));
        let ours = tax.get_sql(value, b"wp_posts", b"ID");
        let neutral = NoTaxonomies.get_sql(value, b"wp_posts", b"ID");
        same("get_sql", eq(&ours, &neutral), format!("{ours:?}"));
    }

    let terms: Rc<dyn Terms> = container.make_port(TERMS).unwrap();
    for value in &values {
        for (name, ours, neutral) in [
            (
                "get_term",
                terms.get_term(value, b"category"),
                NoTerms.get_term(value, b"category"),
            ),
            (
                "get_term_by",
                terms.get_term_by(&text(b"slug"), value, b"category"),
                NoTerms.get_term_by(&text(b"slug"), value, b"category"),
            ),
            (
                "sanitize_term_slug",
                terms.sanitize_term_slug(value, b"category"),
                NoTerms.sanitize_term_slug(value, b"category"),
            ),
            (
                "make_cat_compat",
                terms.make_cat_compat(value),
                NoTerms.make_cat_compat(value),
            ),
            (
                "object_taxonomies",
                terms.object_taxonomies(value),
                NoTerms.object_taxonomies(value),
            ),
        ] {
            same(name, eq(&ours, &neutral), format!("{value:?}: {ours:?}"));
        }
    }
    let ours = terms.taxonomies_for_attachments();
    same(
        "taxonomies_for_attachments",
        eq(&ours, &NoTerms.taxonomies_for_attachments()),
        format!("{ours:?}"),
    );

    let users: Rc<dyn Users> = container.make_port(USERS).unwrap();
    let pairs = [
        (
            "is_user_logged_in",
            format!("{:?}", users.is_user_logged_in()),
            format!("{:?}", NobodyLoggedIn.is_user_logged_in()),
        ),
        (
            "get_current_user_id",
            format!("{:?}", users.get_current_user_id()),
            format!("{:?}", NobodyLoggedIn.get_current_user_id()),
        ),
        (
            "current_user_can",
            format!(
                "{:?}",
                users.current_user_can(&text(b"read_private_posts"), &values)
            ),
            format!(
                "{:?}",
                NobodyLoggedIn.current_user_can(&text(b"read_private_posts"), &values)
            ),
        ),
    ];
    for (name, ours, neutral) in pairs {
        same(name, ours == neutral, ours);
    }
    for value in &values {
        let ours = users.get_user_by(b"slug", value);
        same(
            "get_user_by",
            eq(&ours, &NobodyLoggedIn.get_user_by(b"slug", value)),
            format!("{ours:?}"),
        );
        let ours = users.get_userdata(value);
        same(
            "get_userdata",
            eq(&ours, &NobodyLoggedIn.get_userdata(value)),
            format!("{ours:?}"),
        );
    }

    let posts: Rc<dyn PostObjects> = container.make_port(POST_OBJECTS).unwrap();
    for value in &values {
        for (name, ours, neutral) in [
            (
                "page_by_path",
                posts.page_by_path(value, b"page"),
                NoPostObjects.page_by_path(value, b"page"),
            ),
            (
                "get_post",
                posts.get_post(value),
                NoPostObjects.get_post(value),
            ),
            (
                "post_type_object",
                posts.post_type_object(value),
                NoPostObjects.post_type_object(value),
            ),
        ] {
            same(name, eq(&ours, &neutral), format!("{value:?}: {ours:?}"));
        }
    }

    let request: Rc<dyn Request> = container.make_port(REQUEST).unwrap();
    let pairs = [
        (
            "is_admin",
            format!("{:?}", request.is_admin()),
            format!("{:?}", NoRequest.is_admin()),
        ),
        (
            "is_serving_rest_request",
            format!("{:?}", request.is_serving_rest_request()),
            format!("{:?}", NoRequest.is_serving_rest_request()),
        ),
        (
            "get_param_is_empty",
            format!("{:?}", request.get_param_is_empty(b"s")),
            format!("{:?}", NoRequest.get_param_is_empty(b"s")),
        ),
        (
            "is_main_query of null",
            format!("{:?}", request.is_main_query(&HookValue::Null)),
            format!("{:?}", NoRequest.is_main_query(&HookValue::Null)),
        ),
        (
            "is_main_query of a query",
            format!("{:?}", request.is_main_query(&query)),
            format!("{:?}", NoRequest.is_main_query(&query)),
        ),
    ];
    for (name, ours, neutral) in pairs {
        same(name, ours == neutral, ours);
    }

    let formatting: Rc<dyn Formatting> = container.make_port(FORMATTING).unwrap();
    // Only an array is the neutral answer for parse_args as it is: any other value is handled as wp_parse_args()
    // handles it (an object's properties, wp_parse_str() for the rest), checked in the two yes() cases above.
    for value in values.iter().chain([&text(b"cat=5&tag=a")]) {
        let not_array = !matches!(value, PhpValue::Array(_));
        for (name, ours, neutral) in [
            (
                "parse_args",
                if not_array {
                    Ok(PhpValue::Null)
                } else {
                    formatting.parse_args(value)
                },
                if not_array {
                    Ok(PhpValue::Null)
                } else {
                    PlainFormatting.parse_args(value)
                },
            ),
            (
                "sanitize_title_for_query",
                formatting.sanitize_title_for_query(value),
                PlainFormatting.sanitize_title_for_query(value),
            ),
            (
                "basename",
                formatting.basename(value),
                PlainFormatting.basename(value),
            ),
        ] {
            same(name, eq(&ours, &neutral), format!("{value:?}: {ours:?}"));
        }
    }
    // PHP's own mb_strtolower() is always declared, so only ASCII is compared with the neutral lowercasing.
    let ours = formatting.search_lowercase(b"Foo BAR");
    same(
        "search_lowercase",
        eq(&ours, &PlainFormatting.search_lowercase(b"Foo BAR")),
        format!("{ours:?}"),
    );

    let translator: Rc<dyn Translator> = container.make_port(TRANSLATOR).unwrap();
    let ours = translator.translate_with_context(
        "about,an,are",
        "Comma-separated list of search stopwords in your language",
    );
    same(
        "translate_with_context",
        eq(
            &ours,
            &NoTranslations.translate_with_context(
                "about,an,are",
                "Comma-separated list of search stopwords in your language",
            ),
        ),
        format!("{ours:?}"),
    );

    objects_answer_neutrally(booted, &values, failures);
}

/// The objects and object strings ports: their PHP targets are the language itself, so each answers the neutral
/// adapter's answer for every argument that is not an object, and for a live object where the contract documents
/// one (an object without properties, without `__toString()`, of another class).
fn objects_answer_neutrally(booted: &support::Booted, values: &[PhpValue], failures: &mut usize) {
    let php = &booted.php;
    let empty = php
        .eval("speedyspec://query/case", "return new stdClass();")
        .unwrap();
    let empty = from_php(&empty).unwrap();
    let container = &booted.container;
    let objects: Rc<dyn ObjectValues> = container.make_port(OBJECT_VALUES).unwrap();
    let strings: Rc<dyn ObjectStrings> = container.make_port(OBJECT_STRINGS).unwrap();
    let mut same = |name: &str, ok: bool, detail: String| {
        support::check(failures, &format!("neutral: {name}"), ok, detail);
    };
    for value in values.iter().chain([&empty]) {
        let live = std::ptr::eq(value, &empty);
        let kind = if live {
            "a live stdClass"
        } else {
            "a plain value"
        };
        let ours = objects.property(value, b"term_id");
        let neutral = PlainObjects.property(value, b"term_id");
        same(
            &format!("property of {kind}"),
            eq(&ours, &neutral),
            format!("{value:?}: {ours:?}"),
        );
        let ours = objects.instance_of(value, "WP_Error");
        same(
            &format!("instance_of of {kind}"),
            ours == PlainObjects.instance_of(value, "WP_Error"),
            format!("{value:?}: {ours:?}"),
        );
        let ours = objects.public_properties(value);
        let neutral = PlainObjects.public_properties(value);
        same(
            &format!("public_properties of {kind}"),
            eq(&ours, &neutral),
            format!("{value:?}: {ours:?}"),
        );
        let ours = objects.first_property(value);
        let neutral = PlainObjects.first_property(value);
        same(
            &format!("first_property of {kind}"),
            eq(&ours, &neutral),
            format!("{value:?}: {ours:?}"),
        );
        let ours = objects.array_cast(value);
        let neutral = PlainObjects.array_cast(value);
        same(
            &format!("array_cast of {kind}"),
            eq(&ours, &neutral),
            format!("{value:?}: {ours:?}"),
        );
        let ours = strings.to_string(value);
        let neutral = NoObjectStrings.to_string(value);
        same(
            &format!("to_string of {kind}"),
            eq(&ours, &neutral),
            format!("{value:?}: {ours:?}"),
        );
        // serialize()'s neutral answer is speedyspec-php-serialize's bytes, which a live object's marker does not
        // have: only plain values are compared.
        if !live {
            let ours = objects.serialize(value);
            let neutral = PlainObjects.serialize(value);
            same(
                "serialize",
                eq(&ours, &neutral),
                format!("{value:?}: {ours:?}"),
            );
        }
    }
}

/// The functions the run side's ports reach, none of which a bare worker declares.
const RUN_UNDECLARED: &str = r#"
    $functions = array('_prime_comment_caches', 'get_comment', 'update_menu_item_cache', 'wp_post_mime_type_where',
        'esc_sql', 'get_posts', 'current_time', 'get_date_from_gmt', 'get_gmt_from_date', '__',
        '_deprecated_argument', '_deprecated_function', 'get_post_status', '_prime_post_caches',
        '_prime_post_parent_id_caches', 'update_post_caches', 'wp_queue_posts_for_term_meta_lazyload',
        'wp_using_ext_object_cache', 'sanitize_title_for_query', 'get_post');
    // remove_all_filters() is the native Hook API's, declared in every worker; its undeclared case is the neutral
    // registry bound in its place (remove_all_filters_undeclared_is_harmless).
    $run_declared = array_values(array_filter($functions, 'function_exists'));
"#;

/// The tables the run cases read, made in the case's own database, and the helpers they hook. A bare worker has no
/// schema: the comment feed needs `wp_comments` joined to `wp_posts` to find a comment id.
const RUN_PREPARE: &str = r#"
    global $wpdb;
    wp_cache_flush();
    $wpdb->query('DROP TABLE IF EXISTS wp_comments');
    $wpdb->query('DROP TABLE IF EXISTS wp_posts');
    $wpdb->query('CREATE TABLE wp_posts (ID bigint unsigned NOT NULL PRIMARY KEY, post_status varchar(20) NOT NULL, '
        . "post_type varchar(20) NOT NULL, post_name varchar(200) NOT NULL DEFAULT '', post_date datetime NOT NULL)");
    $wpdb->query('CREATE TABLE wp_comments (comment_ID bigint unsigned NOT NULL PRIMARY KEY, '
        . 'comment_post_ID bigint unsigned NOT NULL, comment_approved varchar(20) NOT NULL, '
        . 'comment_type varchar(20) NOT NULL, comment_date_gmt datetime NOT NULL)');
    $wpdb->query("INSERT INTO wp_posts VALUES (5, 'publish', 'post', 'about', '2026-01-01 00:00:00')");
    $wpdb->query("INSERT INTO wp_comments VALUES (9, 5, '1', 'comment', '2026-01-01 00:00:00')");
    // No wp_options, and no post statuses registered (the neutral's `AND ()`, as RC2 builds it): their errors are
    // expected here.
    $wpdb->suppress_errors(true);
    $GLOBALS['speedyspec_seen'] = array();
    function speedyspec_seen($sql) { $GLOBALS['speedyspec_seen'][] = $sql; return $sql; }
    function speedyspec_ten() { return 10; }
    function speedyspec_stickies() {
        $GLOBALS['speedyspec_stickies_read'] = ($GLOBALS['speedyspec_stickies_read'] ?? 0) + 1;
        return array(3, 11);
    }
    function speedyspec_no_posts() { return array(); }
    function speedyspec_allow() { return true; }
    function speedyspec_comment_sql() {
        return array_values(array_filter($GLOBALS['speedyspec_seen'],
            static fn ($sql) => str_contains($sql, 'wp_comments')));
    }
    add_filter('pre_option_posts_per_rss', 'speedyspec_ten');
    add_filter('query', 'speedyspec_seen');
"#;

/// The run natives in the bare worker: every port to unported code gives its neutral answer.
fn run_fallbacks(php: &speedyspec_php::Php, setup: &str, failures: &mut usize) {
    let mut yes = |name: &str, code: &str| {
        let code = format!("{USE}\n{UNDECLARED}\n{RUN_UNDECLARED}\n{RUN_PREPARE}\n{code}");
        support::yes(php, setup, failures, name, &code)
    };

    yes(
        "nothing_the_run_side_reaches_is_declared",
        "return array() === $run_declared ?: var_export($run_declared, true);",
    );

    yes(
        "home_comment_feed_without_the_comment_functions",
        r#"
        if (array() !== $run_declared) { return var_export($run_declared, true); }
        $q = new WP_Query();
        N\query_query($q, array('feed' => 'comments-rss2'));
        $comment_sql = speedyspec_comment_sql();
        remove_filter('query', 'speedyspec_seen');
        // The SQL ran and found comment 9: only the comment functions are missing.
        $ids = 1 === count($comment_sql) ? $wpdb->get_col($comment_sql[0]) : null;
        return (true === $q->is_comment_feed && false === $q->is_singular && 1 === $q->query_vars['withcomments']
            && 1 === count($comment_sql)
            && str_starts_with($comment_sql[0], 'SELECT  wp_comments.comment_ID FROM wp_comments JOIN wp_posts')
            && str_ends_with($comment_sql[0], 'ORDER BY comment_date_gmt DESC LIMIT 10')
            && array('9') === $ids && array() === $q->comments && 0 === $q->comment_count
            && str_contains($q->request, 'AND 0'))
            ?: var_export(array($comment_sql, $ids, $q->comments, $q->comment_count, $q->request), true);
        "#,
    );

    yes(
        "home_without_a_feed_runs_no_comment_sql",
        r#"
        if (array() !== $run_declared) { return var_export($run_declared, true); }
        $q = new WP_Query();
        N\query_query($q, array());
        return (false === $q->is_comment_feed && true === $q->is_home && array() === speedyspec_comment_sql()
            && null === $q->comments && 0 === $q->comment_count && '' !== $q->request)
            ?: var_export(array(speedyspec_comment_sql(), $q->comments, $q->request), true);
        "#,
    );

    yes(
        "post_name_in_fails_closed_without_sanitize_title_for_query",
        r#"
        if (array() !== $run_declared) { return var_export($run_declared, true); }
        $q = new WP_Query();
        N\query_query($q, array('post_name__in' => array('about', "x' OR 1=1")));
        return (str_contains($q->request, "AND wp_posts.post_name IN ('','about')")
            && array('about', '') === $q->query_vars['post_name__in'] && !str_contains($q->request, 'OR 1=1'))
            ?: var_export(array($q->request, $q->query_vars['post_name__in']), true);
        "#,
    );

    yes(
        "stickies_without_get_posts_add_none",
        r#"
        if (array() !== $run_declared) { return var_export($run_declared, true); }
        add_filter('pre_option_sticky_posts', 'speedyspec_stickies');
        add_filter('posts_pre_query', 'speedyspec_no_posts');
        $q = new WP_Query();
        $posts = N\query_query($q, array());
        // The nested get_posts() would query post__in ( 3, 11 ).
        $nested = array_filter($GLOBALS['speedyspec_seen'], static fn ($sql) => str_contains($sql, 'IN (3,11)'));
        // The run read the sticky posts once (L3604), so it reached the sticky branch with stickies to fetch.
        $read = $GLOBALS['speedyspec_stickies_read'] ?? 0;
        return (true === $q->is_home && array() === $posts && array() === $q->posts && 0 === $q->post_count
            && array() === $nested && 1 === $read)
            ?: var_export(array($posts, $q->posts, $nested, $read), true);
        "#,
    );

    yes(
        "post_mime_type_without_its_function_adds_no_where",
        r#"
        if (array() !== $run_declared) { return var_export($run_declared, true); }
        $with = new WP_Query();
        N\query_query($with, array('post_type' => 'attachment', 'post_mime_type' => 'image'));
        $without = new WP_Query();
        N\query_query($without, array('post_type' => 'attachment'));
        return ($with->request === $without->request && !str_contains($with->request, 'post_mime_type'))
            ?: var_export(array($with->request, $without->request), true);
        "#,
    );
}

/// `remove_all_filters()` undeclared: the Hook API declares it natively in every worker, so the undeclared case is
/// its neutral, [`NoHookRegistry`], bound at [`HOOK_REGISTRY`] in its place. The filter it would remove stays, and the
/// queries run; the PHP adapter is bound back after.
fn remove_all_filters_undeclared_is_harmless(
    booted: &support::Booted,
    setup: &str,
    failures: &mut usize,
) {
    booted
        .container
        .bind_port::<dyn HookRegistry>(HOOK_REGISTRY, |_, _| Ok(Rc::new(NoHookRegistry)));
    let code = format!(
        "{USE}\n{RUN_PREPARE}\n{}",
        r#"
        add_filter('wp_allow_query_attachment_by_filename', 'speedyspec_allow');
        $q = new WP_Query();
        N\query_query($q, array());
        $again = new WP_Query();
        N\query_query($again, array());
        // Nothing removed the filter, so the second query sees it too (the attached-file join is in both requests;
        // the flag itself is protected), and both run (the second from the query cache the first filled, so its
        // request is the unsplit one).
        $join = "sq1.meta_key = '_wp_attached_file'";
        return (str_contains($q->request, $join) && str_contains($again->request, $join)
            && false !== has_filter('wp_allow_query_attachment_by_filename', 'speedyspec_allow'))
            ?: var_export(array($q->request, $again->request), true);
        "#
    );
    support::yes(
        &booted.php,
        setup,
        failures,
        "remove_all_filters_undeclared_is_harmless",
        &code,
    );
    booted
        .container
        .bind_port::<dyn HookRegistry>(HOOK_REGISTRY, |_, _| {
            Ok(Rc::new(speedyspec_wp_query_php::PhpHookRegistry))
        });
}

/// The run side's port methods, each named as the coverage list below names it. Every one must be asked.
const RUN_PORT_METHODS: [&str; 31] = [
    "Comments::feed_comments",
    "MenuItems::update_menu_item_cache",
    "PostMimeTypes::mime_type_where",
    "SqlText::placeholder_escape",
    "SqlText::remove_placeholder_escape",
    "SqlText::esc_sql",
    "QueryClock::microtime",
    "HookRegistry::remove_all_filters",
    "Notices::query_deprecated_argument",
    "Notices::query_deprecated_function",
    "PostObjects::posts_from",
    "PostObjects::post_status",
    "PostObjects::prime_post_caches",
    "PostObjects::prime_parent_id_caches",
    "PostObjects::update_post_caches",
    "PostObjects::queue_term_meta_lazyload",
    "Request::using_ext_object_cache",
    "ObjectValues::count_of",
    "ObjectValues::set_property",
    // The reused contracts' methods, answered by the run side's own adapters.
    "PostTypes::post_type",
    "PostTypes::post_types",
    "PostStatuses::status",
    "PostStatuses::statuses",
    "PostQuery::get_posts",
    "Clock::now_local",
    "Clock::now_gmt",
    "Clock::date_from_gmt",
    "Clock::gmt_from_date",
    "Clock::timestamp",
    "LocaleStrings::translate",
    "LocaleStrings::translate_with_context",
];

/// A `Y-m-d H:i:s` datetime.
fn is_mysql_datetime(text: &str) -> bool {
    let b = text.as_bytes();
    b.len() == 19
        && b.iter().enumerate().all(|(i, c)| match i {
            4 | 7 => *c == b'-',
            10 => *c == b' ',
            13 | 16 => *c == b':',
            _ => c.is_ascii_digit(),
        })
}

/// `microtime()`'s `"0.12345600 1764460800"`.
fn is_microtime(text: &[u8]) -> bool {
    let Ok(text) = std::str::from_utf8(text) else {
        return false;
    };
    let Some((fraction, seconds)) = text.split_once(' ') else {
        return false;
    };
    fraction.len() == 10
        && fraction.starts_with("0.")
        && fraction[2..].bytes().all(|c| c.is_ascii_digit())
        && !seconds.is_empty()
        && seconds.bytes().all(|c| c.is_ascii_digit())
}

/// Every port method the run side added, and each reused contract's method its adapters answer, asked directly in
/// the bare worker, answers what its neutral adapter answers (the clocks by their shape: they read the time). The
/// methods asked are listed as they are asked; the list must be [`RUN_PORT_METHODS`], so a method left out fails.
/// `PostQuery::query` is not asked: its target is stock `new WP_Query()`, which the bare worker declares.
fn run_ports_answer_neutrally(booted: &support::Booted, setup: &str, failures: &mut usize) {
    let php = &booted.php;
    php.restart_request().unwrap();
    php.eval("speedyspec://query/setup", setup).unwrap();
    let live = php
        .eval("speedyspec://query/case", "return new stdClass();")
        .unwrap();
    let live = from_php(&live).unwrap();
    let container = &booted.container;
    let values = [
        PhpValue::Null,
        PhpValue::Int(5),
        text(b"image"),
        PhpValue::Array(vec![(PhpKey::Int(0), text(b"x'y"))]),
    ];
    let mut asked = BTreeSet::new();
    let mut same = |method: &'static str, ok: bool, detail: String| {
        asked.insert(method);
        support::check(failures, &format!("neutral: {method}"), ok, detail);
    };

    let comments: Rc<dyn Comments> = container.make_port(COMMENTS).unwrap();
    let ids = [text(b"9"), PhpValue::Int(3)];
    let ours = comments.feed_comments(&ids);
    same(
        "Comments::feed_comments",
        eq(&ours, &NoComments.feed_comments(&ids)),
        format!("{ours:?}"),
    );

    let menus: Rc<dyn MenuItems> = container.make_port(MENU_ITEMS).unwrap();
    let mimes: Rc<dyn PostMimeTypes> = container.make_port(POST_MIME_TYPES).unwrap();
    let sql: Rc<dyn SqlText> = container.make_port(SQL_TEXT).unwrap();
    let registry: Rc<dyn HookRegistry> = container.make_port(HOOK_REGISTRY).unwrap();
    let posts: Rc<dyn PostObjects> = container.make_port(POST_OBJECTS).unwrap();
    for value in &values {
        let ours = menus.update_menu_item_cache(value);
        same(
            "MenuItems::update_menu_item_cache",
            eq(&ours, &NoMenuItems.update_menu_item_cache(value)),
            format!("{value:?}: {ours:?}"),
        );
        let ours = mimes.mime_type_where(value, b"wp_posts");
        same(
            "PostMimeTypes::mime_type_where",
            eq(&ours, &NoMimeTypes.mime_type_where(value, b"wp_posts")),
            format!("{value:?}: {ours:?}"),
        );
        let ours = sql.esc_sql(value);
        same(
            "SqlText::esc_sql",
            eq(&ours, &PlainSqlText.esc_sql(value)),
            format!("{value:?}: {ours:?}"),
        );
        let ours = posts.post_status(value);
        same(
            "PostObjects::post_status",
            eq(&ours, &NoPostObjects.post_status(value)),
            format!("{value:?}: {ours:?}"),
        );
        let ours = posts.update_post_caches(value, &text(b"post"), true, true);
        same(
            "PostObjects::update_post_caches",
            eq(
                &ours,
                &NoPostObjects.update_post_caches(value, &text(b"post"), true, true),
            ),
            format!("{value:?}: {ours:?}"),
        );
        let ours = posts.queue_term_meta_lazyload(value);
        same(
            "PostObjects::queue_term_meta_lazyload",
            eq(&ours, &NoPostObjects.queue_term_meta_lazyload(value)),
            format!("{value:?}: {ours:?}"),
        );
    }
    let ours = sql.placeholder_escape();
    // A bare worker's $wpdb is declared (the native one), so the port answers its escape, not the neutral's empty
    // one: the very bytes $wpdb->placeholder_escape() gives in the same worker. Removing it from a text gives `%`
    // back, and a text without it is unchanged.
    let theirs = php
        .eval(
            "speedyspec://query/case",
            "return $GLOBALS['wpdb']->placeholder_escape();",
        )
        .map(|v| from_php(&v));
    same(
        "SqlText::placeholder_escape",
        !ours.is_empty() && matches!(&theirs, Ok(Ok(PhpValue::Str(bytes))) if *bytes == ours),
        format!("{ours:?} / $wpdb {theirs:?}"),
    );
    let escaped = [b"a ".as_slice(), &ours, b"s b"].concat();
    let restored = sql.remove_placeholder_escape(&escaped);
    let removed = sql.remove_placeholder_escape(b"a %s b");
    same(
        "SqlText::remove_placeholder_escape",
        eq(&removed, &PlainSqlText.remove_placeholder_escape(b"a %s b"))
            && matches!(&restored, Ok(bytes) if bytes == b"a %s b"),
        format!("{removed:?} {restored:?}"),
    );
    let clock: Rc<dyn QueryClock> = container.make_port(QUERY_CLOCK).unwrap();
    let now = clock.microtime();
    same(
        "QueryClock::microtime",
        is_microtime(&now),
        String::from_utf8_lossy(&now).into_owned(),
    );
    let ours = registry.remove_all_filters(b"wp_allow_query_attachment_by_filename");
    same(
        "HookRegistry::remove_all_filters",
        eq(
            &ours,
            &NoHookRegistry.remove_all_filters(b"wp_allow_query_attachment_by_filename"),
        ),
        format!("{ours:?}"),
    );

    let notices: Rc<dyn Notices> = container.make_port(NOTICES).unwrap();
    let ours = notices.query_deprecated_argument("WP_Query", "3.1.0", b"use x");
    same(
        "Notices::query_deprecated_argument",
        matches!(ours, Ok(())),
        format!("{ours:?}"),
    );
    let ours = notices.query_deprecated_function("WP_Query::lazyload_term_meta", "4.5.0", b"");
    same(
        "Notices::query_deprecated_function",
        matches!(ours, Ok(())),
        format!("{ours:?}"),
    );

    let list = [PhpValue::Int(5), text(b"6")];
    let ours = posts.posts_from(&list);
    same(
        "PostObjects::posts_from",
        eq(&ours, &NoPostObjects.posts_from(&list)),
        format!("{ours:?}"),
    );
    let ours = posts.prime_post_caches(&list, true, false);
    same(
        "PostObjects::prime_post_caches",
        eq(&ours, &NoPostObjects.prime_post_caches(&list, true, false)),
        format!("{ours:?}"),
    );
    let ours = posts.prime_parent_id_caches(&list);
    same(
        "PostObjects::prime_parent_id_caches",
        eq(&ours, &NoPostObjects.prime_parent_id_caches(&list)),
        format!("{ours:?}"),
    );

    let request: Rc<dyn Request> = container.make_port(REQUEST).unwrap();
    let ours = request.using_ext_object_cache();
    same(
        "Request::using_ext_object_cache",
        eq(&ours, &NoRequest.using_ext_object_cache()),
        format!("{ours:?}"),
    );

    let objects: Rc<dyn ObjectValues> = container.make_port(OBJECT_VALUES).unwrap();
    for value in values.iter().chain([&live]) {
        let ours = objects.count_of(value);
        same(
            "ObjectValues::count_of",
            eq(&ours, &PlainObjects.count_of(value)),
            format!("{value:?}: {ours:?}"),
        );
    }
    // A plain object or a non-object: what the contract's own set_property() writes or raises.
    let plain = PhpValue::Object {
        class: "stdClass".into(),
        properties: vec![(PhpKey::Str(b"ID".to_vec()), PhpValue::Int(1))],
    };
    for value in values.iter().chain([&plain]) {
        let (mut ours, mut neutral) = (value.clone(), value.clone());
        let answer = objects.set_property(&mut ours, b"ID", PhpValue::Int(7));
        let want = PlainObjects.set_property(&mut neutral, b"ID", PhpValue::Int(7));
        same(
            "ObjectValues::set_property",
            eq(&(&answer, &ours), &(&want, &neutral)),
            format!("{value:?}: {answer:?} {ours:?}"),
        );
    }

    let types: Rc<dyn PostTypes> = container.make_port(POST_TYPES).unwrap();
    let ours = types.post_type("post");
    same(
        "PostTypes::post_type",
        eq(&ours, &NoPostTypes.post_type("post")),
        format!("{ours:?}"),
    );
    let ours = types.post_types();
    same(
        "PostTypes::post_types",
        eq(&ours, &NoPostTypes.post_types()),
        format!("{ours:?}"),
    );
    let statuses: Rc<dyn PostStatuses> = container.make_port(POST_STATUSES).unwrap();
    let ours = statuses.status("publish");
    same(
        "PostStatuses::status",
        eq(&ours, &NoPostStatuses.status("publish")),
        format!("{ours:?}"),
    );
    let ours = statuses.statuses();
    same(
        "PostStatuses::statuses",
        eq(&ours, &NoPostStatuses.statuses()),
        format!("{ours:?}"),
    );
    let stickies: Rc<dyn PostQuery> = container.make_port(STICKY_POSTS).unwrap();
    let args = PhpValue::Array(vec![(
        PhpKey::Str(b"post__in".to_vec()),
        PhpValue::Array(vec![(PhpKey::Int(0), PhpValue::Int(3))]),
    )]);
    let ours = stickies.get_posts(args.clone());
    same(
        "PostQuery::get_posts",
        eq(&ours, &NoStickies.get_posts(args)),
        format!("{ours:?}"),
    );

    let dates: Rc<dyn Clock> = container.make_port(CLOCK).unwrap();
    let ours = dates.now_local();
    same(
        "Clock::now_local",
        ours.as_deref().is_ok_and(is_mysql_datetime),
        format!("{ours:?}"),
    );
    let ours = dates.now_gmt();
    same("Clock::now_gmt", is_mysql_datetime(&ours), ours);
    let at = b"2026-01-02 03:04:05";
    let ours = dates.date_from_gmt(at);
    same(
        "Clock::date_from_gmt",
        eq(&ours, &UtcClock.date_from_gmt(at)),
        format!("{ours:?}"),
    );
    let ours = dates.gmt_from_date(at);
    same(
        "Clock::gmt_from_date",
        eq(&ours, &UtcClock.gmt_from_date(at)),
        format!("{ours:?}"),
    );
    // PHP's own strtotime() is always declared; the bare worker's zone is UTC, as the neutral clock's.
    let ours = dates.timestamp(at);
    same(
        "Clock::timestamp",
        ours == UtcClock.timestamp(at),
        format!("{ours:?}"),
    );
    let l10n: Rc<dyn LocaleStrings> = container.make_port(LOCALE_STRINGS).unwrap();
    let ours = l10n.translate("Page %s");
    same(
        "LocaleStrings::translate",
        eq(&ours, &PlainStrings.translate("Page %s")),
        format!("{ours:?}"),
    );
    let ours = l10n.translate_with_context("Page %s", "paged");
    same(
        "LocaleStrings::translate_with_context",
        eq(
            &ours,
            &PlainStrings.translate_with_context("Page %s", "paged"),
        ),
        format!("{ours:?}"),
    );

    let missing: Vec<&str> = RUN_PORT_METHODS
        .iter()
        .copied()
        .filter(|m| !asked.contains(m))
        .collect();
    let unlisted: Vec<&str> = asked
        .iter()
        .copied()
        .filter(|m| !RUN_PORT_METHODS.contains(m))
        .collect();
    support::check(
        failures,
        &format!(
            "run_port_methods_all_asked: {} of {}",
            asked.len(),
            RUN_PORT_METHODS.len()
        ),
        missing.is_empty() && unlisted.is_empty(),
        (missing, unlisted),
    );
}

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
//! Each case runs in a fresh request. Needs MySQL (`SPEEDYSPEC_TEST_MYSQL_URL`, database `<database>_query_fallbacks`).

mod support;

use std::rc::Rc;

use speedyspec_php_serialize::{PhpKey, PhpValue};
use speedyspec_wp_hooks_contracts::HookValue;
use speedyspec_wp_query::{
    NoObjectStrings, NoPostObjects, NoRequest, NoTaxonomies, NoTerms, NoTranslations,
    NobodyLoggedIn, PlainFormatting, PlainObjects,
};
use speedyspec_wp_query_contracts::{
    Formatting, ObjectStrings, ObjectValues, PostObjects, Request, TAX_QUERY, TERMS, TaxQuery,
    Terms, Translator, USERS, Users,
};
use speedyspec_wp_query_php::{
    FORMATTING, OBJECT_STRINGS, OBJECT_VALUES, POST_OBJECTS, REQUEST, TRANSLATOR, from_php,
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
    let booted = support::boot(&url);
    let root = support::prepared();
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

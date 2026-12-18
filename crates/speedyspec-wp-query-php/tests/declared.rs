//! What the worker declares at the start of every request (Task 8): `WP_Query`, query.php's 62 functions and post.php's
//! `get_posts()` family, each matching WordPress 7.2-RC2's by reflection; the two query globals, with no query run; the
//! three default callbacks default-filters.php registers; and a prepared release that declares none of them.
//!
//! The comparisons load RC2's own text in the same worker, renamed: the class as `Speedyspec_Stock_WP_Query`, each
//! function with a `speedyspec_stock_` prefix. Needs MySQL (`SPEEDYSPEC_TEST_MYSQL_URL`, database
//! `<database>_query_declared`), for the `wpdb` area the boot configures.

mod support;

use speedyspec_php_ext::Value;
use speedyspec_wp_query_php::{
    POST_FILE, POST_QUERY_FUNCTIONS, QUERY_CLASS_FILE, QUERY_FUNCTIONS_FILE,
};

/// The reflection of a class or function as plain data, one helper for both sides (PHP code, no open tag).
const DESCRIBE: &str = r#"
function speedyspec_describe_type($type) {
    return null === $type ? null : (string) $type;
}
function speedyspec_describe_attributes(array $attributes) {
    return array_map(static fn($a) => array($a->getName(), $a->getArguments(), $a->getTarget()), $attributes);
}
function speedyspec_describe_parameters(ReflectionFunctionAbstract $f) {
    $out = array();
    foreach ($f->getParameters() as $p) {
        $default = null;
        if ($p->isDefaultValueAvailable()) {
            $default = $p->isDefaultValueConstant()
                ? array('constant' => $p->getDefaultValueConstantName())
                : array('value' => $p->getDefaultValue());
        }
        $out[] = array(
            'name' => $p->getName(),
            'position' => $p->getPosition(),
            'type' => speedyspec_describe_type($p->getType()),
            'optional' => $p->isOptional(),
            'default' => $default,
            'by_reference' => $p->isPassedByReference(),
            'variadic' => $p->isVariadic(),
            'promoted' => $p->isPromoted(),
            'attributes' => speedyspec_describe_attributes($p->getAttributes()),
        );
    }
    return $out;
}
function speedyspec_describe_function(ReflectionFunctionAbstract $f) {
    return array(
        'return' => speedyspec_describe_type($f->getReturnType()),
        'tentative' => speedyspec_describe_type($f->getTentativeReturnType()),
        'by_reference' => $f->returnsReference(),
        'required' => $f->getNumberOfRequiredParameters(),
        'parameters' => speedyspec_describe_parameters($f),
        'variadic' => $f->isVariadic(),
        'generator' => $f->isGenerator(),
        'static_variables' => array_keys($f->getStaticVariables()),
        'attributes' => speedyspec_describe_attributes($f->getAttributes()),
    );
}
function speedyspec_describe_class(string $name) {
    $c = new ReflectionClass($name);
    $properties = array();
    foreach ($c->getProperties() as $p) {
        $properties[] = array(
            'name' => $p->getName(),
            'modifiers' => Reflection::getModifierNames($p->getModifiers()),
            'static' => $p->isStatic(),
            'readonly' => $p->isReadOnly(),
            'type' => speedyspec_describe_type($p->getType()),
            'has_default' => $p->hasDefaultValue(),
            'default' => $p->getDefaultValue(),
            'attributes' => speedyspec_describe_attributes($p->getAttributes()),
        );
    }
    $methods = array();
    foreach ($c->getMethods() as $m) {
        $methods[] = array(
            'name' => $m->getName(),
            'modifiers' => Reflection::getModifierNames($m->getModifiers()),
            'static' => $m->isStatic(),
            'abstract' => $m->isAbstract(),
            'final' => $m->isFinal(),
            'constructor' => $m->isConstructor(),
        ) + speedyspec_describe_function($m);
    }
    return array(
        'modifiers' => Reflection::getModifierNames($c->getModifiers()),
        'parent' => $c->getParentClass() ? $c->getParentClass()->getName() : false,
        'interfaces' => $c->getInterfaceNames(),
        'traits' => $c->getTraitNames(),
        'attributes' => speedyspec_describe_attributes($c->getAttributes()),
        'constants' => $c->getConstants(),
        'properties' => $properties,
        'default_properties' => $c->getDefaultProperties(),
        'static_properties' => $c->getStaticProperties(),
        'methods' => $methods,
    );
}
/** The first difference between two descriptions, as a path and both values; null when equal. */
function speedyspec_first_difference($a, $b, string $path = '') {
    if (is_array($a) && is_array($b)) {
        if (array_keys($a) !== array_keys($b)) {
            return array($path . ' keys', array_keys($a), array_keys($b));
        }
        foreach ($a as $k => $v) {
            $found = speedyspec_first_difference($v, $b[$k], $path . '/' . (is_array($v) && isset($v['name']) ? $v['name'] : $k));
            if (null !== $found) {
                return $found;
            }
        }
        return null;
    }
    return $a === $b ? null : array($path, $a, $b);
}
"#;

/// `source` (a release file's text) without its open tag, for `eval`.
fn without_open_tag(source: &str) -> &str {
    source.strip_prefix("<?php").unwrap_or(source)
}

/// The `get_posts()` family and the two MIME helpers of RC2's `post.php`, each from its `function` line to its closing `}`.
fn family_source(post: &str) -> String {
    let lines: Vec<&str> = post.split_inclusive('\n').collect();
    let mut out = String::new();
    for name in POST_QUERY_FUNCTIONS {
        let start = lines
            .iter()
            .position(|l| l.starts_with(&format!("function {name}(")))
            .expect("post.php declares the function");
        let end = (start..lines.len())
            .find(|&i| lines[i].trim_end() == "}")
            .expect("the function ends");
        out.push_str(&lines[start..=end].concat());
    }
    out
}

/// `text` with every function declared at the start of a line renamed with the `speedyspec_stock_` prefix.
fn prefixed(text: &str) -> String {
    text.split_inclusive('\n')
        .map(|line| match line.strip_prefix("function ") {
            Some(rest) => format!("function speedyspec_stock_{rest}"),
            None => line.to_owned(),
        })
        .collect()
}

/// The names of the functions declared at the start of a line in `text`.
fn declared_names(text: &str) -> Vec<String> {
    text.lines()
        .filter_map(|l| l.strip_prefix("function "))
        .map(|rest| rest.split('(').next().unwrap().trim().to_owned())
        .collect()
}

/// `values` as a PHP list of string literals.
fn php_list(values: &[String]) -> String {
    let items: Vec<String> = values.iter().map(|v| support::literal(v)).collect();
    format!("array({})", items.join(", "))
}

/// Runs `code` in a fresh request with the description helpers loaded; passes when it returns `true`.
fn yes(php: &speedyspec_php::Php, failures: &mut usize, name: &str, code: &str) {
    support::yes(php, DESCRIBE, failures, name, code);
}

fn main() {
    let Some(url) = support::mysql("query_declared") else {
        return;
    };
    let booted = support::boot(&url);
    let root = support::prepared();
    let release = support::release();
    let php = &booted.php;
    let mut failures = 0;

    // The class: RC2's own text, renamed, beside the declared one.
    let class =
        std::fs::read_to_string(release.join(QUERY_CLASS_FILE)).expect("class-wp-query.php");
    let renamed = class.replacen(
        "\nclass WP_Query {",
        "\nclass Speedyspec_Stock_WP_Query {",
        1,
    );
    assert_ne!(class, renamed, "class-wp-query.php declares class WP_Query");
    yes(
        php,
        &mut failures,
        "declared_class_matches_stock",
        &format!(
            "eval({});\n\
             $declared = speedyspec_describe_class('WP_Query');\n\
             $stock = speedyspec_describe_class('Speedyspec_Stock_WP_Query');\n\
             $methods = count($declared['methods']); $properties = count($declared['properties']);\n\
             $where = (new ReflectionClass('WP_Query'))->getFileName();\n\
             if (70 !== $methods || 60 !== $properties || !str_starts_with((string) $where, 'speedyspec://')) {{\n\
                 return var_export(array($methods, $properties, $where), true);\n\
             }}\n\
             $difference = speedyspec_first_difference($declared, $stock);\n\
             return null === $difference ?: var_export($difference, true);",
            support::literal(without_open_tag(&renamed))
        ),
    );

    // Decision 2's 18 conditionals keep WordPress's own line: each answers its flag as stock's does, for values a
    // plugin may assign (the two typed `bool` flags take booleans only).
    yes(
        php,
        &mut failures,
        "flag_conditionals_answer_as_stock",
        &format!(
            "eval({});\n\
             $flags = array('is_archive', 'is_date', 'is_day', 'is_comment_feed', 'is_home', 'is_month', 'is_paged',\n\
                 'is_preview', 'is_robots', 'is_favicon', 'is_sitemap', 'is_random', 'is_search', 'is_time',\n\
                 'is_trackback', 'is_year', 'is_404', 'is_embed');\n\
             foreach ($flags as $set) {{\n\
                 foreach (array(true, false, 1, '0', 'yes', array(), array(0)) as $value) {{\n\
                     $typed = in_array($set, array('is_sitemap', 'is_random'), true);\n\
                     if ($typed && !is_bool($value)) {{ continue; }}\n\
                     $declared = new WP_Query(); $stock = new Speedyspec_Stock_WP_Query();\n\
                     $declared->$set = $value; $stock->$set = $value;\n\
                     foreach ($flags as $asked) {{\n\
                         if ($declared->$asked() !== $stock->$asked()) {{\n\
                             return var_export(array($set, $value, $asked, $declared->$asked()), true);\n\
                         }}\n\
                     }}\n\
                 }}\n\
             }}\n\
             return true;",
            support::literal(without_open_tag(&renamed))
        ),
    );

    // The functions: query.php's 62 and post.php's six (the get_posts() family and the MIME helpers), RC2's own text with each name prefixed.
    let query = std::fs::read_to_string(release.join(QUERY_FUNCTIONS_FILE)).expect("query.php");
    let post = std::fs::read_to_string(release.join(POST_FILE)).expect("post.php");
    let family = family_source(&post);
    let mut names = declared_names(&query);
    check_count(
        &mut failures,
        "query.php declares 62 functions",
        names.len(),
        62,
    );
    names.extend(declared_names(&family));
    check_count(
        &mut failures,
        "with post.php's get_posts() family and MIME helpers, 68",
        names.len(),
        68,
    );
    yes(
        php,
        &mut failures,
        "declared_functions_match_stock",
        &format!(
            "eval({}); eval({});\n\
             foreach ({} as $name) {{\n\
                 $declared = new ReflectionFunction($name);\n\
                 if (!$declared->isUserDefined() || !str_starts_with((string) $declared->getFileName(), 'speedyspec://')) {{\n\
                     return $name . ' is not the area\\'s: ' . $declared->getFileName();\n\
                 }}\n\
                 $difference = speedyspec_first_difference(\n\
                     speedyspec_describe_function($declared),\n\
                     speedyspec_describe_function(new ReflectionFunction('speedyspec_stock_' . $name))\n\
                 );\n\
                 if (null !== $difference) {{\n\
                     return $name . ': ' . var_export($difference, true);\n\
                 }}\n\
             }}\n\
             return true;",
            support::literal(&prefixed(without_open_tag(&query))),
            support::literal(&prefixed(&family)),
            php_list(&names)
        ),
    );

    // wp-settings.php L680-L690, with no query run.
    yes(
        php,
        &mut failures,
        "request_start_globals",
        r#"
        $q = $GLOBALS['wp_query'] ?? null;
        $fresh = new WP_Query();
        return ($q instanceof WP_Query && WP_Query::class === get_class($q) && $q === $GLOBALS['wp_the_query']
            && null === $q->query && array() === $q->query_vars && null === $q->request && null === $q->posts
            && 0 === $q->post_count && -1 === $q->current_post && $q == $fresh && $q->is_main_query())
            ?: var_export($q, true);
        "#,
    );

    // default-filters.php L490 and L499-L500, by name, with their priorities and argument counts.
    yes(
        php,
        &mut failures,
        "default_hooks_registered",
        r#"
        $accepted = static function (string $hook, string $callback) {
            return $GLOBALS['wp_filter'][$hook]->callbacks[10][$callback]['accepted_args'] ?? null;
        };
        $got = array(
            has_action('template_redirect', 'wp_old_slug_redirect'),
            has_action('wp_after_insert_post', 'wp_random_content_flush_rewrite_rules_for_post'),
            has_action('after_delete_post', 'wp_random_content_flush_rewrite_rules_for_post'),
            $accepted('template_redirect', 'wp_old_slug_redirect'),
            $accepted('wp_after_insert_post', 'wp_random_content_flush_rewrite_rules_for_post'),
            $accepted('after_delete_post', 'wp_random_content_flush_rewrite_rules_for_post'),
        );
        // default-filters.php's own add_action() of the same name and priority leaves one registration.
        add_action('template_redirect', 'wp_old_slug_redirect');
        $once = count($GLOBALS['wp_filter']['template_redirect']->callbacks[10]);
        return (array(10, 10, 10, 1, 4, 2) === $got && 1 === $once) ?: var_export(array($got, $once), true);
        "#,
    );

    // The prepared copy declares none of them (its post.php keeps the rest of post.php).
    let mut quoted = names.clone();
    quoted.push("WP_Query".into());
    yes(
        php,
        &mut failures,
        "release_stubs",
        &format!(
            "$declared = array();\n\
             foreach ({} as $file) {{\n\
                 $tokens = token_get_all(file_get_contents($file));\n\
                 foreach ($tokens as $i => $token) {{\n\
                     if (is_array($token) && in_array($token[0], array(T_FUNCTION, T_CLASS), true)) {{\n\
                         for ($j = $i + 1; isset($tokens[$j]) && is_array($tokens[$j]) && T_WHITESPACE === $tokens[$j][0]; $j++);\n\
                         if (isset($tokens[$j]) && is_array($tokens[$j]) && T_STRING === $tokens[$j][0]) {{\n\
                             $declared[] = $tokens[$j][1];\n\
                         }}\n\
                     }}\n\
                 }}\n\
             }}\n\
             $clash = array_values(array_intersect({}, $declared));\n\
             return (array() === $clash && in_array('get_post', $declared, true) && in_array('wp_insert_post', $declared, true))\n\
                 ?: var_export($clash, true);",
            php_list(&[
                root.join(QUERY_CLASS_FILE).display().to_string(),
                root.join(QUERY_FUNCTIONS_FILE).display().to_string(),
                root.join(POST_FILE).display().to_string(),
            ]),
            php_list(&quoted)
        ),
    );

    // Loading the copy's stubs (as wp-settings.php does) declares nothing that clashes.
    let r = php.eval(
        "speedyspec://query/case",
        &format!(
            "require {}; require {}; return class_exists('WP_Query', false) && function_exists('have_posts');",
            support::literal(&root.join(QUERY_CLASS_FILE).display().to_string()),
            support::literal(&root.join(QUERY_FUNCTIONS_FILE).display().to_string())
        ),
    );
    support::check(
        &mut failures,
        "the stubs load beside the declared class",
        matches!(r, Ok(Value::Bool(true))),
        &r,
    );

    // The by-reference accessor bodies (decision 3): WordPress writes `$query_vars` in place, so a reference the
    // caller's array holds stays one, and the method's writes reach the caller's variable.
    let setup = support::setup_code("query-parse", &root, false);
    support::yes(
        php,
        &setup,
        &mut failures,
        "by_reference_methods_write_in_place",
        r#"
        $q = new WP_Query();
        $call = Closure::bind(
            static function (WP_Query $q, string $method, array &$vars) { return $q->$method($vars); },
            null,
            WP_Query::class
        );
        $outside = 'a';
        $vars = $q->fill_query_vars(array('s' => 'foo bar', 'tag_id' => '6x'));
        $vars['compat_ref'] = &$outside;
        $sql = $call($q, 'parse_search', $vars);
        $order = $call($q, 'parse_search_order', $vars);
        $call($q, 'parse_tax_query', $vars);
        $outside = 'changed';
        return ('changed' === $vars['compat_ref'] && array('foo', 'bar') === $vars['search_terms'] && 6 === $vars['tag_id']
            && 2 === $vars['search_terms_count'] && is_string($sql) && '' !== $sql && is_string($order))
            ?: var_export(array($vars['compat_ref'], $vars['search_terms'] ?? null, $vars['tag_id'], $sql, $order), true);
        "#,
    );

    support::finish(failures);
}

fn check_count(failures: &mut usize, name: &str, got: usize, want: usize) {
    support::check(failures, name, got == want, (got, want));
}

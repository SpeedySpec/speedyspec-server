//! The native kses functions from PHP, beside the release's own formatting.php and functions.php. PHP boots once per
//! process (`harness = false`); each group of cases runs in a fresh request.

use std::rc::Rc;

use speedyspec_container::Container;
use speedyspec_container_php::ContainerArea;
use speedyspec_hooks_memory::MemoryHooks;
use speedyspec_php::{BootOptions, NativeArea, Php, PhpError};
use speedyspec_php_ext::{Value, twins_area};
use speedyspec_wp_hooks_memory::MemoryHookStore;
use speedyspec_wp_hooks_php::WpHooksArea;
use speedyspec_wp_kses_php::{KsesArea, prepare_release};

fn check(name: &str, ok: bool, detail: impl std::fmt::Debug) {
    if ok {
        println!("ok: {name}");
    } else {
        eprintln!("FAIL: {name}: {detail:?}");
        std::process::exit(1);
    }
}

fn eval(code: &str) -> Result<Value, PhpError> {
    speedyspec_php::eval("case", code)
}

fn yes(name: &str, code: &str) {
    let r = eval(code);
    check(name, matches!(r, Ok(Value::Bool(true))), r);
}

/// Starts a request with the release's files loaded; `before` runs first (a constant kses.php reads, say).
fn request(php: &Php, root: &std::path::Path, before: &str) {
    php.restart_request().expect("a new request");
    let code = format!(
        "define('ABSPATH', {:?}); define('WPINC', 'wp-includes'); {before}
        function current_user_can($capability, ...$args) {{ return !empty($GLOBALS['test_can']); }}
        function wp_installing($is = null) {{ return false; }}
        add_filter('pre_wp_load_alloptions', function () {{ return ['blog_charset' => 'UTF-8']; }});
        require ABSPATH . WPINC . '/compat.php';
        require ABSPATH . WPINC . '/utf8.php';
        require ABSPATH . WPINC . '/formatting.php';
        require ABSPATH . WPINC . '/functions.php';
        require ABSPATH . WPINC . '/kses.php';
        return true;",
        format!("{}/", root.display())
    );
    let loaded = eval(&code);
    check(
        "request loads the release",
        matches!(loaded, Ok(Value::Bool(true))),
        loaded,
    );
}

/// The parameter list WordPress declares for `function <name>(...)` in `text`, as written.
fn declared_params(text: &str, name: &str) -> Option<String> {
    let start = text.find(&format!("function {name}("))? + "function ".len() + name.len() + 1;
    let mut depth = 1;
    for (i, c) in text[start..].char_indices() {
        match c {
            '(' => depth += 1,
            ')' => {
                depth -= 1;
                if depth == 0 {
                    return Some(text[start..start + i].to_string());
                }
            }
            _ => {}
        }
    }
    None
}

fn main() {
    let release = speedyspec_compat::wordpress_release(&speedyspec_compat::area_wordpress("kses"))
        .expect("the pinned release");
    let out = tempfile::tempdir().unwrap();
    let root = prepare_release(&release, &out.path().join("wordpress")).unwrap();

    let container = Rc::new(Container::new());
    let hooks = WpHooksArea::new(container.clone(), Rc::new(MemoryHookStore::new()));
    let kses = KsesArea::new(container.clone(), hooks.api());
    let api = kses.api();
    let areas: Vec<Rc<dyn NativeArea>> = vec![
        twins_area(),
        Rc::new(ContainerArea::new("tests", container.clone())),
        Rc::new(hooks),
        Rc::new(kses),
    ];
    let php = Php::boot(BootOptions {
        hooks: Rc::new(MemoryHooks::new()),
        preload: &[],
        areas,
        strip_native_under: Vec::new(),
    })
    .expect("PHP boots");

    request(&php, &root, "");
    let ported = speedyspec_wp_kses_php::PORTED_FUNCTIONS
        .iter()
        .map(|f| format!("'{f}'"))
        .collect::<Vec<_>>()
        .join(", ");
    yes(
        "kses_functions_are_internal",
        &format!(
            r#"foreach ([{ported}] as $f) {{
                if (! (new ReflectionFunction($f))->isInternal()) {{ return $f; }}
            }}
            return true;"#
        ),
    );
    let kses = std::fs::read_to_string(root.join("wp-includes/kses.php")).unwrap_or_default();
    let stock = std::fs::read_to_string(release.join("wp-includes/kses.php")).unwrap();
    let functions = std::fs::read_to_string(release.join("wp-includes/functions.php")).unwrap();
    assert!(
        !kses.contains("function wp_kses("),
        "prepare_release strips kses.php"
    );
    for (i, name) in speedyspec_wp_kses_php::PORTED_FUNCTIONS.iter().enumerate() {
        let source = if *name == "wp_allowed_protocols" {
            &functions
        } else {
            &stock
        };
        let params =
            declared_params(source, name).unwrap_or_else(|| panic!("{name} in the release"));
        yes(
            &format!("kses_signature_matches_wordpress[{name}]"),
            &format!(
                r#"eval('function ss_twin_{i}({}) {{}}');
                $shape = function ($f) {{
                    $r = new ReflectionFunction($f);
                    $out = array($r->getNumberOfRequiredParameters());
                    foreach ($r->getParameters() as $p) {{
                        $out[] = array($p->getName(), $p->isOptional(), $p->isPassedByReference(),
                            $p->isDefaultValueAvailable() ? var_export($p->getDefaultValue(), true) : '-');
                    }}
                    return $out;
                }};
                return $shape('{name}') === $shape('ss_twin_{i}') ? true : array($shape('{name}'), $shape('ss_twin_{i}'));"#,
                params.replace('\\', "\\\\").replace('\'', "\\'")
            ),
        );
    }
    yes(
        "kses_attr_check_writes_by_reference",
        r#"$allowed = array('a' => array('href' => true));
        $n = 'HREF'; $v = 'x'; $w = 'HREF="x"';
        $kept = wp_kses_attr_check($n, $v, $w, 'n', 'a', $allowed);
        $n2 = 'onclick'; $v2 = 'x'; $w2 = 'onclick="x"';
        $denied = wp_kses_attr_check($n2, $v2, $w2, 'n', 'a', $allowed);
        // WordPress lowercases a copy: an allowed attribute keeps its name as written.
        return true === $kept && 'HREF' === $n && 'x' === $v && 'HREF="x"' === $w
            && false === $denied && '' === $n2 && '' === $v2 && '' === $w2;"#,
    );
    yes(
        "kses_attr_check_needs_variables",
        r#"$f = 'wp_kses_attr_check';
        try { $f('a', $v, $w, 'n', 'a', array()); return 'no error'; }
        catch (Error $e) { return 'wp_kses_attr_check(): Argument #1 ($name) could not be passed by reference' === $e->getMessage(); }"#,
    );
    yes(
        "kses_attr_check_creates_undefined_variables",
        r#"$kept = wp_kses_attr_check($n, $v, $w, 'y', 'a', array('a' => array('' => true)));
        return array($kept, $n, $v, $w) === array(false, '', '', '');"#,
    );
    yes(
        "kses_split_sets_the_pass_globals",
        r#"$ran = 0;
        $cb = function ($value) use (&$ran) { ++$ran; return true; };
        $allowed = array('a' => array('title' => array('value_callback' => $cb)));
        $out = wp_kses_split('<a title="t">x</a>', $allowed, array('http'));
        $same = $GLOBALS['pass_allowed_html'] === $allowed && $GLOBALS['pass_allowed_protocols'] === array('http');
        $before = $ran;
        $again = preg_replace_callback('%(<[^>]*>)%', '_wp_kses_split_callback', '<a title="t">');
        return $same && $out === '<a title="t">x</a>' && $again === '<a title="t">' && $ran === $before + 1
            ? true : array($same, $out, $again, $ran, $before);"#,
    );
    yes(
        "kses_arity_matches_wordpress",
        r#"$f = 'wp_kses';
        try { $f('x'); return 'no error'; }
        catch (ArgumentCountError $e) { return 'Too few arguments to function wp_kses(), 1 passed and at least 2 expected' === $e->getMessage() ? true : $e->getMessage(); }"#,
    );
    yes(
        "safecss_deprecated_argument_notices",
        r#"if (! defined('WP_DEBUG')) { define('WP_DEBUG', false); }
        $seen = array();
        $f = function ($function, $message, $version) use (&$seen) { $seen[] = array($function, $version); };
        add_action('deprecated_argument_run', $f, 10, 3);
        add_filter('deprecated_argument_trigger_error', '__return_false');
        $css = safecss_filter_attr('color: red', 'x');
        safecss_filter_attr('color: red');
        remove_action('deprecated_argument_run', $f, 10);
        return 'color: red' === $css && $seen === array(array('safecss_filter_attr', '2.8.1')) ? true : $seen;"#,
    );
    for (i, post) in speedyspec_wp_kses_testkit::posts().iter().enumerate() {
        speedyspec_php::set_global("test_post", &Value::Bytes(post.clone())).unwrap();
        let from_php = eval("return wp_kses_post($GLOBALS['test_post']);");
        let ours = api.post(post).unwrap();
        let same = match &from_php {
            Ok(Value::Str(s)) => s.as_bytes() == ours,
            Ok(Value::Bytes(b)) => *b == ours,
            _ => false,
        };
        check(
            &format!("wp_kses_post_from_php_equals_rust[{i}]"),
            same,
            &from_php,
        );
    }
    yes(
        "global_write_takes_effect",
        r#"$before = wp_kses_post('<x-tag>a</x-tag>');
        $GLOBALS['allowedposttags']['x-tag'] = array();
        $after = wp_kses_post('<x-tag>a</x-tag>');
        $GLOBALS['allowedposttags']['x-tag']['data-n'] = true;
        $nested = wp_kses_post('<x-tag data-n="1">a</x-tag>');
        return $before === 'a' && $after === '<x-tag>a</x-tag>' && $nested === '<x-tag data-n="1">a</x-tag>';"#,
    );
    yes(
        "pre_kses_sees_the_legacy_operating_mode",
        r#"$seen = array();
        $f = function ($content) use (&$seen) { $seen[] = $GLOBALS['wp_kses_operating_mode']; return $content; };
        add_filter('pre_kses', $f);
        $GLOBALS['wp_kses_operating_mode'] = 'html-api';
        wp_kses_post('<b>a</b>');
        $after = $GLOBALS['wp_kses_operating_mode'];
        $GLOBALS['wp_kses_operating_mode'] = 'legacy';
        remove_filter('pre_kses', $f);
        return $seen === array('legacy') && 'html-api' === $after;"#,
    );
    yes(
        "a_false_legacy_filter_calls_wp_sanitize_html_kses",
        r#"add_filter('wp_kses_force_legacy_parser', '__return_false');
        try {
            wp_kses_post('<b>a</b>');
            $reached = false;
        } catch (Error $e) {
            // This request loads no HTML API, so reaching WordPress's sanitizer fails on its tag processor.
            $reached = str_contains($e->getMessage(), 'WP_HTML_Tag_Processor')
                && in_array('wp_sanitize_html_kses', array_column($e->getTrace(), 'function'), true);
        }
        remove_filter('wp_kses_force_legacy_parser', '__return_false');
        return $reached;"#,
    );
    yes(
        "value_callback_calls_php",
        r#"function test_ok($v) { return 'ok' === $v; }
        $GLOBALS['allowedposttags']['span']['data-v'] = array('value_callback' => 'test_ok');
        return wp_kses_post('<span data-v="ok">a</span><span data-v="no">b</span>')
            === '<span data-v="ok">a</span><span>b</span>';"#,
    );
    yes(
        "post_deep_maps_arrays",
        r#"$o = new stdClass; $o->p = '<b onclick="x">c</b>';
        $r = wp_kses_post_deep(array('a' => '<script>x</script>b', 'n' => array('<i>d</i>'), 'o' => $o));
        return $r['a'] === 'xb' && $r['n'] === array('<i>d</i>') && $r['o']->p === '<b>c</b>';"#,
    );
    yes(
        "allowed_html_returns_the_php_array",
        r#"$f = function ($tags, $context) { $tags['x-y'] = array('data-z' => array('value_callback' => 'strlen')); return $tags; };
        add_filter('wp_kses_allowed_html', $f, 10, 2);
        $data = wp_kses_allowed_html('data');
        remove_filter('wp_kses_allowed_html', $f, 10);
        return $data['x-y']['data-z']['value_callback'] === 'strlen' && isset($data['a']['href'])
            && wp_kses_allowed_html('strip') === array();"#,
    );
    yes(
        "attr_check_writes_its_references",
        r#"$n = 'onclick'; $v = 'x'; $w = 'onclick="x"';
        $denied = wp_kses_attr_check($n, $v, $w, 'n', 'a', wp_kses_allowed_html('post'));
        $n2 = 'href'; $v2 = 'http://a/'; $w2 = 'href="http://a/"';
        $kept = wp_kses_attr_check($n2, $v2, $w2, 'n', 'a', wp_kses_allowed_html('post'));
        return false === $denied && '' === $n && '' === $v && '' === $w
            && true === $kept && 'href' === $n2 && 'http://a/' === $v2;"#,
    );
    yes(
        "exception_in_a_filter_is_rethrown",
        r#"$f = function () { throw new RuntimeException('boom'); };
        add_filter('pre_kses', $f);
        try { wp_kses_post('x'); $r = 'no exception'; } catch (RuntimeException $e) { $r = $e->getMessage(); }
        remove_filter('pre_kses', $f);
        return 'boom' === $r;"#,
    );
    yes(
        "lexical_functions_match_wordpress",
        r#"return wp_kses_no_null("a\x01b\\\\0c") === 'abc'
            && wp_kses_no_null("a\\\\0", array('slash_zero' => 'keep')) === "a\\\\0"
            && wp_kses_normalize_entities('&amp; &bogus; &#65;') === '&amp; &amp;bogus; &#065;'
            && wp_kses_named_entities(array('&nbsp;', 'nbsp')) === '&nbsp;'
            && wp_kses_named_entities(array('&zz;', 'zz')) === '&amp;zz;'
            && wp_kses_xml_named_entities(array('&nbsp;', 'nbsp')) === "\u{a0}"
            && wp_kses_normalize_entities2(array('&#0065;', '0065')) === '&#065;'
            && wp_kses_normalize_entities3(array('&#x0041;', '0041')) === '&#x41;'
            && _wp_kses_decode_entities_chr(array('&#65;', '65')) === 'A'
            && _wp_kses_decode_entities_chr_hexdec(array('&#x41;', '41')) === 'A'
            && valid_unicode(65) && ! valid_unicode(0xFFFE)
            && wp_kses_decode_entities('&#65;&#x42;') === 'AB'
            && wp_kses_bad_protocol('javascript:x', array('http')) === 'x'
            && wp_kses_hair_parse('a="b" c') === array('a="b" ', 'c')
            && wp_kses_attr_parse('<a b>') === array('<a ', 'b', '>')
            && wp_kses_array_lc(array('A' => array('HREF' => true))) === array('a' => array('href' => true))
            && wp_kses_check_attr_val('abc', 'n', 'maxlen', 2) === false
            && wp_kses_hair('1 b="c"', array('http'))[1]['name'] === 1
            && wp_kses_version() === '0.2.2'
            && in_array('https', wp_allowed_protocols(), true)
            && in_array('href', wp_kses_uri_attributes(), true)
            && safecss_filter_attr('color: red; behavior: x') === 'color: red';"#,
    );
    yes(
        "init_filters_register_by_name",
        r#"kses_init_filters();
        $ok = has_filter('title_save_pre', 'wp_filter_kses') === 10 && has_filter('content_save_pre', 'wp_filter_post_kses') === 10
            && has_filter('content_save_pre', 'wp_filter_global_styles_post') === 9
            && apply_filters('title_save_pre', '<b onclick=\"x\">t</b>') === '<b>t</b>';
        kses_remove_filters();
        return $ok && false === has_filter('title_save_pre', 'wp_filter_kses');"#,
    );

    request(&php, &root, "");
    yes(
        "write_through_a_reference_takes_effect",
        r#"$r = &$GLOBALS['allowedposttags']['a'];
        $before = wp_kses_post('<a title="t">a</a>');
        unset($r['title']);
        $after = wp_kses_post('<a title="t">a</a>');
        $r['data-z'] = true;
        $added = wp_kses_post('<a data-z="1">a</a>');
        unset($r);
        return $before === '<a title="t">a</a>' && $after === '<a>a</a>' && $added === '<a data-z="1">a</a>' ? true : [$before, $after, $added];"#,
    );

    request(&php, &root, "");
    yes(
        "a_destructor_running_kses_while_the_old_allowlist_is_freed",
        r#"final class SpeedySpecKsesDestructs { public function __destruct() { $GLOBALS['speedyspec_seen'] = wp_kses_post('<i>d</i>'); } }
        $o = new SpeedySpecKsesDestructs();
        $GLOBALS['allowedposttags']['span']['data-d'] = array('value_callback' => function ($v) use ($o) { return true; });
        unset($o);
        $first = wp_kses_post('<span data-d="1">a</span>');
        $GLOBALS['allowedposttags'] = array('b' => array(), 'i' => array());
        $second = wp_kses_post('<b>y</b><span>s</span>');
        $third = wp_kses_post('<i>z</i>');
        return $first === '<span data-d="1">a</span>' && $second === '<b>y</b>s' && $third === '<i>z</i>'
            && ($GLOBALS['speedyspec_seen'] ?? null) === '<i>d</i>';"#,
    );

    request(
        &php,
        &root,
        "define('CUSTOM_TAGS', true); $GLOBALS['allowedposttags'] = array('b' => array(), 'input' => array());
        $GLOBALS['allowedtags'] = array('i' => array()); $GLOBALS['allowedentitynames'] = array('amp');
        $GLOBALS['allowedxmlentitynames'] = array('amp');",
    );
    yes(
        "custom_tags_defined_uses_user_globals",
        r#"return wp_kses_post('<b>x</b><i>y</i><form>z</form>&nbsp;') === '<b>x</b>yz&amp;nbsp;'
            && wp_kses_data('<b>x</b><i>y</i>') === 'x<i>y</i>'
            && ! isset(wp_kses_allowed_html('post')['form']);"#,
    );
    println!("all kses PHP cases passed");
}

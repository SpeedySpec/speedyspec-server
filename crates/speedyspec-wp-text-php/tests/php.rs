//! The text ports over PHP, and the native formatting functions, from the embedded PHP. PHP boots once per process
//! (`harness = false`); each group of cases runs in a fresh request.

use std::rc::Rc;

use speedyspec_container::Container;
use speedyspec_container_php::ContainerArea;
use speedyspec_cqrs::{QueryHandler, bind_query_handler};
use speedyspec_hooks_memory::MemoryHooks;
use speedyspec_php::{BootOptions, NativeArea, Php, PhpError};
use speedyspec_php_ext::{Value, twins_area};
use speedyspec_wp_hooks_memory::MemoryHookStore;
use speedyspec_wp_hooks_php::WpHooksArea;
use speedyspec_wp_kses_php::KsesArea;
use speedyspec_wp_shortcode_contracts::ShortcodeTagNames;
use speedyspec_wp_text::messages::{ConvertChars, WpStripAllTags};
use speedyspec_wp_text_contracts::TextError;
use speedyspec_wp_text_contracts::{
    Diagnostics, LinkContext, Locale, MimeTypes, RandomSource, SiteSettings, Smilies,
    TexturizeOverrides, Translator, WordCountType,
};
use speedyspec_wp_text_php::TextArea;
use speedyspec_wp_text_php::adapters::*;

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

/// The WordPress functions the adapters call, as a test site answers them.
const STUBS: &str = r#"
function get_option($name, $default = false) {
    return ['blog_charset' => 'ISO-8859-1', 'use_smilies' => '0', 'use_balanceTags' => '1'][$name] ?? $default;
}
function wp_get_word_count_type() { return 'characters_excluding_spaces'; }
function __($text, $domain = 'default') { return apply_filters('gettext', $text, $text, $domain); }
function _x($text, $context, $domain = 'default') { return apply_filters('gettext_with_context', $text, $text, $context, $domain); }
function get_locale() { return 'de_DE'; }
function wp_get_mime_types() { return apply_filters('mime_types', ['jpg|jpeg' => 'image/jpeg', 'txt' => 'text/plain']); }
function get_allowed_mime_types() { return $GLOBALS['allowed'] ?? ['txt' => 'text/plain']; }
function wp_is_internal_link($url) { return str_contains($url, 'example.org'); }
function includes_url($path = '') { return 'http://example.org/wp-includes/' . $path; }
function site_url() { return 'http://example.org'; }
function _deprecated_function($f, $v, $r = '') { $GLOBALS['seen'][] = "$f $v $r"; }
function _deprecated_argument($f, $v, $m = '') { $GLOBALS['seen'][] = "arg $f $v $m"; }
function wp_trigger_error($f, $m, $l = E_USER_NOTICE) { $GLOBALS['seen'][] = "error $f $m $l"; }
$GLOBALS['wpsmiliestrans'] = [':)' => 'smile.png'];
$GLOBALS['wp_smiliessearch'] = '/:\)/';
$GLOBALS['shortcode_tags'] = ['gallery' => '__return_empty_string', 'caption' => '__return_empty_string'];
$GLOBALS['wp_cockneyreplace'] = ["'tain't" => '&#8217;tain&#8217;t'];
return true;
"#;

fn main() {
    let container = Rc::new(Container::new());
    let hooks = WpHooksArea::new(container.clone(), Rc::new(MemoryHookStore::new()));
    let kses = KsesArea::new(container.clone(), hooks.api());
    let text = TextArea::new(container.clone(), hooks.api(), kses.api());
    let api = text.api();
    let hook_api = hooks.api();
    let areas: Vec<Rc<dyn NativeArea>> = vec![
        twins_area(),
        Rc::new(ContainerArea::new("tests", container.clone())),
        Rc::new(hooks),
        Rc::new(kses),
        Rc::new(text),
    ];
    let php = Php::boot(BootOptions {
        hooks: Rc::new(MemoryHooks::new()),
        preload: &[],
        areas,
        strip_native_under: Vec::new(),
    })
    .expect("PHP boots");

    php.restart_request().expect("a request");
    check(
        "stubs load",
        matches!(eval(STUBS), Ok(Value::Bool(true))),
        (),
    );

    let settings = PhpSiteSettings;
    check(
        "blog_charset",
        settings.blog_charset().ok().as_deref() == Some("ISO-8859-1"),
        settings.blog_charset(),
    );
    check(
        "use_smilies",
        settings.use_smilies().ok() == Some(false),
        (),
    );
    check(
        "use_balance_tags",
        settings.use_balance_tags().ok() == Some(true),
        (),
    );
    check(
        "word_count_type",
        settings.word_count_type().ok() == Some(WordCountType::CharactersExcludingSpaces),
        (),
    );
    check(
        "locale",
        PhpLocale.locale().ok().as_deref() == Some("de_DE"),
        (),
    );
    let mimes = PhpMimeTypes::uncached().mime_types().unwrap();
    check(
        "mime_types",
        mimes.first().map(|(e, t)| (e.clone(), t.clone()))
            == Some((b"jpg|jpeg".to_vec(), b"image/jpeg".to_vec())),
        &mimes,
    );
    check(
        "allowed_mime_types",
        PhpMimeTypes::uncached().allowed_mime_types().unwrap().len() == 1,
        (),
    );
    eval("mt_srand(1); return true;").unwrap();
    let draws: Vec<i64> = (0..5).map(|_| PhpRandom.rand(0, 2).unwrap()).collect();
    check(
        "rand follows mt_srand",
        draws == vec![1, 2, 0, 2, 1],
        &draws,
    );
    let smilies = PhpSmilies;
    check(
        "smilies search",
        smilies.search().unwrap() == Some(b"/:\\)/".to_vec()),
        smilies.search(),
    );
    check(
        "smilies keys",
        smilies.smileys().unwrap() == vec![b":)".to_vec()],
        (),
    );
    check(
        "smiley image",
        smilies.image(b":)").unwrap() == Some(b"smile.png".to_vec()),
        (),
    );
    check(
        "includes_url",
        smilies.includes_url(b"x").unwrap() == b"http://example.org/wp-includes/x",
        (),
    );
    check(
        "internal link",
        PhpLinkContext
            .is_internal_link(b"http://example.org/a")
            .unwrap(),
        (),
    );
    let tags = PhpShortcodeTags;
    let names: Vec<Vec<u8>> = tags
        .tag_names()
        .iter()
        .map(|t| t.as_bytes().to_vec())
        .collect();
    check(
        "shortcode names",
        names == vec![b"gallery".to_vec(), b"caption".to_vec()],
        &names,
    );
    let before = tags.generation();
    eval("$GLOBALS['shortcode_tags']['audio'] = 'x'; return true;").unwrap();
    check(
        "shortcode generation changes",
        tags.generation() != before,
        (),
    );
    let cockney = PhpTexturizeOverrides.cockney().unwrap();
    check(
        "cockney",
        cockney.as_ref().map(|p| p.len()) == Some(1),
        &cockney,
    );
    PhpDiagnostics.deprecated_function("f", "1.0", "g").unwrap();
    check(
        "diagnostics",
        matches!(
            eval("return $GLOBALS['seen'][0] === 'f 1.0 g';"),
            Ok(Value::Bool(true))
        ),
        (),
    );

    eval("add_filter('gettext', function ($t) { return 'T:' . $t; }); return true;").unwrap();
    check(
        "gettext reaches the translator",
        PhpTranslator.translate("a", "default").ok().as_deref() == Some("T:a"),
        (),
    );

    eval("function wp_is_internal_link($u) { throw new RuntimeException('nope'); }").ok();
    php.restart_request().expect("a request");
    eval("function get_locale() { throw new RuntimeException('nope'); } return true;").unwrap();
    let error = PhpLocale.locale().unwrap_err();
    check(
        "adapter exception keeps payload",
        error
            .payload
            .as_ref()
            .is_some_and(|p| p.downcast_ref::<Value>().is_some()),
        &error,
    );
    println!("all text-php adapter checks passed");

    natives(&php, &api);
    texturize_internals(&php);
    callbacks(&php);
    esc_sql(&php);
    review_fixes(&php, &container);
    swap(&php, &hook_api);
    println!("all text-php native checks passed");
}

/// A fresh request with the stubs loaded.
fn request(php: &Php) {
    php.restart_request().expect("a request");
    check(
        "stubs load",
        matches!(eval(STUBS), Ok(Value::Bool(true))),
        (),
    );
    eval("function get_option($name, $default = false) { return ['blog_charset' => 'UTF-8', 'use_smilies' => '1'][$name] ?? $default; } return true;")
        .ok();
}

fn yes(name: &str, code: &str) {
    let r = eval(code);
    check(name, matches!(r, Ok(Value::Bool(true))), r);
}

fn natives(php: &Php, api: &std::rc::Rc<speedyspec_wp_text::TextApi>) {
    php.restart_request().expect("a request");
    let names = speedyspec_wp_text_php::native_names();
    check("natives listed", names.len() >= 75, names.len());
    for name in &names {
        let exists = eval(&format!(
            "return function_exists('{}');",
            name.replace('\\', "\\\\")
        ));
        check(
            &format!("native {name} exists"),
            matches!(exists, Ok(Value::Bool(true))),
            exists,
        );
    }

    request(php);
    let cases: [(&str, &[u8]); 6] = [
        (
            "return wptexturize(\"'a' -- b\");",
            "&#8216;a&#8217; &#8212; b".as_bytes(),
        ),
        ("return wpautop(\"a\\n\\nb\");", b"<p>a</p>\n<p>b</p>\n"),
        (
            "return esc_html('<a href=\"x\">');",
            b"&lt;a href=&quot;x&quot;&gt;",
        ),
        (
            "return esc_url('http://a.b/?c&d');",
            b"http://a.b/?c&#038;d",
        ),
        ("return sanitize_title('Hello World');", b"hello-world"),
        ("return sanitize_file_name('a b.txt');", b"a-b.txt"),
    ];
    eval("add_filter('sanitize_title', 'sanitize_title_with_dashes', 10, 3); return true;")
        .unwrap();
    for (code, expected) in cases {
        let got = eval(code);
        let bytes = match &got {
            Ok(Value::Str(s)) => s.as_bytes().to_vec(),
            Ok(Value::Bytes(b)) => b.clone(),
            _ => Vec::new(),
        };
        check(
            code,
            bytes == expected,
            (&got, String::from_utf8_lossy(expected)),
        );
    }
    let texturized = api.wptexturize(&Value::Str("\"x\"".into()), false).unwrap();
    check(
        "native equals rust",
        eval("return wptexturize('\"x\"');").ok() == Some(texturized),
        (),
    );

    request(php);
    yes(
        "sanitize_locale_name_refuses_non_strings_unfiltered",
        r#"add_filter('sanitize_locale_name', function () { return 'filtered'; });
        return sanitize_locale_name(array('en_US')) === '' && sanitize_locale_name(5) === ''
            && sanitize_locale_name('en US') === 'filtered';"#,
    );
    yes(
        "pre_kses_less_than_runs_only_in_legacy_mode",
        r#"$legacy = wp_pre_kses_less_than('a < b') === 'a &lt; b';
        $GLOBALS['wp_kses_operating_mode'] = 'html-api';
        $skipped = wp_pre_kses_less_than('a < b') === 'a < b';
        $GLOBALS['wp_kses_operating_mode'] = null;
        $null = wp_pre_kses_less_than('a < b') === 'a &lt; b';
        $GLOBALS['wp_kses_operating_mode'] = 'legacy';
        return $legacy && $skipped && $null;"#,
    );
    yes(
        "argument_count_error",
        r#"try { esc_html(); return false; } catch (ArgumentCountError $e) {
            return $e->getMessage() === 'Too few arguments to function esc_html(), 0 passed and exactly 1 expected'; }"#,
    );
    yes(
        "reentrant_filter",
        r#"add_filter('attribute_escape', function ($safe) {
            static $inside = false;
            if ($inside) { return $safe; }
            $inside = true; $inner = esc_attr('<'); $inside = false;
            return $inner . $safe;
        });
        $first = esc_attr('"');
        add_filter('the_content', function ($t) { return wptexturize($t); });
        add_filter('run_wptexturize', function ($run) {
            static $inside = false;
            if ($inside) { return $run; }
            $inside = true; $GLOBALS['inner'] = apply_filters('the_content', "'x'"); $inside = false;
            return $run;
        });
        $second = wptexturize("'y'", true);
        return $first === '&lt;&quot;' && $second === '&#8216;y&#8217;' && $GLOBALS['inner'] === '&#8216;x&#8217;';"#,
    );
    request(php);
    yes(
        "exception_in_callback_rethrows",
        r#"$thrown = new LogicException('no');
        add_filter('clean_url', function () use ($thrown) { throw $thrown; });
        try { esc_url('http://a.b'); return false; } catch (LogicException $e) { return spl_object_id($e) === spl_object_id($thrown); }"#,
    );
    request(php);
    let exited = eval(
        "add_filter('clean_url', function () { exit(); }); esc_url('http://a.b'); return 'kept going';",
    );
    check(
        "exit_in_callback_unwinds",
        matches!(&exited, Err(PhpError::Exit(_))),
        &exited,
    );
    request(php);
    yes(
        "next request works after exit",
        "return esc_html('<') === '&lt;';",
    );

    request(php);
    yes(
        "run_wptexturize_false_sticks",
        r#"add_filter('run_wptexturize', '__return_false');
        function __return_false() { return false; }
        $a = wptexturize("'a'");
        remove_all_filters('run_wptexturize');
        return $a === "'a'" && wptexturize("'b'") === "'b'";"#,
    );
    request(php);
    yes(
        "run_wptexturize_is_per_request",
        "return wptexturize(\"'b'\") === '&#8216;b&#8217;';",
    );

    request(php);
    yes(
        "wp_parse_str_by_reference",
        r#"wp_parse_str('a=1&b[]=2', $out);
        $f = 'wp_parse_str';
        try { $f('a=1', array()); $literal = 'no error'; }
        catch (Error $e) { $literal = $e->getMessage(); }
        try { $f('a=1'); $short = 'no error'; }
        catch (ArgumentCountError $e) { $short = $e->getMessage(); }
        $r = new ReflectionFunction('wp_parse_str');
        $params = array_map(function ($p) { return array($p->getName(), $p->isPassedByReference()); }, $r->getParameters());
        return $out === ['a' => '1', 'b' => ['2']] && $r->isInternal()
            && $params === array(array('input_string', false), array('result', true))
            && 'wp_parse_str(): Argument #2 ($result) could not be passed by reference' === $literal
            && 'Too few arguments to function wp_parse_str(), 1 passed and exactly 2 expected' === $short
            ? true : array($out, $r->isInternal(), $params, $literal, $short);"#,
    );
    yes(
        "wp_unslash_walks_objects",
        r#"// WordPress's own, which stay PHP.
        function map_deep($value, $callback) {
            if (is_array($value)) { foreach ($value as $index => $item) { $value[$index] = map_deep($item, $callback); } }
            elseif (is_object($value)) { foreach (get_object_vars($value) as $n => $v) { $value->$n = map_deep($v, $callback); } }
            else { $value = call_user_func($callback, $value); }
            return $value;
        }
        function stripslashes_from_strings_only($value) { return is_string($value) ? stripslashes($value) : $value; }
        function stripslashes_deep($value) { return map_deep($value, 'stripslashes_from_strings_only'); }
        $o = new stdClass(); $o->x = "a\\'b"; $r = wp_unslash(['k' => $o]); return $r['k']->x === "a'b";"#,
    );
    yes(
        "stringable_objects_are_cast",
        r#"$o = new class { public function __toString(): string { return 'foo<bar'; } };
        wp_parse_str($o, $out);
        return esc_html($o) === 'foo&lt;bar' && $out === ['foo<bar' => ''];"#,
    );
    yes(
        "unstringable_object_throws",
        r#"try { esc_html(new stdClass()); return false; } catch (Error $e) { return str_contains($e->getMessage(), 'could not be converted to string'); }"#,
    );
    yes(
        "mime_types_filter_is_seen_on_every_call",
        r#"$before = sanitize_file_name('zzz');
        add_filter('mime_types', function ($m) { $m['zzz'] = 'x/y'; return $m; });
        $during = sanitize_file_name('zzz');
        remove_all_filters('mime_types');
        $after = sanitize_file_name('zzz');
        return $before === 'zzz' && $during === 'unnamed-file.zzz' && $after === 'zzz';"#,
    );
    yes("seems_utf8_is_bool", "return seems_utf8('a') === true;");
    yes(
        "sanitize_hex_color_null",
        "return sanitize_hex_color('nope') === null && sanitize_hex_color('') === '';",
    );
    yes("is_email_false", "return is_email('x') === false;");
    yes(
        "wp_html_split_array",
        "return wp_html_split('a<b>c') === ['a', '<b>', 'c'];",
    );
    yes(
        "translate_smiley_array_arg",
        "return translate_smiley([':)']) !== '';",
    );
    yes(
        "wp_rel_callback_array_arg",
        r#"return wp_rel_callback(['<a href="/x">', 'href="/x"'], 'nofollow') === '<a href="/x" rel="nofollow">';"#,
    );
}

/// A handler bound in place of the text API's, as a site or plugin may bind one.
struct Fixed;

impl QueryHandler<ConvertChars> for Fixed {
    fn handle(&self, _: ConvertChars) -> Result<Vec<u8>, TextError> {
        Ok(b"bound".to_vec())
    }
}

impl QueryHandler<WpStripAllTags> for Fixed {
    fn handle(&self, _: WpStripAllTags) -> Result<Vec<u8>, TextError> {
        Ok(b"bound".to_vec())
    }
}

/// A PHP string literal for `bytes`.
fn php_literal(bytes: &str) -> String {
    format!("'{}'", bytes.replace('\\', "\\\\").replace('\'', "\\'"))
}

fn php_list(v: &serde_json::Value) -> String {
    let items: Vec<String> = v
        .as_array()
        .unwrap()
        .iter()
        .map(|i| php_literal(i.as_str().unwrap()))
        .collect();
    format!("array({})", items.join(", "))
}

/// The four helpers `wptexturize()` uses, from PHP, against what WordPress 7.2-RC2's own functions return
/// (speedyspec-wp-text's `tests/fixtures/texturize-internals-7.2-RC2.json`).
fn texturize_internals(php: &Php) {
    let f: serde_json::Value = serde_json::from_str(include_str!(
        "../../speedyspec-wp-text/tests/fixtures/texturize-internals-7.2-RC2.json"
    ))
    .unwrap();
    let lit = |k: &str| php_literal(f[k].as_str().unwrap());
    request(php);
    yes(
        "texturize_helpers_are_internal",
        r#"foreach (['wptexturize_primes', '_wptexturize_pushpop_element', '_get_wptexturize_split_regex', '_get_wptexturize_shortcode_regex'] as $f) {
            if (! (new ReflectionFunction($f))->isInternal()) { return $f; }
        }
        return true;"#,
    );
    yes(
        "texturize_split_regex_is_stable",
        &format!(
            "$sc = _get_wptexturize_shortcode_regex({});
            return $sc === {} && _get_wptexturize_split_regex() === {} && _get_wptexturize_split_regex('0') === {}
                && _get_wptexturize_split_regex($sc) === {} && _get_wptexturize_split_regex('') === {};",
            php_list(&f["shortcode_names"]),
            lit("shortcode"),
            lit("split_empty"),
            lit("split_zero"),
            lit("split_sc"),
            lit("split_empty_again"),
        ),
    );
    // The fixture was recorded with WordPress's default spaces; this request's stubs leave wp_spaces_regexp alone.
    for (i, case) in f["primes"].as_array().unwrap().iter().enumerate() {
        let args: Vec<String> = case["args"]
            .as_array()
            .unwrap()
            .iter()
            .map(|a| php_literal(a.as_str().unwrap()))
            .collect();
        yes(
            &format!("texturize_primes_matches_wordpress[{i}]"),
            &format!(
                "$r = wptexturize_primes({}); return $r === {} ? true : $r;",
                args.join(", "),
                php_literal(case["result"].as_str().unwrap())
            ),
        );
    }
    for (i, case) in f["stacks"].as_array().unwrap().iter().enumerate() {
        yes(
            &format!("texturize_pushpop_matches_wordpress[{i}]"),
            &format!(
                "$s = {}; $r = _wptexturize_pushpop_element({}, $s, {}); return null === $r && $s === {} ? true : $s;",
                php_list(&case["stack"]),
                php_literal(case["text"].as_str().unwrap()),
                php_list(&case["disabled"]),
                php_list(&case["result"]),
            ),
        );
    }
    yes(
        "texturize_pushpop_by_reference",
        r#"$s = array(3 => 'pre'); _wptexturize_pushpop_element('<code>', $s, array('code'));
        $keys = array_keys($s);
        try { _wptexturize_pushpop_element('<code>', $undefined, array('code')); $null = 'no error'; }
        catch (TypeError $e) { $null = $e->getMessage(); }
        try { $str = 'x'; _wptexturize_pushpop_element('</code>', $str, array('code')); $count = 'no error'; }
        catch (TypeError $e) { $count = $e->getMessage(); }
        $f = '_wptexturize_pushpop_element';
        try { $f('<code>', array(), array('code')); $literal = 'no error'; } catch (Error $e) { $literal = $e->getMessage(); }
        return $s === array(3 => 'pre', 4 => 'code') && $keys === array(3, 4)
            && 'array_push(): Argument #1 ($array) must be of type array, null given' === $null
            && 'count(): Argument #1 ($value) must be of type Countable|array, string given' === $count
            && '_wptexturize_pushpop_element(): Argument #2 ($stack) could not be passed by reference' === $literal
            ? true : array($s, $null, $count, $literal);"#,
    );
}

/// `esc_sql()` hands its data to `$wpdb->_escape()`, so a `db.php` drop-in's override is used; with no `$wpdb` it
/// fails as WordPress does.
fn esc_sql(php: &Php) {
    request(php);
    yes(
        "esc_sql_is_internal",
        "return (new ReflectionFunction('esc_sql'))->isInternal();",
    );
    yes(
        "esc_sql_calls_wpdb_escape",
        r#"if (! class_exists('SpeedySpecEscSqlDb')) {
            eval('class SpeedySpecEscSqlDb { public $seen = []; public function _escape($data) { $this->seen[] = $data; return is_array($data) ? array_map(fn ($v) => "<$v>", $data) : "[$data]"; } }');
        }
        $saved = $GLOBALS['wpdb'] ?? null;
        $GLOBALS['wpdb'] = new SpeedySpecEscSqlDb();
        try {
            $one = esc_sql("o'k");
            $many = esc_sql(['a' => 'x', 'b' => 'y']);
            $seen = $GLOBALS['wpdb']->seen;
        } finally {
            $GLOBALS['wpdb'] = $saved;
        }
        return $one === "[o'k]" && $many === ['a' => '<x>', 'b' => '<y>'] && $seen === ["o'k", ['a' => 'x', 'b' => 'y']]
            ? true : [$one, $many, $seen];"#,
    );
    yes(
        "esc_sql_without_wpdb",
        r#"$saved = $GLOBALS['wpdb'] ?? null;
        unset($GLOBALS['wpdb']);
        try {
            esc_sql('x');
            $message = 'no error';
        } catch (Error $e) {
            $message = get_class($e) . ': ' . $e->getMessage();
        } finally {
            $GLOBALS['wpdb'] = $saved;
        }
        return $message === 'Error: Call to a member function _escape() on null' ? true : $message;"#,
    );
}

/// The callbacks WordPress passes by name, called by name from PHP as a plugin's own `preg_replace_callback()` would.
/// `compat/formatting` replays RC2's own match arrays through each.
fn callbacks(php: &Php) {
    request(php);
    yes(
        "callbacks_are_internal",
        r#"foreach (['_autop_newline_preservation_helper', '_make_url_clickable_cb', '_make_web_ftp_clickable_cb',
            '_make_email_clickable_cb', '_make_clickable_rel_attr', '_links_add_base', '_links_add_target',
            'wp_pre_kses_less_than_callback', '_wp_iso_convert'] as $f) {
            if (! (new ReflectionFunction($f))->isInternal()) { return $f; }
        }
        return true;"#,
    );
    yes(
        "primes_with_an_empty_open_quote_throws_value_error",
        r#"try { wptexturize_primes("it's", "'", '&#8242;', '', '&#8217;'); return 'no error'; }
        catch (ValueError $e) { return $e->getMessage() === 'explode(): Argument #1 ($separator) cannot be empty' ? true : $e->getMessage(); }"#,
    );
    yes(
        "callbacks_ignore_huge_match_keys",
        r#"return _make_email_clickable_cb([1 => ' ', 2 => 'a', 3 => 'b.co', 3000000000 => 'x'])
            === ' <a href="mailto:a@b.co">a@b.co</a>';"#,
    );
    yes(
        "callbacks_run_from_preg_replace_callback",
        r#"$iso = preg_replace_callback('#\=([0-9a-f]{2})#i', '_wp_iso_convert', 'a=3Db=e9');
        $autop = preg_replace_callback('/<(script|style|svg|math).*?<\/\1>/s', '_autop_newline_preservation_helper', "<script>a\nb</script>");
        $lt = preg_replace_callback('%<[^>]*?((?=<)|>|$)%', 'wp_pre_kses_less_than_callback', 'a < b <i>c</i>');
        $email = preg_replace_callback('#([\s>])([.0-9a-z_+-]+)@(([0-9a-z-]+\.)+[0-9a-z]{2,})#i', '_make_email_clickable_cb', ' x@example.com');
        $GLOBALS['_links_add_target'] = '_top';
        $target = preg_replace_callback('!<(a)((\s[^>]*)?)>!i', '_links_add_target', '<a href="x" target="y">');
        return $iso === "a=b\xe9" && $autop === "<script>a<WPPreserveNewline />b</script>"
            && $lt === 'a &lt; b <i>c</i>' && $email === ' <a href="mailto:x@example.com">x@example.com</a>'
            && $target === '<a href="x" target="_top">'
            ? true : array($iso, $autop, $lt, $email, $target);"#,
    );
}

fn review_fixes(php: &Php, container: &Rc<Container>) {
    request(php);
    yes(
        "allowed_mime_types_follow_the_current_user",
        r#"$GLOBALS['allowed'] = ['txt' => 'text/plain'];
        $before = sanitize_file_name('page.html.txt');
        $GLOBALS['allowed'] = ['txt' => 'text/plain', 'html' => 'text/html'];
        $after = sanitize_file_name('page.html.txt');
        return $before === 'page.html_.txt' && $after === 'page.html.txt';"#,
    );
    yes(
        "array_reads_as_Array",
        "return @esc_html(['x']) === 'Array' && @esc_attr([]) === 'Array';",
    );
    yes(
        "wp_strip_all_tags_rejects_stringable_objects",
        r#"$o = new class { public function __toString(): string { return '<b>x</b>'; } };
        $GLOBALS['seen'] = [];
        return wp_strip_all_tags($o) === '' && count($GLOBALS['seen']) === 1;"#,
    );
    bind_query_handler::<ConvertChars>(container, |_, _| {
        Ok(Rc::new(Fixed) as Rc<dyn QueryHandler<ConvertChars>>)
    });
    bind_query_handler::<WpStripAllTags>(container, |_, _| {
        Ok(Rc::new(Fixed) as Rc<dyn QueryHandler<WpStripAllTags>>)
    });
    yes(
        "fast_path_honours_a_rebound_handler",
        "return convert_chars('a') === 'bound' && wp_strip_all_tags('a') === 'bound';",
    );
}

/// Whether the callback `id` at `priority` on `hook` is stored as a Rust callback.
fn is_rust(hooks: &speedyspec_wp_hooks::WpHookApi, hook: &str, id: &str, priority: i64) -> bool {
    use speedyspec_wp_hooks_contracts::{ArrayKey, Callback, HookName};
    let name = HookName::from(hook);
    let Some(found) = name.key().ok().and_then(|k| hooks.store().hook(k)) else {
        return false;
    };
    let state = found.state();
    state
        .callbacks
        .get(&ArrayKey::Int(priority))
        .and_then(|slice| slice.get(&ArrayKey::from_str_key(id)))
        .is_some_and(|e| matches!(e.callback, Callback::Rust { .. }))
}

/// Formatting's callbacks added by name run as Rust callbacks, unchanged in every way a plugin can see.
fn swap(php: &Php, hooks: &Rc<speedyspec_wp_hooks::WpHookApi>) {
    // The probe: whether a `clean_url` callback (fired on every esc_url() call) sees an `esc_url` frame.
    const PROBE: &str = r#"function swap_probe($url) {
        $GLOBALS['frame'] = in_array('esc_url', array_column(debug_backtrace(), 'function'), true);
        return $url;
    }
    function swap_unswapped($hook, $callback, $priority = 10, $args = 1) {
        if (!isset($GLOBALS['wp_filter'][$hook])) { $GLOBALS['wp_filter'][$hook] = new WP_Hook(); }
        $GLOBALS['wp_filter'][$hook]->add_filter($hook, $callback, $priority, $args);
    }
    add_filter('clean_url', 'swap_probe');
    return true;"#;
    request(php);
    yes("probe loads", PROBE);
    yes(
        "swapped_callback_has_no_php_frame",
        r#"add_filter('swap_a', 'esc_url'); apply_filters('swap_a', 'http://a.b'); $swapped = $GLOBALS['frame'];
        swap_unswapped('swap_b', 'esc_url'); apply_filters('swap_b', 'http://a.b'); $unswapped = $GLOBALS['frame'];
        return $swapped === false && $unswapped === true;"#,
    );
    yes(
        "identity_is_unchanged",
        r#"add_filter('swap_c', 'wpautop');
        $ok = has_filter('swap_c', 'wpautop') === 10
            && $GLOBALS['wp_filter']['swap_c']->callbacks[10]['wpautop'] === ['function' => 'wpautop', 'accepted_args' => 1];
        return $ok && remove_filter('swap_c', 'wpautop') === true && has_filter('swap_c', 'wpautop') === false;"#,
    );
    yes(
        "order_is_kept",
        r#"$run = function ($hook, $add) {
            $GLOBALS['log'] = [];
            $a = function ($t) use ($hook, $add) { $GLOBALS['log'][] = 'a'; remove_filter($hook, 'wpautop'); $add($hook, 'wpautop'); return $t; };
            $b = function ($t) { $GLOBALS['log'][] = 'b:' . $t; return $t; };
            $add($hook, $a); $add($hook, 'wpautop'); $add($hook, $b);
            return [apply_filters($hook, 'x'), $GLOBALS['log']];
        };
        $swapped = $run('swap_d', 'add_filter');
        $unswapped = $run('swap_e', 'swap_unswapped');
        $plain = function ($hook, $cb) { add_filter($hook, $cb); };
        $GLOBALS['log'] = [];
        add_filter('swap_f', function ($t) { $GLOBALS['log'][] = 'a'; return $t; });
        add_filter('swap_f', 'wpautop');
        add_filter('swap_f', function ($t) { $GLOBALS['log'][] = 'b:' . $t; return $t; });
        apply_filters('swap_f', 'x');
        return $swapped === $unswapped && $GLOBALS['log'] === ['a', "b:<p>x</p>\n"];"#,
    );
    yes(
        "case_and_backslash_swap",
        r#"$GLOBALS['frame'] = null; add_filter('swap_g', '\\ESC_URL'); apply_filters('swap_g', 'http://a.b');
        return $GLOBALS['frame'] === false && has_filter('swap_g', '\\ESC_URL') === 10;"#,
    );
    check(
        "case_and_backslash_swap is Rust",
        is_rust(hooks, "swap_g", "\\ESC_URL", 10),
        (),
    );
    yes(
        "namespaced_name_is_not_swapped",
        r#"eval('namespace Other; function wpautop($t) { return "other"; }');
        add_filter('swap_h', 'Other\\wpautop');
        return apply_filters('swap_h', 'x') === 'other';"#,
    );
    check(
        "namespaced_name_is_not_swapped is PHP",
        !is_rust(hooks, "swap_h", "Other\\wpautop", 10),
        (),
    );
    yes(
        "second_argument_reaches_the_body",
        r#"add_filter('swap_i', 'wpautop', 10, 2);
        return apply_filters('swap_i', "a\nb", false) === wpautop("a\nb", false) && wpautop("a\nb", false) !== wpautop("a\nb");"#,
    );
    yes(
        "zero_accepted_args_throws_as_php",
        r#"$catch = function ($f) { try { $f(); return null; } catch (Throwable $e) { return [get_class($e), $e->getMessage()]; } };
        add_filter('swap_j', 'wpautop', 10, 0);
        swap_unswapped('swap_k', 'wpautop', 10, 0);
        $swapped = $catch(function () { apply_filters('swap_j', 'x'); });
        $unswapped = $catch(function () { apply_filters('swap_k', 'x'); });
        return $swapped !== null && $swapped === $unswapped;"#,
    );
    yes(
        "non_string_values_match_a_php_call",
        r#"$catch = function ($f) { try { return ['ok', @$f()]; } catch (Throwable $e) { return [get_class($e), $e->getMessage()]; } };
        add_filter('swap_l', 'wpautop'); add_filter('swap_m', 'sanitize_text_field');
        foreach ([null, 5, [], new stdClass] as $v) {
            foreach (['swap_l' => 'wpautop', 'swap_m' => 'sanitize_text_field'] as $hook => $f) {
                $hooked = $catch(function () use ($hook, $v) { return apply_filters($hook, $v); });
                $direct = $catch(function () use ($f, $v) { return $f($v); });
                if ($hooked != $direct) { return var_export([$f, $v, $hooked, $direct], true); }
            }
        }
        return true;"#,
    );
    yes(
        "inner_exception_is_the_same_object",
        r#"$e = new RuntimeException('inner');
        add_filter('clean_url', function () use ($e) { throw $e; });
        add_filter('swap_n', 'esc_url');
        try { apply_filters('swap_n', 'http://a.b'); return false; } catch (RuntimeException $caught) { return $caught === $e; }"#,
    );
    check(
        "inner_exception_is_the_same_object is Rust",
        is_rust(hooks, "swap_n", "esc_url", 10),
        (),
    );
    yes(
        "a_throwing_to_string_runs_once",
        r#"$GLOBALS['to_string'] = 0;
        $o = new class { public function __toString(): string { $GLOBALS['to_string']++; throw $GLOBALS['thrown'][] = new RuntimeException('s'); } };
        add_filter('swap_r', 'esc_url', 10, 3);
        try { apply_filters('swap_r', 'http://a.b', null, $o); return 'no throw'; }
        catch (RuntimeException $e) { return $GLOBALS['to_string'] === 1 && $e === $GLOBALS['thrown'][0]; }"#,
    );
    request(php);
    let exited = eval(
        "add_filter('clean_url', function () { exit(); }); add_filter('swap_o', 'esc_url'); apply_filters('swap_o', 'http://a.b'); return 'kept going';",
    );
    check(
        "exit_in_inner_filter_unwinds",
        matches!(&exited, Err(PhpError::Exit(_))),
        &exited,
    );
    request(php);
    yes(
        "next request works after an exit",
        "add_filter('swap_p', 'esc_html'); return apply_filters('swap_p', '<') === '&lt;';",
    );
    // review_fixes() bound a fixed ConvertChars handler.
    yes(
        "rebound_handler_is_honoured",
        "add_filter('swap_q', 'convert_chars'); return apply_filters('swap_q', 'a') === 'bound';",
    );
    let mut names = speedyspec_wp_text::default_callback_names();
    names.push("wp_targeted_link_rel");
    for name in names {
        eval(&format!("add_filter('swap_all', '{name}'); return true;")).unwrap();
        check(
            &format!("default_filters_get_rust_callbacks: {name}"),
            is_rust(hooks, "swap_all", name, 10),
            (),
        );
    }
}

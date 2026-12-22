//! The translation functions in embedded PHP: the native `__()` family, the controller and file shells, and
//! WordPress's own l10n code around them, replayed against WordPress (`compat/i18n/cases.json`, recorded by
//! `compat/i18n/record.php` over the fixtures).
//!
//! PHP boots once per process, so this test has its own `main()` (`harness = false`).

use std::path::Path;
use std::rc::Rc;

use speedyspec_container::Container;
use speedyspec_hooks_memory::MemoryHooks;
use speedyspec_php::{BootOptions, NativeArea, Php, PhpError};
use speedyspec_wp_hooks_contracts::HookValue;
use speedyspec_wp_hooks_memory::MemoryHookStore;
use speedyspec_wp_hooks_php::WpHooksArea;
use speedyspec_wp_i18n_contracts::keys::{TEXT_DOMAIN_DIRECTORIES, TEXT_DOMAIN_REGISTRY};
use speedyspec_wp_i18n_contracts::{TextDomainDirectories, TextDomainRegistry};
use speedyspec_wp_i18n_php::{I18nArea, prepare_release};
use speedyspec_wp_utf8_php::Utf8Area;

fn check(name: &str, ok: bool, detail: impl std::fmt::Debug) {
    if ok {
        println!("ok: {name}");
    } else {
        eprintln!("FAIL: {name}: {detail:?}");
        std::process::exit(1);
    }
}

fn text(result: &Result<HookValue, PhpError>) -> String {
    match result {
        Ok(HookValue::Str(s)) => s.clone(),
        other => format!("{other:?}"),
    }
}

fn main() {
    let release = speedyspec_compat::wordpress_release(&speedyspec_compat::pinned_wordpress())
        .expect("the pinned release");
    let prepared = prepare_release(&release, &release.with_file_name("wordpress-i18n-port"))
        .expect("release prepared");
    let container = Rc::new(Container::new());
    let hooks = WpHooksArea::new(container.clone(), Rc::new(MemoryHookStore::new()));
    let i18n = I18nArea::new(container.clone(), hooks.api());
    let areas: Vec<Rc<dyn NativeArea>> = vec![Rc::new(hooks), Rc::new(Utf8Area), Rc::new(i18n)];
    let php = Php::boot(BootOptions {
        hooks: Rc::new(MemoryHooks::new()),
        preload: &[],
        areas,
        strip_native_under: Vec::new(),
    })
    .expect("PHP boots");

    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let load = format!(
        "define('SPEEDYSPEC_I18N_ROOT', {:?}); define('SPEEDYSPEC_I18N_DATA', {:?}); require {:?};",
        prepared.display().to_string(),
        root.join("crates/speedyspec-wp-i18n-files/tests/data")
            .display()
            .to_string(),
        root.join("compat/i18n/load.php").display().to_string(),
    );
    php.eval("speedyspec://test/load", &load)
        .expect("WordPress's l10n files load");

    let r = php.eval(
        "speedyspec://test/native",
        "return implode(',', array((new ReflectionFunction('__'))->isInternal() ? 'native' : 'php', (new ReflectionClass('WP_Translation_Controller'))->getFileName()));",
    );
    check(
        "underscores_is_native_and_classes_are_the_facade",
        text(&r) == "native,speedyspec://wp-i18n",
        &r,
    );

    let r = php.eval(
        "speedyspec://test/fast-path",
        &format!(
            "load_textdomain('fast', {:?}, 'de_DE'); $before = SpeedySpec\\WpI18n\\Native\\hot_stats();
             $t = array(__('baba', 'fast'), _n('baba', 'babas', 2, 'fast'), __('missing', 'fast'));
             $after = SpeedySpec\\WpI18n\\Native\\hot_stats();
             return json_encode(array($t, $after[0] - $before[0], $after[1] - $before[1]));",
            root.join("crates/speedyspec-wp-i18n-files/tests/data/simple.mo").display().to_string()
        ),
    );
    check(
        "plain_calls_take_the_fast_path",
        text(&r) == r#"[["dyado","dyado","missing"],3,0]"#,
        &r,
    );

    let r = php.eval(
        "speedyspec://test/empty-context",
        "$seen = array(); $cb = function ($t) use (&$seen) { $seen[] = $t; return $t; };
         add_filter('gettext_with_context', $cb);
         $out = array(_x('baba', '', 'fast'), _nx('baba', 'babas', 2, '', 'fast'), count($seen));
         remove_filter('gettext_with_context', $cb);
         return json_encode($out);",
    );
    check(
        "empty_context_runs_the_context_filters",
        text(&r) == r#"["dyado","dyado",1]"#,
        &r,
    );

    let r = php.eval(
        "speedyspec://test/self-replacing",
        "class SpeedySpec_Lazy extends Translations {
             public function translate($singular, $context = null) {
                 $GLOBALS['l10n']['lazy'] = new SpeedySpec_Lazy();
                 $padding = str_repeat('x', 64);
                 return 'L' . $singular;
             }
         }
         $GLOBALS['l10n']['lazy'] = new SpeedySpec_Lazy();
         $out = array();
         for ($i = 0; $i < 200; $i++) { $out[] = __('w' . $i, 'lazy'); }
         return json_encode(array($out[0], $out[199]));",
    );
    check(
        "a_translations_object_may_replace_itself",
        text(&r) == r#"["Lw0","Lw199"]"#,
        &r,
    );

    let r = php.eval(
        "speedyspec://test/reentry",
        &format!(
            "load_textdomain('re', {:?}, 'de_DE'); return json_encode(array(__('a', 're'), $GLOBALS['speedyspec_reentry']));",
            Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/reentrant.l10n.php").display().to_string()
        ),
    );
    check(
        "an_included_translation_file_may_translate",
        text(&r) == r#"["b","dyado"]"#,
        &r,
    );

    let r = php.eval(
        "speedyspec://test/wp-locale",
        &format!(
            "load_textdomain('default', {:?}, 'de_DE');
             $served = SpeedySpec\\WpI18n\\Native\\locale_strings(true);
             $cb = function ($t) {{ return $t; }};
             add_filter('gettext', $cb);
             $hooked = SpeedySpec\\WpI18n\\Native\\locale_strings(true);
             $l = new WP_Locale();
             remove_filter('gettext', $cb);
             unload_textdomain('default');
             $plugin = new class extends WP_Locale {{ public $extra; public function init() {{ parent::init(); $this->extra = 'x'; }} }};
             return json_encode(array((new ReflectionClass('WP_Locale'))->getFileName(), count($served), $served[0], $served[64],
                 $hooked, $l->weekday[0], $plugin->extra, $plugin->month['01']), JSON_UNESCAPED_SLASHES);",
            root.join("crates/speedyspec-wp-i18n-files/tests/data/rtl.mo").display().to_string()
        ),
    );
    check(
        "wp_locale_is_native",
        text(&r)
            == r#"["speedyspec://wp-i18n",65,"\u05d9\u05d5\u05dd \u05e8\u05d0\u05e9\u05d5\u05df","rtl",null,"\u05d9\u05d5\u05dd \u05e8\u05d0\u05e9\u05d5\u05df","x","January"]"#,
        &r,
    );

    let r = php.eval(
        "speedyspec://test/switcher",
        "global $wp_locale_switcher;
         $saved = $wp_locale_switcher;
         $wp_locale_switcher = new WP_Locale_Switcher();
         $wp_locale_switcher->init();
         $file = (new ReflectionClass('WP_Locale_Switcher'))->getFileName();
         $once = function () use (&$once) { remove_action('change_locale', $once, 5); switch_to_locale('de_DE'); };
         add_action('change_locale', $once, 5);
         $nested = array(switch_to_locale('es_ES'), $wp_locale_switcher->get_switched_locale(), restore_previous_locale(), restore_current_locale());
         $boom = function () { throw new DomainException('boom'); };
         add_action('change_locale', $boom);
         try { switch_to_locale('es_ES'); $thrown = 'none'; } catch (DomainException $e) { $thrown = get_class($e) . ':' . $e->getMessage(); }
         remove_action('change_locale', $boom);
         $after = array(is_locale_switched(), restore_current_locale(), is_locale_switched());
         remove_filter('locale', array($wp_locale_switcher, 'filter_locale'));
         remove_filter('determine_locale', array($wp_locale_switcher, 'filter_locale'));
         $wp_locale_switcher = $saved;
         unload_textdomain('default', true);
         return json_encode(array($file, $nested, $thrown, $after), JSON_UNESCAPED_SLASHES);",
    );
    check(
        "switcher_is_native",
        text(&r)
            == r#"["speedyspec://wp-i18n",[true,"de_DE","es_ES","en_US"],"DomainException:boom",[true,"en_US",false]]"#,
        &r,
    );

    let r = php.eval(
        "speedyspec://test/script",
        "$f = sys_get_temp_dir() . '/speedyspec-script-' . getmypid() . '.json';
         file_put_contents($f, '{\"v\":1}');
         $first = load_script_translations($f, 'h', 'default');
         file_put_contents($f, '{\"v\":22}');
         $second = load_script_translations($f, 'h', 'default');
         unlink($f);
         return json_encode(array((new ReflectionFunction('load_script_translations'))->isInternal(),
             (new ReflectionFunction('_load_script_textdomain_from_src'))->isInternal(), $first, $second));",
    );
    check(
        "script_functions_are_native",
        text(&r) == r#"[true,true,"{\"v\":1}","{\"v\":22}"]"#,
        &r,
    );

    // The text domain directories bound by the area answer `$wp_textdomain_registry->get()`.
    php.eval(
        "speedyspec://test/registry",
        "$GLOBALS['wp_textdomain_registry']->set_custom_path('speedyspec-acme', '/nonexistent/speedyspec-acme/languages'); return true;",
    )
    .expect("a custom path is set");
    let directories = container
        .make_port::<dyn TextDomainDirectories>(TEXT_DOMAIN_DIRECTORIES)
        .expect("the text domain directories are bound");
    let found = (
        directories.directory("speedyspec-acme", "de_DE").ok(),
        directories.directory("speedyspec-nobody", "de_DE").ok(),
    );
    check(
        "text_domain_directories_answer_the_registry",
        found
            == (
                Some(Some("/nonexistent/speedyspec-acme/languages/".to_owned())),
                Some(None),
            ),
        &found,
    );

    registry_cases(&php, &container);
    loading_cases(&php);
    lang_dir_port_case(&php, &container);

    let r = php.eval(
        "speedyspec://test/schema",
        "$o = new stdClass();
         $seen = array();
         $cb = function ($t, $text, $context, $domain) use (&$seen) { $seen[] = \"$text|$context|$domain\"; return strtoupper($t); };
         add_filter('gettext_with_context', $cb, 10, 4);
         $out = translate_settings_using_i18n_schema(
             (object) array('title' => 'block title', 'keywords' => array('kw'), '*' => 'star'),
             array('title' => 'Notice', 'keywords' => array('a', 'b'), 'other' => $o, 7 => 'seven'),
             'dom'
         );
         remove_filter('gettext_with_context', $cb, 10);
         return json_encode(array((new ReflectionFunction('translate_settings_using_i18n_schema'))->isInternal(),
             $out['title'], $out['keywords'], $out['other'] === $o, $out[7], $seen));",
    );
    check(
        "schema_translation_is_native",
        text(&r)
            == r#"[true,"NOTICE",["A","B"],true,"SEVEN",["Notice|block title|dom","a|kw|dom","b|kw|dom","seven|star|dom"]]"#,
        &r,
    );

    let r = php.eval(
        "speedyspec://test/schema-throws",
        "$cb = function () { throw new LengthException('no'); };
         add_filter('gettext_with_context', $cb);
         try { translate_settings_using_i18n_schema((object) array('a' => 'ctx'), array('a' => 'x'), 'dom'); $out = 'none'; }
         catch (LengthException $e) { $out = get_class($e) . ':' . $e->getMessage(); }
         remove_filter('gettext_with_context', $cb);
         return $out;",
    );
    check(
        "schema_translation_rethrows",
        text(&r) == "LengthException:no",
        &r,
    );

    let r = php.eval(
        "speedyspec://test/schema-references",
        "$x = 'a'; $y = 'p';
         $r = translate_settings_using_i18n_schema((object) array('zz' => 'c', 'l' => array('c')), array('k' => &$x, 'l' => array(&$y)), 'd');
         $r['k'] = 'b'; $r['l'][0] = 'q';
         return $x . $y;",
    );
    check("schema_translation_copies_references", text(&r) == "ap", &r);

    let r = php.eval(
        "speedyspec://test/plural-forms",
        "$p = new Plural_Forms('n%10==1 && n%100!=11 ? 0 : n%10>=2 && n%10<=4 && (n%100<10 || n%100>=20) ? 1 : 2');
         try { new Plural_Forms('n # 2'); $thrown = 'none'; } catch (Exception $e) { $thrown = get_class($e) . ':' . $e->getMessage(); }
         $tampered = new class('n') extends Plural_Forms { public function parse($str) { $this->tokens = array(array('var'), array('value', 1), array('op', '^')); } };
         try { $tampered->get(3); $odd = 'none'; } catch (Exception $e) { $odd = $e->getMessage(); }
         return json_encode(array((new ReflectionClass('Plural_Forms'))->getFileName(), $p->get(22), $p->get('22'), $thrown, $odd), JSON_UNESCAPED_SLASHES);",
    );
    check(
        "plural_forms_is_native",
        text(&r)
            == r##"["speedyspec://wp-i18n",1,1,"Exception:Unknown symbol \"#\"","Unknown operator \"^\""]"##,
        &r,
    );

    let r = php.eval(
        "speedyspec://test/file-export",
        &format!(
            "$before = SpeedySpec\\WpI18n\\Native\\export_stats();
             $mo = WP_Translation_File::transform({f:?}, 'mo');
             $php = WP_Translation_File::transform({f:?}, 'php');
             return json_encode(array(md5($mo), $php, SpeedySpec\\WpI18n\\Native\\export_stats() - $before));",
            f = root.join("tests/php/data/l10n/simple.mo").display().to_string()
        ),
    );
    check(
        "translation_file_export_is_native",
        text(&r).ends_with(",2]") && text(&r).contains("'messages'=>"),
        &r,
    );

    let r = php.eval(
        "speedyspec://test/mo",
        &format!(
            "$before = SpeedySpec\\WpI18n\\Native\\pomo_stats();
             $mo = new MO(); $ok = $mo->import_from_file({f:?}); $bytes = $mo->export();
             $sub = new class extends MO {{ public $seen = 0; public function &make_entry($o, $t) {{ ++$this->seen; $e = &parent::make_entry($o, $t); return $e; }} }};
             $sub->import_from_file({f:?});
             $missing = @(new MO())->import_from_file('/nonexistent.mo');
             return json_encode(array($ok, count($mo->entries), strlen($bytes), $sub->seen, $missing, SpeedySpec\\WpI18n\\Native\\pomo_stats() - $before));",
            f = root.join("tests/php/data/pomo/simple.mo").display().to_string()
        ),
    );
    check("mo_is_native", text(&r) == "[true,2,202,2,false,3]", &r);

    let r = php.eval(
        "speedyspec://test/po",
        &format!(
            "$before = SpeedySpec\\WpI18n\\Native\\pomo_stats();
             $po = new PO(); $ok = $po->import_from_file({f:?});
             $after_native = SpeedySpec\\WpI18n\\Native\\pomo_stats() - $before;
             $sub = new class extends PO {{ public $reads = 0; public function read_entry($f, $lineno = 0) {{ ++$this->reads; return parent::read_entry($f, $lineno); }} }};
             $sub->import_from_file({f:?});
             return json_encode(array($ok, count($po->entries), $after_native, $sub->reads, SpeedySpec\\WpI18n\\Native\\pomo_stats() - $before,
                 PO::poify(\"a\\tb\\\"c\"), (new ReflectionMethod('PO', 'poify'))->getFileName() !== false));",
            f = root.join("tests/php/data/pomo/simple.po").display().to_string()
        ),
    );
    check("po_is_native", text(&r).starts_with("[true,6,1,8,1,"), &r);

    let r = php.eval(
        "speedyspec://test/create-as",
        &format!(
            "unload_textdomain('fast'); load_textdomain('fast', {mo:?}, 'de_DE');
             $f = tempnam(sys_get_temp_dir(), 'wpunit'); copy({src:?}, $f);
             $GLOBALS['speedyspec_includes'] = 0;
             file_put_contents($f, str_replace('<?php', '<?php ++$GLOBALS[\"speedyspec_includes\"];', file_get_contents($f)));
             $file = WP_Translation_File::create($f, 'php');
             $t = $file->translate('a');
             unlink($f);
             return json_encode(array($t, $GLOBALS['speedyspec_includes'], $GLOBALS['speedyspec_reentry']));",
            src = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/reentrant.l10n.php").display().to_string(),
            mo = root.join("crates/speedyspec-wp-i18n-files/tests/data/simple.mo").display().to_string()
        ),
    );
    check(
        "a_file_read_as_another_type_is_read_once",
        text(&r) == r#"["b",1,"dyado"]"#,
        &r,
    );

    let r = php.eval(
        "speedyspec://test/replay",
        &format!(
            "$r = require {:?}; return json_encode($r);",
            root.join("compat/i18n/replay.php").display().to_string()
        ),
    );
    let report: serde_json::Value =
        serde_json::from_str(&text(&r)).unwrap_or(serde_json::Value::Null);
    check(
        "recorded_calls_replay",
        report["calls"].as_i64().unwrap_or(0) > 1000
            && report["mismatches"]
                .as_array()
                .is_some_and(|m| m.is_empty()),
        &report,
    );
}

/// `WP_Textdomain_Registry`: WordPress's class, every method native, the object's arrays the state.
fn registry_cases(php: &Php, container: &Rc<Container>) {
    let r = php.eval(
        "speedyspec://test/registry-class",
        "$c = new ReflectionClass('WP_Textdomain_Registry');
         $props = array();
         foreach (array('all', 'current', 'custom_paths', 'cached_mo_files', 'domains_with_translations') as $p) {
             $props[] = $c->getProperty($p)->isProtected() && array() === $c->getProperty($p)->getDefaultValue();
         }
         $private = array($c->getMethod('get_paths_for_domain')->isPrivate(), $c->getMethod('get_path_from_lang_dir')->isPrivate());
         $r = new WP_Textdomain_Registry();
         $r->init();
         return json_encode(array($c->getFileName(), count($c->getAttributes('AllowDynamicProperties')), $props, $private,
             has_action('upgrader_process_complete', array($r, 'invalidate_mo_files_cache'))));",
    );
    check(
        "registry_is_wordpress_class_over_natives",
        text(&r)
            == r#"["speedyspec:\/\/wp-i18n\/registry",1,[true,true,true,true,true],[true,true],10]"#,
        &r,
    );

    let r = php.eval(
        "speedyspec://test/registry-state",
        "$r = new WP_Textdomain_Registry();
         $fresh = $r->has('d');
         $r->set('d', 'de_DE', '/x//');
         $r->set('e', 'de_DE', false);
         $r->set('f', 'de_DE', '0');
         $read = function ($p) { return $this->$p; };
         $all = Closure::bind($read, $r, WP_Textdomain_Registry::class);
         $early = array($fresh, $r->get('d', 'de_DE'), $r->get('e', 'de_DE'), $r->has('e'), $r->has('f'));
         $before = array($all('all'), $all('current'));
         $r->set_custom_path('e', '/custom/e//');
         return json_encode(array_merge($early, array($before, $all('all'), $all('current'), $all('custom_paths'))), JSON_UNESCAPED_SLASHES);",
    );
    check(
        "registry_keeps_wordpress_arrays",
        text(&r)
            == concat!(
                r#"[true,"/x/",false,true,true,[{"d":{"de_DE":"/x/"},"e":{"de_DE":false},"f":{"de_DE":false}},"#,
                r#"{"d":"/x/","e":false,"f":false}],{"d":{"de_DE":"/x/"},"e":[],"f":{"de_DE":false}},"#,
                r#"{"d":"/x/","f":false},{"e":"/custom/e"}]"#
            ),
        &r,
    );

    // get() finds the directory through get_language_files_from_path() by dispatch, so a subclass's listing is what
    // it reads, records the answer with set(), and filters it with lang_dir_for_domain.
    let r = php.eval(
        "speedyspec://test/registry-get",
        "$r = new class extends WP_Textdomain_Registry {
             public $listed = array();
             public $sets = array();
             public function get_language_files_from_path($path) {
                 $this->listed[] = $path;
                 return '/custom/acme' === $path ? array(7, '/custom/acme/acme-de_DE.l10n.php') : array();
             }
             public function set($domain, $locale, $path) { $this->sets[] = array($domain, $locale, $path); parent::set($domain, $locale, $path); }
         };
         $r->set_custom_path('acme', '/custom/acme/');
         $seen = array();
         $cb = function ($path, $domain, $locale) use (&$seen) { $seen[] = array($path, $domain, $locale); return $path; };
         add_filter('lang_dir_for_domain', $cb, 10, 3);
         $out = array($r->get('acme', 'de_DE'), $r->get('acme', 'de_DE'), $r->get('none', 'de_DE'));
         remove_filter('lang_dir_for_domain', $cb, 10);
         $lang = WP_LANG_DIR;
         $listed = array_map(function ($p) use ($lang) { return str_replace($lang, 'LANG', $p); }, $r->listed);
         return json_encode(array($out, $listed, $r->sets, $seen), JSON_UNESCAPED_SLASHES);",
    );
    check(
        "registry_get_resolves_by_dispatch",
        text(&r)
            == concat!(
                r#"[["/custom/acme/","/custom/acme/",false],"#,
                r#"["LANG/plugins","LANG/themes","/custom/acme","LANG/plugins","LANG/themes"],"#,
                r#"[["acme","de_DE","/custom/acme/"],["none","de_DE",false]],"#,
                r#"[["/custom/acme/","acme","de_DE"],["/custom/acme/","acme","de_DE"],[false,"none","de_DE"]]]"#
            ),
        &r,
    );

    let r = php.eval(
        "speedyspec://test/registry-files",
        "$dir = sys_get_temp_dir() . '/speedyspec-registry-' . getmypid();
         @mkdir($dir);
         foreach (array('b.mo', 'a.mo', 'a.l10n.php', 'x.po') as $f) { touch(\"$dir/$f\"); }
         $r = new WP_Textdomain_Registry();
         $key = md5(\"$dir/\");
         wp_cache_set($key, array('a', 2), 'translation_files');
         $reglobbed = $r->get_language_files_from_path(\"$dir//\");
         $cached = wp_cache_get($key, 'translation_files');
         wp_cache_set($key, array(5 => 'kept'), 'translation_files');
         $kept = $r->get_language_files_from_path($dir);
         $cb = function ($files, $path) { return array('short', $path); };
         add_filter('pre_get_language_files_from_path', $cb, 10, 2);
         $short = $r->get_language_files_from_path($dir);
         remove_filter('pre_get_language_files_from_path', $cb, 10);
         $none = $r->get_language_files_from_path($dir . '/missing');
         foreach (glob(\"$dir/*\") as $f) { unlink($f); }
         rmdir($dir);
         $strip = function ($l) use ($dir) { return is_array($l) ? str_replace($dir, 'DIR', $l) : $l; };
         return json_encode(array_map($strip, array($reglobbed, $cached, $kept, $short, $none)), JSON_UNESCAPED_SLASHES);",
    );
    check(
        "registry_lists_language_files",
        text(&r)
            == r#"[["DIR/a.mo","DIR/b.mo","DIR/a.l10n.php"],["DIR/a.mo","DIR/b.mo","DIR/a.l10n.php"],{"5":"kept"},["short","DIR/"],[]]"#,
        &r,
    );

    let r = php.eval(
        "speedyspec://test/registry-invalidate",
        "if (!function_exists('wp_list_pluck')) {
             function wp_list_pluck($list, $field) { $out = array(); foreach ((array) $list as $k => $v) { $out[$k] = is_object($v) ? $v->$field : $v[$field]; } return $out; }
         }
         $keys = array('plugins' => md5(WP_LANG_DIR . '/plugins/'), 'themes' => md5(WP_LANG_DIR . '/themes/'), 'core' => md5(WP_LANG_DIR . '/'));
         $fill = function () use ($keys) { foreach ($keys as $k) { wp_cache_set($k, array('x'), 'translation_files'); } };
         $left = function () use ($keys) { $out = array(); foreach ($keys as $n => $k) { if (false !== wp_cache_get($k, 'translation_files')) { $out[] = $n; } } return $out; };
         $r = new WP_Textdomain_Registry();
         $fill();
         $r->invalidate_mo_files_cache(null, array('type' => 'plugin', 'translations' => array(array('type' => 'plugin'))));
         $r->invalidate_mo_files_cache(null, array('type' => 'translation', 'translations' => array()));
         $untouched = $left();
         $r->invalidate_mo_files_cache(null, array('type' => 'translation', 'translations' => array(array('type' => 'plugin'), (object) array('type' => 'core'), array('type' => 'plugin'))));
         $partly = $left();
         $fill();
         $r->invalidate_mo_files_cache(null, array('type' => 'translation', 'translations' => array(array('type' => 'theme'))));
         $out = array($untouched, $partly, $left());
         foreach ($keys as $k) { wp_cache_delete($k, 'translation_files'); }
         return json_encode($out);",
    );
    check(
        "registry_invalidates_translation_caches",
        text(&r) == r#"[["plugins","themes","core"],["themes"],["plugins","core"]]"#,
        &r,
    );

    // Rust callers reach the object's methods by dispatch: a plugin's subclass answers.
    php.eval(
        "speedyspec://test/registry-subclass",
        "$GLOBALS['speedyspec_saved_registry'] = $GLOBALS['wp_textdomain_registry'];
         $GLOBALS['wp_textdomain_registry'] = new class extends WP_Textdomain_Registry {
             public function get($domain, $locale) { return \"/override/$domain/$locale/\"; }
             public function has($domain) { return 'yes' === $domain; }
             public function get_language_files_from_path($path) { return array(\"$path/one.mo\", 2); }
         };
         return true;",
    )
    .expect("a registry subclass is installed");
    let registry = container
        .make_port::<dyn TextDomainRegistry>(TEXT_DOMAIN_REGISTRY)
        .expect("the text domain registry is bound");
    let directories = container
        .make_port::<dyn TextDomainDirectories>(TEXT_DOMAIN_DIRECTORIES)
        .expect("the text domain directories are bound");
    let found = (
        registry.get("acme", "de_DE").ok(),
        directories.directory("acme", "fr_FR").ok(),
        registry.has("yes").ok(),
        registry.has("no").ok(),
        registry.language_files_from_path("/p").ok(),
    );
    check(
        "registry_port_dispatches_to_the_object",
        found
            == (
                Some(Some("/override/acme/de_DE/".to_owned())),
                Some(Some("/override/acme/fr_FR/".to_owned())),
                Some(true),
                Some(false),
                Some(vec!["/p/one.mo".to_owned()]),
            ),
        &found,
    );
    php.eval(
        "speedyspec://test/registry-restore",
        "$GLOBALS['wp_textdomain_registry'] = $GLOBALS['speedyspec_saved_registry']; return true;",
    )
    .expect("the registry is restored");
    let set = (
        registry.set("port", "de_DE", Some("/port//")).ok(),
        registry.get("port", "de_DE").ok(),
        registry.set_custom_path("port", "/c/").ok(),
        registry.set("gone", "de_DE", None).ok(),
        registry.get("gone", "de_DE").ok(),
    );
    check(
        "registry_port_sets_through_the_object",
        set == (
            Some(()),
            Some(Some("/port/".to_owned())),
            Some(()),
            Some(()),
            Some(None),
        ),
        &set,
    );

    php.eval(
        "speedyspec://test/registry-has-truthiness",
        "class SpeedySpec_Falsy_Has extends WP_Textdomain_Registry {
             public function has($domain) { return array('zero' => 0.0, 'nul' => \"0\", 'empty' => '', 'yes' => 0.5)[$domain]; }
         }
         $GLOBALS['wp_textdomain_registry'] = new SpeedySpec_Falsy_Has();",
    )
    .expect("a registry subclass is installed");
    let truth: Vec<Option<bool>> = ["zero", "nul", "empty", "yes"]
        .iter()
        .map(|d| registry.has(d).ok())
        .collect();
    check(
        "registry_port_has_uses_php_truthiness",
        truth == [Some(false), Some(false), Some(false), Some(true)],
        &truth,
    );
}

/// The text domain loading functions (Task 5's review focus: the shared NOOP reference, unloaded domains, and
/// non-string domains).
fn loading_cases(php: &Php) {
    let data = Path::new(env!("CARGO_MANIFEST_DIR")).join("../speedyspec-wp-i18n-files/tests/data");
    let simple = data.join("simple.mo").display().to_string();
    let eval = |name: &str, code: &str| {
        php.eval(
            &format!("speedyspec://test/{name}"),
            &format!(
                "$GLOBALS['wp_textdomain_registry'] = new WP_Textdomain_Registry(); {}",
                code.replace("SIMPLE_MO", &format!("{simple:?}"))
            ),
        )
    };

    let r = eval(
        "loading-native",
        "$names = array('load_textdomain', 'unload_textdomain', 'load_default_textdomain', 'load_plugin_textdomain',
             'load_muplugin_textdomain', 'load_theme_textdomain', 'load_child_theme_textdomain',
             '_load_textdomain_just_in_time', 'get_translations_for_domain', 'is_textdomain_loaded', 'has_translation',
             'get_available_languages', 'wp_get_installed_translations', 'wp_get_pomo_file_data',
             'wp_get_l10n_php_file_data');
         $php = array();
         foreach ($names as $name) { if (!(new ReflectionFunction($name))->isInternal()) { $php[] = $name; } }
         return json_encode($php);",
    );
    check("loading_functions_are_native", text(&r) == "[]", &r);

    // Each native declares RC2's parameters: the same names, the same optional ones and the same defaults as a
    // userland twin with WordPress's signature, so PHP places named arguments as it does for WordPress's functions.
    let r = eval(
        "loading-signatures",
        "function speedyspec_twin_load_textdomain($domain, $mofile, $locale = null) {}
         function speedyspec_twin_unload_textdomain($domain, $reloadable = false) {}
         function speedyspec_twin_load_default_textdomain($locale = null) {}
         function speedyspec_twin_load_plugin_textdomain($domain, $deprecated = false, $plugin_rel_path = false) {}
         function speedyspec_twin_load_muplugin_textdomain($domain, $mu_plugin_rel_path = '') {}
         function speedyspec_twin_load_theme_textdomain($domain, $path = false) {}
         function speedyspec_twin_load_child_theme_textdomain($domain, $path = false) {}
         function speedyspec_twin__load_textdomain_just_in_time($domain) {}
         function speedyspec_twin_get_translations_for_domain($domain) {}
         function speedyspec_twin_is_textdomain_loaded($domain) {}
         function speedyspec_twin_has_translation($singular, $textdomain = 'default', $locale = null) {}
         function speedyspec_twin_get_available_languages($dir = null) {}
         function speedyspec_twin_wp_get_installed_translations($type) {}
         function speedyspec_twin_wp_get_pomo_file_data($po_file) {}
         function speedyspec_twin_wp_get_l10n_php_file_data($php_file) {}
         function speedyspec_twin_load_script_translations($file, $handle, $domain) {}
         function speedyspec_twin__load_script_textdomain_from_src($handle, $src, $domain, $path, $is_module) {}
         $shape = function ($name) {
             $out = array();
             foreach ((new ReflectionFunction($name))->getParameters() as $p) {
                 $out[] = array($p->getName(), $p->isOptional(),
                     $p->isDefaultValueAvailable() ? var_export($p->getDefaultValue(), true) : null);
             }
             return $out;
         };
         $differ = array();
         $compared = 0;
         foreach (get_defined_functions()['user'] as $twin) {
             if (!str_starts_with($twin, 'speedyspec_twin_')) { continue; }
             $name = substr($twin, strlen('speedyspec_twin_'));
             $compared++;
             if ($shape($name) !== $shape($twin)) { $differ[] = $name; }
         }
         return json_encode(array($compared, $differ));",
    );
    check(
        "loading_natives_declare_wordpress_signatures",
        text(&r) == "[17,[]]",
        &r,
    );

    let r = eval(
        "loading-named-arguments",
        "unset($GLOBALS['l10n']['named']);
         $set = load_plugin_textdomain('named', plugin_rel_path: '/lang/');
         $paths = (new ReflectionProperty('WP_Textdomain_Registry', 'custom_paths'))
             ->getValue($GLOBALS['wp_textdomain_registry']);
         return json_encode(array($set, $paths['named'] === WP_PLUGIN_DIR . '/lang',
             unload_textdomain(domain: 'named', reloadable: true), is_textdomain_loaded(domain: 'named'),
             has_translation(singular: 'x', locale: 'de_DE'), get_available_languages(dir: '/nowhere')));",
    );
    check(
        "loading_natives_take_named_arguments",
        text(&r) == "[true,true,false,false,false,[]]",
        &r,
    );

    // The cases get_translations_for_domain() and is_textdomain_loaded() serve without converting, and the ones they
    // hand to the full natives: a numeric domain (PHP's integer key), entries that aren't translations, a subclass of
    // NOOP_Translations, $l10n that isn't an array, and an offset PHP refuses.
    let r = eval(
        "loading-fast-paths",
        "class SpeedySpec_Noop_Child extends NOOP_Translations {}
         $saved = $GLOBALS['l10n'];
         $GLOBALS['l10n']['fast-text'] = 'plain';
         $GLOBALS['l10n']['fast-null'] = null;
         $GLOBALS['l10n']['fast-child'] = new SpeedySpec_Noop_Child();
         $GLOBALS['l10n']['fast-object'] = new stdClass();
         $GLOBALS['l10n'][42] = new stdClass();
         $out = array(
             get_translations_for_domain('fast-text'), is_textdomain_loaded('fast-text'),
             is_textdomain_loaded('fast-null'), get_class(get_translations_for_domain('fast-null')),
             is_textdomain_loaded('fast-child'), is_textdomain_loaded('fast-object'),
             is_textdomain_loaded('42'), get_class(get_translations_for_domain('42')),
             is_textdomain_loaded('fast-missing'),
         );
         try { get_translations_for_domain(array()); $out[] = 'no error'; }
         catch (TypeError $e) { $out[] = get_class($e) . ': ' . $e->getMessage(); }
         try { is_textdomain_loaded(new stdClass()); $out[] = 'no error'; }
         catch (TypeError $e) { $out[] = get_class($e) . ': ' . $e->getMessage(); }
         $GLOBALS['l10n'] = 'not an array';
         $out[] = is_textdomain_loaded('fast-text');
         $GLOBALS['l10n'] = $saved;
         return json_encode($out);",
    );
    check(
        "loading_fast_paths_answer_as_wordpress",
        text(&r)
            == r#"["plain",true,false,"NOOP_Translations",false,true,true,"stdClass",false,"TypeError: Cannot access offset of type array in isset or empty","TypeError: Cannot access offset of type stdClass in isset or empty",false]"#,
        &r,
    );

    let r = eval(
        "loading-noop-shared",
        "unset($GLOBALS['l10n']['none'], $GLOBALS['l10n']['other']);
         $a = get_translations_for_domain('none');
         $b = get_translations_for_domain('none');
         $c = get_translations_for_domain('other');
         $l10n = $GLOBALS['l10n'];
         $refs = array(ReflectionReference::fromArrayElement($GLOBALS['l10n'], 'none'),
             ReflectionReference::fromArrayElement($GLOBALS['l10n'], 'other'));
         $same = $a instanceof NOOP_Translations && $a === $b && $a === $c
             && $GLOBALS['l10n']['none'] === $GLOBALS['l10n']['other']
             && null !== $refs[0] && null !== $refs[1] && $refs[0]->getId() === $refs[1]->getId();
         $loaded = load_textdomain('none', SIMPLE_MO, 'de_DE');
         return json_encode(array($same, $loaded, get_class($GLOBALS['l10n']['none']),
             get_class($GLOBALS['l10n']['other']), is_textdomain_loaded('none'), is_textdomain_loaded('other'),
             null === ReflectionReference::fromArrayElement($GLOBALS['l10n'], 'none')));",
    );
    check(
        "noop_translations_are_one_reference_and_loading_replaces_one_domain",
        text(&r) == r#"[true,true,"WP_Translations","NOOP_Translations",true,false,true]"#,
        &r,
    );

    let r = eval(
        "loading-noop-nulled",
        "unset($GLOBALS['l10n']['nulled-a'], $GLOBALS['l10n']['nulled-b']);
         get_translations_for_domain('nulled-a');
         $GLOBALS['l10n']['nulled-a'] = null;
         $b = get_translations_for_domain('nulled-b');
         return json_encode(array(get_class($b), __('x', 'nulled-b'),
             $GLOBALS['l10n']['nulled-a'] instanceof NOOP_Translations));",
    );
    check(
        "a_nulled_noop_entry_makes_a_new_noop_as_wordpress",
        text(&r) == r#"["NOOP_Translations","x",true]"#,
        &r,
    );

    let r = eval(
        "loading-unloaded",
        "function speedyspec_test_locale_de() { return 'de_DE'; }
         add_filter('pre_determine_locale', 'speedyspec_test_locale_de');
         $first = _load_textdomain_just_in_time('internationalized-plugin');
         $unloaded = unload_textdomain('internationalized-plugin');
         $marked = isset($GLOBALS['l10n_unloaded']['internationalized-plugin']);
         $again = _load_textdomain_just_in_time('internationalized-plugin');
         $entry = get_class(get_translations_for_domain('internationalized-plugin'));
         remove_filter('pre_determine_locale', 'speedyspec_test_locale_de');
         return json_encode(array($first, $unloaded, $marked, $again, $entry));",
    );
    check(
        "a_domain_unloaded_for_good_is_not_loaded_just_in_time",
        text(&r) == r#"[true,true,true,false,"NOOP_Translations"]"#,
        &r,
    );

    let r = eval(
        "loading-pre-clears",
        "function speedyspec_test_true() { return true; }
         $GLOBALS['l10n_unloaded']['pre'] = true;
         $GLOBALS['l10n_unloaded']['over'] = true;
         add_filter('pre_load_textdomain', 'speedyspec_test_true');
         $pre = load_textdomain('pre', '/nowhere.mo');
         remove_filter('pre_load_textdomain', 'speedyspec_test_true');
         add_filter('override_load_textdomain', 'speedyspec_test_true');
         $over = load_textdomain('over', '/nowhere.mo');
         remove_filter('override_load_textdomain', 'speedyspec_test_true');
         return json_encode(array($pre, $over, isset($GLOBALS['l10n_unloaded']['pre']),
             isset($GLOBALS['l10n_unloaded']['over'])));",
    );
    check(
        "pre_load_textdomain_true_clears_unloaded",
        text(&r) == "[true,true,false,false]",
        &r,
    );

    let r = eval(
        "loading-non-string",
        "$GLOBALS['speedyspec_hooked'] = array();
         function speedyspec_test_record($value) { $GLOBALS['speedyspec_hooked'][] = current_filter(); return $value; }
         $hooks = array('pre_load_textdomain', 'override_load_textdomain', 'load_textdomain', 'load_textdomain_mofile');
         foreach ($hooks as $hook) { add_filter($hook, 'speedyspec_test_record'); }
         $GLOBALS['l10n_unloaded'] = null;
         $results = array(load_textdomain(5, 'x.mo'), load_textdomain(null, 'x.mo'), load_textdomain(array(), 'x.mo'),
             load_plugin_textdomain(5), load_muplugin_textdomain(null), load_theme_textdomain(array()));
         $cast = $GLOBALS['l10n_unloaded'];
         $none = $GLOBALS['speedyspec_hooked'];
         load_textdomain('recorded', '/nowhere.mo', 'de_DE');
         foreach ($hooks as $hook) { remove_filter($hook, 'speedyspec_test_record'); }
         return json_encode(array($results, $cast, $none, $GLOBALS['speedyspec_hooked']));",
    );
    check(
        "a_non_string_domain_returns_false_before_any_hook",
        text(&r)
            == r#"[[false,false,false,false,false,false],[],[],["pre_load_textdomain","override_load_textdomain","load_textdomain","load_textdomain_mofile"]]"#,
        &r,
    );

    let r = eval(
        "loading-order",
        "$GLOBALS['speedyspec_seen'] = array();
         function speedyspec_test_seen(...$args) { $GLOBALS['speedyspec_seen'][] = array(current_filter(), $args); return $args[0] ?? null; }
         $hooks = array('pre_load_textdomain' => 4, 'override_load_textdomain' => 4, 'load_textdomain' => 2,
             'load_textdomain_mofile' => 2, 'translation_file_format' => 2, 'load_translation_file' => 3);
         foreach ($hooks as $hook => $n) { add_filter($hook, 'speedyspec_test_seen', 10, $n); }
         $loaded = load_textdomain('order', SIMPLE_MO, 'de_DE');
         foreach ($hooks as $hook => $n) { remove_filter($hook, 'speedyspec_test_seen', 10); }
         $GLOBALS['speedyspec_seen'][] = $loaded;
         $GLOBALS['speedyspec_seen'][] = has_translation('baba', 'order', 'de_DE');
         try { has_translation(array()); } catch (TypeError $e) { $GLOBALS['speedyspec_seen'][] = 'TypeError'; }
         return json_encode($GLOBALS['speedyspec_seen'], JSON_UNESCAPED_SLASHES);",
    );
    let php_candidate = simple.replace(".mo", ".l10n.php");
    let expected = serde_json::json!([
        ["pre_load_textdomain", [null, "order", simple, "de_DE"]],
        [
            "override_load_textdomain",
            [false, "order", simple, "de_DE"]
        ],
        ["load_textdomain", ["order", simple]],
        ["load_textdomain_mofile", [simple, "order"]],
        ["translation_file_format", ["php", "order"]],
        ["load_translation_file", [php_candidate, "order", "de_DE"]],
        ["load_translation_file", [simple, "order", "de_DE"]],
        true,
        true,
        "TypeError"
    ]);
    check(
        "load_textdomain_fires_wordpress_hooks_in_order",
        serde_json::from_str::<serde_json::Value>(&text(&r)).ok() == Some(expected),
        &r,
    );

    let r = eval(
        "loading-unload",
        "function speedyspec_test_override_unload() { return true; }
         load_textdomain('reload', SIMPLE_MO, 'de_DE');
         $reloadable = unload_textdomain('reload', true);
         $kept = isset($GLOBALS['l10n_unloaded']['reload']);
         get_translations_for_domain('noop-only');
         $noop = unload_textdomain('noop-only');
         add_filter('override_unload_textdomain', 'speedyspec_test_override_unload');
         $over = unload_textdomain('override-me');
         remove_filter('override_unload_textdomain', 'speedyspec_test_override_unload');
         return json_encode(array($reloadable, $kept, $noop, isset($GLOBALS['l10n']['noop-only']), $over,
             isset($GLOBALS['l10n_unloaded']['override-me'])));",
    );
    check(
        "unload_textdomain_follows_wordpress",
        text(&r) == "[true,false,false,false,true,true]",
        &r,
    );

    let r = eval(
        "loading-too-early",
        "$GLOBALS['speedyspec_wrong'] = array();
         load_plugin_textdomain('internationalized-plugin');
         $GLOBALS['wp_textdomain_registry']->set('early', 'en_US', WP_LANG_DIR . '/plugins/');
         unset($GLOBALS['l10n']['early']);
         _load_textdomain_just_in_time('early');
         return json_encode($GLOBALS['speedyspec_wrong']);",
    );
    check(
        "just_in_time_before_after_setup_theme_is_doing_it_wrong",
        text(&r) == r#"["_load_textdomain_just_in_time"]"#,
        &r,
    );

    let scope = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/data/scope.l10n.php")
        .display()
        .to_string();
    let r = eval(
        "loading-l10n-php-scope",
        &format!(
            "class SpeedySpec_Scope_Caller {{
                 public function run($file) {{
                     $data = 'outer';
                     $headers = wp_get_l10n_php_file_data($file);
                     return array($data, $headers['Project-Id-Version'], $GLOBALS['speedyspec_scope_seen']);
                 }}
             }}
             return json_encode((new SpeedySpec_Scope_Caller())->run({scope:?}));"
        ),
    );
    check(
        "l10n_php_file_data_includes_in_its_own_scope",
        text(&r) == r#"["outer","scope",[null,false]]"#,
        &r,
    );

    // WordPress RC2's bodies, under other names, to compare with.
    let r = eval(
        "loading-languages",
        "function speedyspec_rc2_get_available_languages( $dir = null ) {
             global $wp_textdomain_registry;
             $languages = array();
             $path       = $dir ?? WP_LANG_DIR;
             $lang_files = $wp_textdomain_registry->get_language_files_from_path( $path );
             if ( $lang_files ) {
                 foreach ( $lang_files as $lang_file ) {
                     $lang_file = basename( $lang_file, '.mo' );
                     $lang_file = basename( $lang_file, '.l10n.php' );
                     if ( ! str_starts_with( $lang_file, 'continents-cities' ) && ! str_starts_with( $lang_file, 'ms-' ) &&
                         ! str_starts_with( $lang_file, 'admin-' ) ) {
                         $languages[] = $lang_file;
                     }
                 }
             }
             return apply_filters( 'get_available_languages', array_unique( $languages ), $dir );
         }
         $file = WP_LANG_DIR . '/plugins/internationalized-plugin-2-de_DE.l10n.php';
         $data = wp_get_l10n_php_file_data($file);
         $expected = (array) include $file;
         return json_encode(array(
             get_available_languages() === speedyspec_rc2_get_available_languages(),
             get_available_languages(WP_LANG_DIR . '/plugins') === speedyspec_rc2_get_available_languages(WP_LANG_DIR . '/plugins'),
             array_keys($data), $data['Project-Id-Version'] === ($expected['project-id-version'] ?? ''),
             count(get_available_languages()) > 0));",
    );
    check(
        "available_languages_and_l10n_php_data_match_wordpress",
        text(&r)
            == r#"[true,true,["POT-Creation-Date","PO-Revision-Date","Project-Id-Version","X-Generator"],true,true]"#,
        &r,
    );

    // Reading a .l10n.php file keeps nothing once it returns: a closure declared in evaluated code per call would stay
    // until the request ends.
    let r = eval(
        "loading-l10n-php-memory",
        "$file = WP_LANG_DIR . '/plugins/internationalized-plugin-2-de_DE.l10n.php';
         wp_get_l10n_php_file_data($file);
         $before = memory_get_usage();
         for ($i = 0; $i < 1000; $i++) { wp_get_l10n_php_file_data($file); }
         return (string) (memory_get_usage() - $before);",
    );
    check(
        "l10n_php_file_data_keeps_no_memory",
        text(&r).parse::<i64>().is_ok_and(|grew| grew <= 0),
        &r,
    );
}

/// A `LoadContext` whose `WP_LANG_DIR` is another directory.
struct OtherLangDir(String);

impl speedyspec_wp_i18n_contracts::LoadContext for OtherLangDir {
    fn is_multisite(&self) -> Result<bool, speedyspec_wp_i18n_contracts::PortError> {
        Ok(false)
    }
    fn installing_network(&self) -> Result<bool, speedyspec_wp_i18n_contracts::PortError> {
        Ok(false)
    }
    fn admin_strings_wanted(&self) -> Result<bool, speedyspec_wp_i18n_contracts::PortError> {
        Ok(false)
    }
    fn is_network_admin(&self) -> Result<bool, speedyspec_wp_i18n_contracts::PortError> {
        Ok(false)
    }
    fn lang_dir(&self) -> Result<String, speedyspec_wp_i18n_contracts::PortError> {
        Ok(self.0.clone())
    }
}

/// `WP_LANG_DIR` is read through the `LoadContext` port, resolved on every call.
fn lang_dir_port_case(php: &Php, container: &Rc<Container>) {
    use speedyspec_wp_i18n_contracts::LoadContext;
    use speedyspec_wp_i18n_contracts::keys::LOAD_CONTEXT;
    let plugins = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/php/data/languages/plugins")
        .display()
        .to_string();
    let languages = "return json_encode(get_available_languages() === get_available_languages(WP_LANG_DIR . '/plugins'));";
    container.bind_port::<dyn LoadContext>(LOAD_CONTEXT, move |_, _| {
        Ok(Rc::new(OtherLangDir(plugins.clone())) as Rc<dyn LoadContext>)
    });
    let rebound = php.eval("speedyspec://test/lang-dir-port", languages);
    container.bind_port::<dyn LoadContext>(LOAD_CONTEXT, |_, _| {
        Ok(Rc::new(speedyspec_wp_i18n_php::PhpLoadContext) as Rc<dyn LoadContext>)
    });
    let restored = php.eval("speedyspec://test/lang-dir-port-restored", languages);
    check(
        "wp_lang_dir_is_read_through_the_load_context_port",
        text(&rebound) == "true" && text(&restored) == "false",
        (&rebound, &restored),
    );
}

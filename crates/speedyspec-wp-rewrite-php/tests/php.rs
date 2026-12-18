//! The rewrite API from PHP, over memory options. PHP boots once per process (`harness = false`).

use std::rc::Rc;

use speedyspec_container::Container;
use speedyspec_container_php::ContainerArea;
use speedyspec_cqrs::{QueryHandler, bind_query_handler};
use speedyspec_hooks_memory::MemoryHooks;
use speedyspec_php::{BootOptions, NativeArea, Php, PhpError};
use speedyspec_php_ext::{Value, twins_area};
use speedyspec_routing::Rule;
use speedyspec_wp_hooks_memory::MemoryHookStore;
use speedyspec_wp_hooks_php::WpHooksArea;
use speedyspec_wp_rewrite::memory::MemoryRewriteOptions;
use speedyspec_wp_rewrite::{
    NumericSlugResolution, ResolveNumericSlugConflicts, Rewrite, RewriteError, RewriteOptions, keys,
};
use speedyspec_wp_rewrite_php::{PhpRewriteOptions, RewriteArea};

fn check(name: &str, ok: bool, detail: impl std::fmt::Debug) {
    if ok {
        println!("ok: {name}");
    } else {
        eprintln!("FAIL: {name}: {detail:?}");
        std::process::exit(1);
    }
}

fn eval(php: &Php, code: &str) -> Result<Value, PhpError> {
    php.eval("case", code)
}

fn yes(php: &Php, name: &str, code: &str) {
    let r = eval(php, code);
    check(name, matches!(r, Ok(Value::Bool(true))), r);
}

/// The WordPress functions and the `$wp` object the rewrite API calls (WordPress itself is not loaded). Each lookup the
/// random rules make runs a filter, as WordPress's does (`locale`, `$wpdb`'s `query`), or a stand-in for one, so a
/// test can make it throw.
const WORDPRESS: &str = r#"
function home_url($path = '') {
    $url = 'https://example.test';
    if ($path && is_string($path)) { $url .= '/' . ltrim($path, '/'); }
    return apply_filters('home_url', $url, $path);
}
function site_url() { return 'https://example.test'; }
function is_multisite() { return false; }
function is_main_site() { return true; }
function get_post_types($args = array(), $output = 'names') {
    if (array() === $args && 'objects' === $output) {
        return array('post' => (object) array('query_var' => false), 'book' => (object) array('query_var' => 'book'));
    }
    if (empty($args['randomable'])) { return array(); }
    $book = (object) array('name' => 'book', 'has_archive' => 'books', 'rewrite' => array('slug' => 'book'));
    return apply_filters('stub_randomable_post_types', array('book' => 'objects' === $output ? $book : 'book'));
}
function is_post_type_hierarchical($type) { return false; }
#[AllowDynamicProperties]
final class WP_Post { public function __construct(array $fields) { foreach ($fields as $k => $v) { $this->$k = $v; } } }
$GLOBALS['stub_posts'] = array(
    array('ID' => 2, 'post_name' => 'about', 'post_type' => 'page', 'post_status' => 'publish', 'post_date' => '2015-01-01 00:00:00', 'post_content' => ''),
);
function get_page_by_path($path, $output = 'OBJECT', $post_type = 'page') {
    apply_filters('query', "SELECT ID FROM wp_posts WHERE post_name = '$path'");
    $GLOBALS['stub_calls'][] = array('get_page_by_path', $path, $post_type);
    foreach ($GLOBALS['stub_posts'] as $post) {
        if ($post['post_name'] === (string) $path && in_array($post['post_type'], array($post_type, 'attachment'), true)) {
            return new WP_Post($post);
        }
    }
    return null;
}
function get_taxonomies($args = array(), $output = 'names') {
    return apply_filters('stub_queryable_taxonomies', array('genre' => (object) array('name' => 'genre', 'rewrite' => array('slug' => 'genre'), 'object_type' => array('book'))));
}
define('OBJECT', 'OBJECT');
function wp_is_random_content_redirect_enabled() { return (bool) apply_filters('wp_enable_random_content_redirect', true); }
function get_locale() { return apply_filters('locale', 'de_DE'); }
function switch_to_locale($locale) { $GLOBALS['switched'][] = $locale; return true; }
function restore_previous_locale() { $GLOBALS['switched'][] = 'restored'; return 'en_US'; }
function _x($text, $context) { return 'random' === $text ? 'zufall' : $text; }
function get_post_status_object($status) {
    return (object) array('public' => true, 'protected' => false, 'private' => false, 'exclude_from_search' => false);
}
class Stub_Wpdb {
    public $posts = 'wp_posts';
    public function get_results($query) {
        $GLOBALS['queries'][] = apply_filters('query', $query);
        $rows = array();
        if (str_contains($query, "post_type = 'page'")) {
            $rows = array(array(1, 'parent', 0), array(2, 'child', 1), array(3, '5', 0));
        } elseif (preg_match("/post_type = 'attachment' AND post_parent = (\d+)/", $query, $m) && 1 === (int) $m[1]) {
            $rows = array(array(10, 'photo', 1));
        }
        return array_map(function ($r) { return (object) array('ID' => (string) $r[0], 'post_name' => $r[1], 'post_parent' => (string) $r[2]); }, $rows);
    }
    public function prepare($query, ...$args) { return vsprintf(str_replace('%d', '%d', $query), $args); }
}
$GLOBALS['wpdb'] = new Stub_Wpdb();
function get_page_hierarchy($pages) {
    $names = array();
    foreach ($pages as $page) { $names[(int) $page->ID] = $page->post_name; }
    return $names;
}
function get_page_uri($id) {
    $uris = array(1 => 'parent', 2 => 'parent/child', 3 => '5', 10 => 'parent/photo');
    return $uris[(int) $id];
}
class WP_Stub { public array $public_query_vars = array(); public function add_query_var($qv) { $this->public_query_vars[] = $qv; } }
$GLOBALS['wp'] = new WP_Stub();
function update_option($option, $value, $autoload = null) {
    apply_filters("pre_update_option_{$option}", $value, null, $option);
    return true;
}
$GLOBALS['wp_rewrite'] = new WP_Rewrite();
return true;
"#;

/// Memory options whose `update()` first runs PHP's `update_option()` through [`PhpRewriteOptions`], the adapter a
/// worker without a database uses, so a `pre_update_option_{$option}` filter runs (and may throw) as in WordPress.
struct FilteredUpdates {
    memory: Rc<MemoryRewriteOptions>,
}

impl RewriteOptions for FilteredUpdates {
    fn get(&self, name: &str) -> Result<Option<String>, RewriteError> {
        RewriteOptions::get(self.memory.as_ref(), name)
    }

    fn get_string(&self, name: &str) -> Result<Option<String>, RewriteError> {
        self.memory.get_string(name)
    }

    fn rules(&self) -> Result<Option<Vec<Rule>>, RewriteError> {
        RewriteOptions::rules(self.memory.as_ref())
    }

    fn set_rules(&self, rules: &[Rule]) -> Result<(), RewriteError> {
        self.memory.set_rules(rules)
    }

    fn delete_rules(&self) -> Result<(), RewriteError> {
        self.memory.delete_rules()
    }

    fn update(&self, name: &str, value: &str) -> Result<(), RewriteError> {
        PhpRewriteOptions.update(name, value)?;
        self.memory.update(name, value)
    }
}

/// WordPress 7.2-RC2's rule loop from `WP::parse_request`, verbatim but for reading `$rewrite`, the path and the file
/// as arguments, as a test oracle; then the cases compared with `speedyspec_rewrite_match()`.
const REFERENCE_LOOP: &str = r##"
function speedyspec_test_reference_match($rewrite, $requested_path, $requested_file) {
    global $wp_rewrite;
    $matched_rule = null;
    $request_match = $requested_path;
    if ( empty( $request_match ) ) {
        if ( isset( $rewrite['$'] ) ) {
            $matched_rule = '$';
            $query        = $rewrite['$'];
            $matches      = array( '' );
        }
    } else {
        foreach ( (array) $rewrite as $match => $query ) {
            if ( ! empty( $requested_file )
                && str_starts_with( $match, $requested_file )
                && $requested_file !== $requested_path
            ) {
                $request_match = $requested_file . '/' . $requested_path;
            }
            if ( preg_match( "#^$match#", $request_match, $matches )
                || preg_match( "#^$match#", urldecode( $request_match ), $matches )
            ) {
                if ( $wp_rewrite->use_verbose_page_rules
                    && preg_match( '/pagename=\$matches\[([0-9]+)\]/', $query, $varmatch )
                ) {
                    $page = get_page_by_path( $matches[ $varmatch[1] ] );
                    if ( ! $page ) {
                        continue;
                    }
                    $post_status_obj = get_post_status_object( $page->post_status );
                    if ( ! $post_status_obj->public && ! $post_status_obj->protected
                        && ! $post_status_obj->private && $post_status_obj->exclude_from_search
                    ) {
                        continue;
                    }
                }
                $matched_rule = $match;
                break;
            }
        }
    }
    if ( null === $matched_rule ) {
        return array('matched_rule' => null, 'matched_query' => null, 'perma_query_vars' => null);
    }
    $query = preg_replace( '!^.+\?!', '', $query );
    $query = addslashes( WP_MatchesMapRegex::apply( $query, $matches ) );
    parse_str( $query, $perma_query_vars );
    return array('matched_rule' => $matched_rule, 'matched_query' => $query, 'perma_query_vars' => $perma_query_vars);
}
$page = array(
    '(?|(.?.+?))(?:/([0-9]+))?/?$' => 'index.php?pagename=$matches[1]&page=$matches[2]',
    '([^/]+)(?:/([0-9]+))?/?$' => 'index.php?name=$matches[1]&page=$matches[2]',
);
$cases = array(
    array($page, 'about', 'about'),
    array($page, 'missing', 'missing'),
    array($page, 'about/2', 'about/2'),
    array($page, 'caf%C3%A9', 'caf%C3%A9'),
    array($page, 'a%20b', 'a%20b'),
    array($page, "it's", "it's"),
    array($page, '', ''),
    array($page, '0', '0'),
    array(array('(?|x)$' => 'index.php?x=1', '$' => 'index.php?home=1&m=$matches[1]'), '', ''),
    array(array('(?|x)$' => 'index.php?x=1', '(.*)' => 'index.php?all=$matches[1]'), '0', '0'),
    array(array('(?|(a)|(b))/?$' => 'index.php?p=$matches[1]&q=$matches[2]', '.*' => 'index.php?any=1'), 'b', 'b'),
    array(array('(?|(a)|(b))/?$' => 'index.php?p=$matches[1]', '(.+)' => 'index.php?any=$matches[1]'), 'c%2Fd', 'c%2Fd'),
    array(array('(?|z)$' => 'index.php?z=1', 'archive/(?|(.+))$' => 'index.php?a=$matches[1]', '(.+)' => 'index.php?r=$matches[1]'), '2024', 'archive'),
    array(array('(?|z)$' => 'index.php?z=1', '0/(?|(.+))$' => 'index.php?a=$matches[1]', '(.+)' => 'index.php?r=$matches[1]'), 'x', '0'),
    array(array('(?|(.+))$' => 'index.php?a[]=$matches[1]&a[]=2&b[c]=3&d.e=4&f g=5'), 'v', 'v'),
    array(array('(?|(.+))$' => 'index.php?q="$matches[1]"&r=\'x\''), 'v', 'v'),
    array(array('(?|(.+))$' => "index.php?a=1\nb?c=\$matches[1]"), 'v', 'v'),
    array(array("caf\xE9/?$" => 'index.php?latin=$matches[0]', '(.+)' => 'index.php?r=$matches[1]'), 'caf%E9', 'caf%E9'),
    array(array("caf\xE9/(.+)$" => 'index.php?v=$matches[1]', '(.+)' => 'index.php?r=$matches[1]'), 'caf%E9/%E9t%E9', 'caf%E9/%E9t%E9'),
    array(array("x\xFF" => 'index.php?x=1', "(?|(.+))" => 'index.php?r=$matches[1]'), '%FFz', '%FFz'),
    array(array('(\w++)/?$' => 'index.php?w=$matches[1]', '([a-z]+)$' => 'index.php?a=$matches[1]'), 'caf%C3%A9', 'caf%C3%A9'),
    array(array('a(?<=a)(b)/?$' => 'index.php?lb=$matches[1]', 'foo\K(bar)/?$' => 'index.php?k=$matches[1]'), 'foobar', 'foobar'),
    array(array('(hello$)' => 'index.php?h=$matches[1]', '(.+)' => 'index.php?r=$matches[1]'), 'hello', 'hello'),
    array(array('(hello$)' => 'index.php?h=$matches[1]', '(.+)' => 'index.php?r=$matches[1]'), 'hello/x', 'hello/x'),
);
foreach ($cases as $i => list($rules, $path, $file)) {
    $expected = @speedyspec_test_reference_match($rules, $path, $file);
    $actual = @speedyspec_rewrite_match($rules, $path, $file);
    if ($expected !== $actual) {
        return array($i, $expected, $actual);
    }
}
return true;
"##;

fn main() {
    let container = Rc::new(Container::new());
    let hooks = WpHooksArea::new(container.clone(), Rc::new(MemoryHookStore::new()));
    let api = hooks.api();
    let options = Rc::new(MemoryRewriteOptions::new());
    options.set("permalink_structure", "/%postname%/");
    let rewrite = RewriteArea::new(
        container.clone(),
        api.clone(),
        Rc::new(FilteredUpdates {
            memory: options.clone(),
        }),
    );
    let areas: Vec<Rc<dyn NativeArea>> = vec![
        twins_area(),
        Rc::new(ContainerArea::new("demo", container.clone())),
        Rc::new(hooks),
        Rc::new(rewrite),
    ];
    let php = Php::boot(BootOptions {
        hooks: Rc::new(MemoryHooks::new()),
        preload: &[],
        areas,
        strip_native_under: Vec::new(),
    })
    .expect("PHP boots");
    let ready = eval(&php, WORDPRESS);
    check(
        "wordpress_stubs_load",
        matches!(ready, Ok(Value::Bool(true))),
        &ready,
    );

    yes(
        &php,
        "functions_and_constants_exist",
        r#"foreach (['add_rewrite_rule', 'add_rewrite_tag', 'remove_rewrite_tag', 'add_permastruct', 'remove_permastruct',
            'add_feed', 'flush_rewrite_rules', 'add_rewrite_endpoint', '_wp_filter_taxonomy_base',
            'wp_flush_rewrite_rules_on_site_language_change'] as $f) {
            if (!function_exists($f)) { return $f; }
        }
        return EP_ALL === 8191 && EP_ALL_ARCHIVES === 3644 && EP_PAGES === 4096
            && class_exists('WP_Rewrite') && class_exists('WP_MatchesMapRegex');"#,
    );
    yes(
        &php,
        "using_index_permalinks_returns_int",
        r#"global $wp_rewrite;
        $keep = [$wp_rewrite->permalink_structure, $wp_rewrite->index];
        $wp_rewrite->permalink_structure = '/index.php/%postname%/';
        $wp_rewrite->index = 'index.php';
        $a = $wp_rewrite->using_index_permalinks() === 1 && $wp_rewrite->using_mod_rewrite_permalinks() === false;
        $wp_rewrite->permalink_structure = '/indexXphp/%postname%/';
        $b = $wp_rewrite->using_index_permalinks() === 1;
        $wp_rewrite->permalink_structure = '/blog/%postname%/';
        $c = $wp_rewrite->using_index_permalinks() === 0 && $wp_rewrite->using_mod_rewrite_permalinks() === true;
        $wp_rewrite->permalink_structure = '';
        $d = $wp_rewrite->using_index_permalinks() === false && $wp_rewrite->using_permalinks() === false
            && $wp_rewrite->using_mod_rewrite_permalinks() === false;
        [$wp_rewrite->permalink_structure, $wp_rewrite->index] = $keep;
        return $a && $b && $c && $d;"#,
    );
    yes(
        &php,
        "invalid_index_pattern_returns_pcres_false",
        r#"global $wp_rewrite;
        $keep = [$wp_rewrite->permalink_structure, $wp_rewrite->index];
        $wp_rewrite->permalink_structure = '/index.php/%postname%/';
        $wp_rewrite->index = 'a(b';
        $warned = false;
        set_error_handler(function () use (&$warned) { $warned = true; return true; });
        $r = $wp_rewrite->using_index_permalinks();
        restore_error_handler();
        [$wp_rewrite->permalink_structure, $wp_rewrite->index] = $keep;
        return $r === false && $warned === true;"#,
    );
    yes(
        &php,
        "matches_written_then_read",
        r#"global $wp_rewrite;
        $wp_rewrite->matches = '';
        $a = $wp_rewrite->preg_index(2) === '$2';
        $wp_rewrite->matches = 'm';
        $b = $wp_rewrite->preg_index(2) === '$m[2]' && $wp_rewrite->preg_index('x') === '$m[x]';
        $wp_rewrite->matches = '';
        return $a && $b;"#,
    );
    // `'#^/*' . $index . '#'` with a `#` in the index ends early: PCRE's own answer (`false` and its warning).
    yes(
        &php,
        "index_with_hash_is_answered_by_pcre",
        r#"global $wp_rewrite;
        $keep = [$wp_rewrite->permalink_structure, $wp_rewrite->index];
        $wp_rewrite->permalink_structure = '/in#dex/%postname%/';
        $wp_rewrite->index = 'in#dex';
        $warnings = array();
        set_error_handler(function ($no, $message) use (&$warnings) { $warnings[] = $message; return true; });
        $r = $wp_rewrite->using_index_permalinks();
        $expected = preg_match('#^/*in#dex#', '/in#dex/%postname%/');
        $mod = $wp_rewrite->using_mod_rewrite_permalinks();
        restore_error_handler();
        [$wp_rewrite->permalink_structure, $wp_rewrite->index] = $keep;
        return $r === false && $expected === false && $mod === true && count($warnings) === 3
            && $warnings[0] === $warnings[1] ? true : array($r, $expected, $mod, $warnings);"#,
    );
    // A lookbehind is valid PCRE the `regex` crate refuses: PCRE answers, here `1`, and init() sets the root.
    yes(
        &php,
        "pcre_only_index_matches",
        r#"global $wp_rewrite;
        $keep = [$wp_rewrite->permalink_structure, $wp_rewrite->index];
        $wp_rewrite->permalink_structure = '/index.php/%postname%/';
        $wp_rewrite->index = '(?<=/)index.php';
        $r = $wp_rewrite->using_index_permalinks();
        $mod = $wp_rewrite->using_mod_rewrite_permalinks();
        $fresh = new WP_Rewrite();
        $fresh->index = '(?<=/)index.php';
        $fresh->permalink_structure = '/index.php/%postname%/';
        $fresh_r = $fresh->using_index_permalinks();
        [$wp_rewrite->permalink_structure, $wp_rewrite->index] = $keep;
        return $r === 1 && $mod === false && $fresh_r === 1;"#,
    );
    options.set("permalink_structure", "/index.php/%postname%/");
    yes(
        &php,
        "pcre_only_index_sets_root_in_init",
        r#"$r = new WP_Rewrite();
        $r->index = '(?<=/)index.php';
        $r->init();
        return $r->root === '(?<=/)index.php/' ? true : $r->root;"#,
    );
    options.set("permalink_structure", "0");
    // PHP's empty() holds '0' empty: no permalinks, no index permalinks, `$N` references.
    yes(
        &php,
        "zero_is_empty_as_php_has_it",
        r#"$r = new WP_Rewrite();
        $r->index = '0';
        $r->init();
        $a = $r->permalink_structure === '0' && $r->root === '' && $r->using_permalinks() === false
            && $r->using_index_permalinks() === false && $r->using_mod_rewrite_permalinks() === false;
        $r->matches = '0';
        return $a && $r->preg_index(3) === '$3';"#,
    );
    options.set("permalink_structure", "/%postname%/");
    yes(
        &php,
        "page_uri_index_runs_wordpress_queries_through_wpdb",
        r#"global $wp_rewrite;
        $GLOBALS['queries'] = array();
        $seen = 0;
        add_filter('query', function ($q) use (&$seen) { $seen++; return $q; });
        [$pages, $attachments] = $wp_rewrite->page_uri_index();
        return array_keys($pages) === array(5, 'parent/child', 'parent') && array_values($pages) === array(3, 2, 1)
            && $attachments === array('parent/photo' => '10')
            && $seen === 4 && $GLOBALS['queries'][0] === "SELECT ID, post_name, post_parent FROM wp_posts WHERE post_type = 'page' AND post_status != 'auto-draft'"
            && $GLOBALS['queries'][2] === "SELECT ID, post_name, post_parent FROM wp_posts WHERE post_type = 'attachment' AND post_parent = 2";"#,
    );
    yes(
        &php,
        "init_reads_permalink_structure",
        r#"global $wp_rewrite; return $wp_rewrite->permalink_structure === '/%postname%/'
            && $wp_rewrite->front === '/' && $wp_rewrite->use_verbose_page_rules === true
            && $wp_rewrite->using_permalinks() === true && !isset($wp_rewrite->author_structure);"#,
    );
    yes(
        &php,
        "property_writes_are_seen",
        r#"global $wp_rewrite;
        $wp_rewrite->author_base = 'writer';
        $wp_rewrite->extra_rules_top['x/?$'] = 'index.php?x=1';
        $rules = $wp_rewrite->rewrite_rules();
        return array_key_first($rules) === 'x/?$' && isset($rules['writer/([^/]+)/?$'])
            && $wp_rewrite->get_author_permastruct() === '/writer/%author%';"#,
    );
    yes(
        &php,
        "add_rewrite_rule_reaches_extra_rules",
        r#"global $wp_rewrite;
        add_rewrite_rule('top/?$', 'index.php?top=1', 'top');
        add_rewrite_rule('arr/([^/]+)/?$', array('a' => '1', 'b' => '$matches[1]'));
        return $wp_rewrite->extra_rules_top['top/?$'] === 'index.php?top=1'
            && $wp_rewrite->extra_rules['arr/([^/]+)/?$'] === 'index.php?a=1&b=$matches[1]';"#,
    );
    yes(
        &php,
        "rewrite_tags_and_permastructs",
        r#"global $wp_rewrite, $wp;
        add_rewrite_tag('%book%', '([^/]+)');
        add_permastruct('book', 'book/%book%', array('ep_mask' => EP_PERMALINK, 'paged' => false));
        $ok = in_array('%book%', $wp_rewrite->rewritecode, true) && in_array('book', $wp->public_query_vars, true)
            && $wp_rewrite->extra_permastructs['book']['struct'] === '/book/%book%'
            && $wp_rewrite->extra_permastructs['book']['paged'] === false;
        remove_permastruct('book');
        remove_rewrite_tag('%book%');
        return $ok && !isset($wp_rewrite->extra_permastructs['book']) && !in_array('%book%', $wp_rewrite->rewritecode, true);"#,
    );
    yes(
        &php,
        "random_base_is_translated_in_the_site_language",
        r#"global $wp_rewrite;
        $GLOBALS['switched'] = array();
        return $wp_rewrite->random_base === '' && $wp_rewrite->get_random_base() === 'zufall'
            && $GLOBALS['switched'] === array('de_DE', 'restored')
            && $wp_rewrite->post_permalinks_share_random_base() === true;"#,
    );
    yes(
        &php,
        "random_rewrite_rules_cover_authors_taxonomies_and_post_types",
        r#"global $wp_rewrite;
        add_rewrite_tag('%genre%', '([^/]+)', 'genre=');
        add_permastruct('genre', 'genre/%genre%');
        $rules = $wp_rewrite->random_rewrite_rules();
        $all = $wp_rewrite->rewrite_rules();
        remove_permastruct('genre');
        remove_rewrite_tag('%genre%');
        return $rules === array(
                'zufall/?$' => 'index.php?random=1',
                'zufall/writer/([^/]+)/?$' => 'index.php?author_name=$1&random=1',
                'zufall/genre/([^/]+)/?$' => 'index.php?genre=$1&random=1',
                'zufall/books/?$' => 'index.php?post_type=book&random=1',
            )
            && array_search('zufall/?$', array_keys($all), true) < array_search('feed/(feed|rdf|rss|rss2|atom)/?$', array_keys($all), true);"#,
    );
    yes(
        &php,
        "set_random_base_stores_and_reinitialises",
        r#"global $wp_rewrite;
        $wp_rewrite->set_random_base('surprise');
        $ok = $wp_rewrite->random_base === 'surprise' && $wp_rewrite->get_random_base() === 'surprise'
            && isset($wp_rewrite->random_rewrite_rules()['surprise/?$']);
        $wp_rewrite->set_random_base('');
        return $ok && $wp_rewrite->random_base === '';"#,
    );
    yes(
        &php,
        "random_content_rules_follow_their_filters",
        r#"global $wp_rewrite;
        $no = static function () { return false; };
        add_filter('wp_enable_random_content_redirect', $no);
        $off = $wp_rewrite->random_rewrite_rules();
        remove_filter('wp_enable_random_content_redirect', $no);
        $drop = static function ($rules) { unset($rules['zufall/?$']); return $rules; };
        add_filter('random_rewrite_rules', $drop);
        $all = $wp_rewrite->rewrite_rules();
        remove_filter('random_rewrite_rules', $drop);
        return $off === array() && !isset($all['zufall/?$']) && isset($all['zufall/writer/([^/]+)/?$']);"#,
    );
    yes(
        &php,
        "matches_map_regex_apply",
        r#"$m = new WP_MatchesMapRegex('p=$matches[2]', ['', 'x', 'y z']);
        return WP_MatchesMapRegex::apply('a=$matches[1]', ['', 'b c']) === 'a=b+c' && $m->output === 'p=y+z';"#,
    );
    yes(
        &php,
        "callback_urlencodes_capture",
        r#"$m = new WP_MatchesMapRegex('', [1 => 'a b']);
        return $m->callback(['$matches[1]']) === 'a+b';"#,
    );
    yes(
        &php,
        "callback_missing_index_is_empty",
        r#"$m = new WP_MatchesMapRegex('', [1 => 'a b']);
        return $m->callback(['$matches[7]']) === '' && $m->callback(['$matches[]']) === '';"#,
    );
    yes(
        &php,
        "callback_reads_the_live_matches",
        r#"$m = new WP_MatchesMapRegex('', [1 => 'a']);
        $set = Closure::bind(function () { $this->_matches = [1 => 'z&']; }, $m, WP_MatchesMapRegex::class);
        $set();
        return $m->callback(['$matches[1]']) === 'z%26';"#,
    );
    yes(
        &php,
        "map_is_private_and_matches_apply",
        r#"$m = new WP_MatchesMapRegex('p=$matches[2]&q=$matches[1]', ['', 'x y', 'z']);
        $r = new ReflectionMethod('WP_MatchesMapRegex', '_map');
        $call = Closure::bind(function () { return $this->_map(); }, $m, WP_MatchesMapRegex::class);
        return $r->isPrivate() && $call() === WP_MatchesMapRegex::apply('p=$matches[2]&q=$matches[1]', ['', 'x y', 'z'])
            && $call() === 'p=z&q=x+y';"#,
    );
    yes(
        &php,
        "map_honours_a_changed_pattern",
        r#"$m = new WP_MatchesMapRegex('a={1}b', [1 => 'x y']);
        $m->_pattern = '(\{[1-9]+[0-9]*\})';
        $call = Closure::bind(function () { return $this->_map(); }, $m, WP_MatchesMapRegex::class);
        // PCRE semantics: the callback reads substr($matches[0], 9, -1), so '{1}' is index 0 (empty).
        return $call() === 'a=b';"#,
    );
    // WordPress's `_map()` calls `array( $this, 'callback' )`: a subclass's override runs for each reference.
    yes(
        &php,
        "map_calls_a_subclass_callback",
        r#"class Upper_MatchesMapRegex extends WP_MatchesMapRegex {
            public $seen = array();
            public function callback($matches) { $this->seen[] = $matches[0]; return strtoupper(parent::callback($matches)); }
        }
        $m = new Upper_MatchesMapRegex('p=$matches[1]&q=$matches[2]', array('', 'a b', 'c'));
        return $m->output === 'p=A+B&q=C' && $m->seen === array('$matches[1]', '$matches[2]') ? true : array($m->output, $m->seen);"#,
    );
    yes(
        &php,
        "map_rethrows_a_callback_exception_unchanged",
        r#"class Throwing_MatchesMapRegex extends WP_MatchesMapRegex {
            public static $thrown;
            public function callback($matches) { throw self::$thrown; }
        }
        Throwing_MatchesMapRegex::$thrown = new DomainException('callback');
        try { new Throwing_MatchesMapRegex('p=$matches[1]', array('', 'x')); $caught = null; } catch (Throwable $e) { $caught = $e; }
        return $caught === Throwing_MatchesMapRegex::$thrown ? true : ($caught ? get_class($caught) . ': ' . $caught->getMessage() : null);"#,
    );
    // urlencode() encodes bytes, in `_map()` and `callback()` alike.
    yes(
        &php,
        "map_and_callback_encode_bytes",
        r#"$m = new WP_MatchesMapRegex("\xFF=" . '$matches[1]', array('', "\xE9 t"));
        return $m->output === "\xFF=%E9+t" && $m->callback(array('$matches[1]')) === '%E9+t' ? true : array($m->output, $m->callback(array('$matches[1]')));"#,
    );
    yes(
        &php,
        "refresh_is_private",
        r#"$r = new ReflectionMethod('WP_Rewrite', 'refresh_rewrite_rules');
        return $r->isPrivate();"#,
    );
    yes(
        &php,
        "add_feed_registers_action",
        r#"global $wp_rewrite;
        function my_feed() {}
        return add_feed('custom', 'my_feed') === 'do_feed_custom' && has_action('do_feed_custom', 'my_feed') === 10
            && in_array('custom', $wp_rewrite->feeds, true);"#,
    );
    yes(
        &php,
        "add_rewrite_endpoint_adds_query_var",
        r#"global $wp_rewrite, $wp;
        add_rewrite_endpoint('json', EP_ALL);
        add_rewrite_endpoint('quiet', EP_PAGES, false);
        $last = end($wp_rewrite->endpoints);
        return in_array('json', $wp->public_query_vars, true) && !in_array('quiet', $wp->public_query_vars, true)
            && $last === array(EP_PAGES, 'quiet', false);"#,
    );
    yes(
        &php,
        "generate_rewrite_rules_action_gets_the_object",
        r#"global $wp_rewrite;
        add_action('generate_rewrite_rules', function ($r) { $r->rules = array('plugin$' => 'index.php?plugin=1') + $r->rules; });
        $rules = $wp_rewrite->rewrite_rules();
        return array_key_first($rules) === 'plugin$';"#,
    );
    yes(
        &php,
        "generate_rewrite_rules_method",
        r#"global $wp_rewrite;
        $wp_rewrite->matches = 'matches';
        $rules = $wp_rewrite->generate_rewrite_rules('/tag/%author%', EP_NONE, false, false);
        return $rules === array('tag/([^/]+)/?$' => 'index.php?author_name=$matches[1]');"#,
    );
    yes(
        &php,
        "filter_taxonomy_base",
        r#"return _wp_filter_taxonomy_base('/index.php/topics/') === 'topics' && _wp_filter_taxonomy_base('') === '';"#,
    );
    yes(
        &php,
        "functions_are_native",
        r#"foreach (['add_rewrite_rule', 'add_rewrite_tag', 'remove_rewrite_tag', 'add_permastruct', 'remove_permastruct',
            'add_feed', 'flush_rewrite_rules', 'add_rewrite_endpoint', '_wp_filter_taxonomy_base',
            'wp_flush_rewrite_rules_on_site_language_change'] as $f) {
            if (!(new ReflectionFunction($f))->isInternal()) { return $f; }
        }
        return true;"#,
    );
    yes(
        &php,
        "add_rewrite_tag_ignores_short_tag",
        r#"global $wp_rewrite;
        $before = $wp_rewrite->rewritecode;
        add_rewrite_tag('%a', '([0-9]+)');
        add_rewrite_tag('a%%', '([0-9]+)');
        add_rewrite_tag('%ab', '([0-9]+)');
        return $wp_rewrite->rewritecode === $before && !in_array('%a', $wp_rewrite->rewritecode, true);"#,
    );
    yes(
        &php,
        "add_rewrite_tag_adds_query_var",
        r#"global $wp_rewrite, $wp;
        add_rewrite_tag('%book%', '([^/]+)');
        $i = array_search('%book%', $wp_rewrite->rewritecode, true);
        return in_array('book', $wp->public_query_vars, true) && false !== $i && 'book=' === $wp_rewrite->queryreplace[$i];"#,
    );
    yes(
        &php,
        "add_rewrite_tag_without_wp_throws_error",
        r#"global $wp_rewrite;
        $keep = $GLOBALS['wp'];
        unset($GLOBALS['wp']);
        $before = $wp_rewrite->rewritecode;
        $thrown = null;
        try { add_rewrite_tag('%nowp%', '([^/]+)'); } catch (Throwable $e) { $thrown = $e; }
        $GLOBALS['wp'] = $keep;
        return $thrown instanceof Error && $wp_rewrite->rewritecode === $before;"#,
    );
    yes(
        &php,
        "add_rewrite_tag_propagates_wp_exception",
        r#"global $wp_rewrite;
        class Throwing_WP extends WP_Stub { public function add_query_var($qv) { throw new DomainException('qv ' . $qv); } }
        $keep = $GLOBALS['wp'];
        $GLOBALS['wp'] = new Throwing_WP();
        $before = $wp_rewrite->rewritecode;
        $thrown = null;
        try { add_rewrite_tag('%boom%', '([^/]+)'); } catch (Throwable $e) { $thrown = $e; }
        $GLOBALS['wp'] = $keep;
        return $thrown instanceof DomainException && 'qv boom' === $thrown->getMessage() && $wp_rewrite->rewritecode === $before;"#,
    );
    // `WP_Rewrite::add_endpoint()` appends the endpoint, then calls `$wp->add_query_var()` unconditionally.
    yes(
        &php,
        "add_rewrite_endpoint_without_wp_throws_error",
        r#"global $wp_rewrite;
        $keep = $GLOBALS['wp'];
        unset($GLOBALS['wp']);
        $count = count($wp_rewrite->endpoints);
        $thrown = null;
        try { add_rewrite_endpoint('nowp', EP_ROOT); } catch (Throwable $e) { $thrown = $e; }
        $GLOBALS['wp'] = $keep;
        $last = end($wp_rewrite->endpoints);
        return $thrown instanceof Error && 'Call to a member function add_query_var() on null' === $thrown->getMessage()
            && count($wp_rewrite->endpoints) === $count + 1 && $last === array(EP_ROOT, 'nowp', 'nowp')
            ? true : array($thrown ? get_class($thrown) . ': ' . $thrown->getMessage() : null, count($wp_rewrite->endpoints) - $count);"#,
    );
    yes(
        &php,
        "add_rewrite_endpoint_propagates_wp_exception",
        r#"$keep = $GLOBALS['wp'];
        $GLOBALS['wp'] = new Throwing_WP();
        $thrown = null;
        try { add_rewrite_endpoint('boomep', EP_ROOT); } catch (Throwable $e) { $thrown = $e; }
        $GLOBALS['wp'] = $keep;
        return $thrown instanceof DomainException && 'qv boomep' === $thrown->getMessage()
            ? true : ($thrown ? get_class($thrown) . ': ' . $thrown->getMessage() : null);"#,
    );
    yes(
        &php,
        "add_permastruct_legacy_fourth_arg",
        r#"global $wp_rewrite;
        add_permastruct('x', '/x/%x%', false, EP_ALL);
        add_permastruct('y', '/y/%y%', false);
        return $wp_rewrite->extra_permastructs['x']['ep_mask'] === EP_ALL && $wp_rewrite->extra_permastructs['x']['with_front'] === false
            && $wp_rewrite->extra_permastructs['y']['with_front'] === false && $wp_rewrite->extra_permastructs['y']['ep_mask'] === EP_NONE;"#,
    );
    yes(
        &php,
        "remove_permastruct_and_tag",
        r#"global $wp_rewrite;
        remove_permastruct('x');
        remove_rewrite_tag('%book%');
        return !isset($wp_rewrite->extra_permastructs['x']) && !in_array('%book%', $wp_rewrite->rewritecode, true);"#,
    );
    yes(
        &php,
        "add_feed_twice_keeps_one_feed_and_both_callbacks",
        r#"global $wp_rewrite;
        $first = static function () {};
        add_feed('guide', $first);
        $hook = add_feed('guide', 'strtoupper');
        $feeds = array_keys($wp_rewrite->feeds, 'guide', true);
        return 'do_feed_guide' === $hook && 10 === has_action('do_feed_guide', 'strtoupper')
            && 10 === has_action('do_feed_guide', $first) && 1 === count($feeds);"#,
    );
    // WordPress's `remove_action( $hook, $hook )` removes only a callback named like the hook, nothing else.
    yes(
        &php,
        "add_feed_removes_the_hook_named_callback",
        r#"function do_feed_named() {}
        add_feed('named', 'do_feed_named');
        add_feed('named', 'strtoupper');
        return false === has_action('do_feed_named', 'do_feed_named') && 10 === has_action('do_feed_named', 'strtoupper');"#,
    );
    yes(
        &php,
        "add_feed_sees_closures_and_arrays",
        r#"$c = static function () {};
        add_feed('closure', $c);
        add_feed('arr', array('Stub_Wpdb', 'prepare'));
        return 10 === has_action('do_feed_closure', $c) && 10 === has_action('do_feed_arr', array('Stub_Wpdb', 'prepare'));"#,
    );
    yes(
        &php,
        "flush_rewrite_rules_skips_without_object",
        r#"$keep = $GLOBALS['wp_rewrite'];
        $GLOBALS['wp_rewrite'] = new stdClass();
        $r = flush_rewrite_rules();
        $GLOBALS['wp_rewrite'] = $keep;
        return null === $r;"#,
    );
    yes(
        &php,
        "taxonomy_base_strips_index",
        r#"return '/index.php/topics/' !== _wp_filter_taxonomy_base('/index.php/topics/') && 'topics' === _wp_filter_taxonomy_base('/index.php/topics/')
            && 'a/b' === _wp_filter_taxonomy_base('/a/b/') && '0' === _wp_filter_taxonomy_base('0') && null === _wp_filter_taxonomy_base(null);"#,
    );
    yes(
        &php,
        "subclass_override_runs",
        r#"class Recording_Rewrite extends WP_Rewrite {
            public $calls = array();
            public function add_rule($regex, $query, $after = 'bottom') { $this->calls[] = array($regex, $after); parent::add_rule($regex, $query, $after); }
            public function add_endpoint($name, $places, $query_var = true) { $this->calls[] = $name; parent::add_endpoint($name, $places, $query_var); }
        }
        $keep = $GLOBALS['wp_rewrite'];
        $GLOBALS['wp_rewrite'] = $sub = new Recording_Rewrite();
        add_rewrite_rule('sub/?$', 'index.php?sub=1', 'top');
        add_rewrite_endpoint('subep', EP_ROOT);
        $GLOBALS['wp_rewrite'] = $keep;
        return $sub->calls === array(array('sub/?$', 'top'), 'subep') && $sub->extra_rules_top['sub/?$'] === 'index.php?sub=1';"#,
    );
    options.set("rewrite_rules", "a:0:{}");
    yes(
        &php,
        "language_change_runs",
        "return null === wp_flush_rewrite_rules_on_site_language_change();",
    );
    check(
        "language_change_clears_rules",
        options.get("rewrite_rules").as_deref() == Some(""),
        options.get("rewrite_rules"),
    );
    // `update_option()`'s filters run inside WordPress's function: what they throw leaves it unchanged.
    yes(
        &php,
        "language_change_rethrows_an_option_filter_exception_unchanged",
        r#"$thrown = new DomainException('option');
        $throw = function () use ($thrown) { throw $thrown; };
        add_filter('pre_update_option_rewrite_rules', $throw);
        try { wp_flush_rewrite_rules_on_site_language_change(); $caught = null; } catch (Throwable $e) { $caught = $e; }
        remove_filter('pre_update_option_rewrite_rules', $throw);
        return $caught === $thrown ? true : ($caught ? get_class($caught) . ': ' . $caught->getMessage() : null);"#,
    );
    yes(
        &php,
        "plain_permalinks_do_not_404",
        r#"return speedyspec_rewrite_match(array(), 'anything', 'anything') === null;"#,
    );
    yes(
        &php,
        "match_sets_matched_rule_and_query",
        r#"$rules = array(
            '(.?.+?)(?:/([0-9]+))?/?$' => 'index.php?pagename=$matches[1]&page=$matches[2]',
            '([^/]+)(?:/([0-9]+))?/?$' => 'index.php?name=$matches[1]&page=$matches[2]',
        );
        $m = speedyspec_rewrite_match($rules, 'hello-world', 'hello-world');
        return $m['matched_rule'] === '([^/]+)(?:/([0-9]+))?/?$' && $m['matched_query'] === 'name=hello-world&page='
            && $m['perma_query_vars'] === array('name' => 'hello-world', 'page' => '');"#,
    );
    yes(
        &php,
        "verbose_page_guard_in_php",
        r#"$rules = array(
            '(.?.+?)(?:/([0-9]+))?/?$' => 'index.php?pagename=$matches[1]&page=$matches[2]',
            '([^/]+)(?:/([0-9]+))?/?$' => 'index.php?name=$matches[1]&page=$matches[2]',
        );
        $m = speedyspec_rewrite_match($rules, 'about', 'about');
        return $m['matched_query'] === 'pagename=about&page=';"#,
    );
    yes(
        &php,
        "no_match_is_null_fields",
        r#"$m = speedyspec_rewrite_match(array('only$' => 'index.php?only=1'), 'else', 'else');
        return $m === array('matched_rule' => null, 'matched_query' => null, 'perma_query_vars' => null);"#,
    );
    yes(
        &php,
        "empty_path_matches_dollar",
        r#"$m = speedyspec_rewrite_match(array('(.*)' => 'index.php?all=1', '$' => 'index.php?home=1'), '', '');
        return $m['matched_rule'] === '$' && $m['perma_query_vars'] === array('home' => '1');"#,
    );
    yes(
        &php,
        "needs_php_rule_still_matches",
        r#"$rules = array('x$' => 'index.php?x=1', '(?|(a)|(b))/?$' => 'index.php?p=$matches[1]', '.*' => 'index.php?any=1');
        $m = speedyspec_rewrite_match($rules, 'b', 'b');
        return $m['matched_rule'] === '(?|(a)|(b))/?$' && $m['matched_query'] === 'p=b';"#,
    );
    yes(
        &php,
        "speedyspec_rewrite_match_php_is_gone",
        r#"return !function_exists('speedyspec_rewrite_match_php');"#,
    );
    // `#^(?<=a)b/?$#` can never match (nothing precedes the start); after a literal it does. The branch-reset rule
    // compiles in no Rust engine, so PCRE itself matches it.
    yes(
        &php,
        "lookbehind_rule_matches",
        r#"$rules = array('(?<=a)b/?$' => 'index.php?never=1', 'a(?<=a)(b)/?$' => 'index.php?lb=$matches[1]');
        $m = speedyspec_rewrite_match($rules, 'ab', 'ab');
        $pcre = speedyspec_rewrite_match(array('(?|a)(?<=a)(b)/?$' => 'index.php?lb=$matches[1]'), 'ab', 'ab');
        return $m['matched_rule'] === 'a(?<=a)(b)/?$' && $m['perma_query_vars'] === array('lb' => 'b')
            && $pcre['matched_rule'] === '(?|a)(?<=a)(b)/?$' && $pcre['matched_query'] === 'lb=b';"#,
    );
    // A possessive quantifier never gives back: `a++a` never matches.
    yes(
        &php,
        "possessive_rule_matches",
        r#"$rules = array('a++a/?$' => 'index.php?never=1', 'a++/?$' => 'index.php?pos=1');
        $m = speedyspec_rewrite_match($rules, 'aaa', 'aaa');
        $pcre = speedyspec_rewrite_match(array('(?|a)++a/?$' => 'index.php?never=1', '(?|(a))++/?$' => 'index.php?g=$matches[1]'), 'aaa', 'aaa');
        $bytes = speedyspec_rewrite_match(array('(\w++)/?$' => 'index.php?w=$matches[1]'), 'caf%C3%A9', 'caf%C3%A9');
        return $m['matched_rule'] === 'a++/?$' && $m['matched_query'] === 'pos=1' && $bytes['matched_rule'] === null
            && $pcre['matched_rule'] === '(?|(a))++/?$' && $pcre['matched_query'] === 'g=a';"#,
    );
    // `\K` resets the start of the whole match ($matches[0]); captures are unchanged.
    yes(
        &php,
        "backslash_k_rule_matches",
        r#"$m = speedyspec_rewrite_match(array('foo\Kbar/?$' => 'index.php?k=1'), 'foobar', 'foobar');
        $pcre = speedyspec_rewrite_match(array('(?|foo)\K(bar)/?$' => 'index.php?k=$matches[1]'), 'foobar', 'foobar');
        return $m['matched_rule'] === 'foo\Kbar/?$' && $m['matched_query'] === 'k=1'
            && $pcre['matched_query'] === 'k=bar';"#,
    );
    // A key that is not UTF-8 keeps the rules from reaching the router: WordPress's loop runs from rule 0 over PCRE.
    yes(
        &php,
        "non_utf8_rule_key_falls_back_from_rule_zero",
        r#"$rules = array("caf\xE9/?$" => 'index.php?latin=1', '([^/]+)/?$' => 'index.php?name=$matches[1]', '$' => 'index.php?home=1');
        $m = speedyspec_rewrite_match($rules, 'caf%E9', 'caf%E9');
        $other = speedyspec_rewrite_match($rules, 'other', 'other');
        $home = speedyspec_rewrite_match($rules, '', '');
        return $m === array('matched_rule' => "caf\xE9/?$", 'matched_query' => 'latin=1', 'perma_query_vars' => array('latin' => '1'))
            && $other['matched_query'] === 'name=other' && $home['matched_rule'] === '$';"#,
    );
    // The verbose page guard over a PCRE match: get_page_by_path() finds no page, so the loop goes on.
    yes(
        &php,
        "verbose_page_guard_skips_missing_page",
        r#"$rules = array(
            '(?|(.?.+?))(?:/([0-9]+))?/?$' => 'index.php?pagename=$matches[1]&page=$matches[2]',
            '([^/]+)(?:/([0-9]+))?/?$' => 'index.php?name=$matches[1]&page=$matches[2]',
        );
        $missing = speedyspec_rewrite_match($rules, 'missing', 'missing');
        $about = speedyspec_rewrite_match($rules, 'about', 'about');
        return $missing['matched_query'] === 'name=missing&page='
            && $about['matched_rule'] === '(?|(.?.+?))(?:/([0-9]+))?/?$' && $about['matched_query'] === 'pagename=about&page=';"#,
    );
    // An exception out of get_page_by_path() (here from its `query` filter) leaves speedyspec_rewrite_match()
    // unchanged, as it leaves WordPress's loop, on the router path and on the PCRE path alike.
    yes(
        &php,
        "page_guard_exception_propagates",
        r#"$e = new RuntimeException('page lookup failed');
        $cb = function ($q) use ($e) { if (str_contains($q, "'boom'")) { throw $e; } return $q; };
        add_filter('query', $cb);
        $sets = array(
            array('(.?.+?)/?$' => 'index.php?pagename=$matches[1]', '([^/]+)/?$' => 'index.php?name=$matches[1]'),
            array('(?|(.?.+?))/?$' => 'index.php?pagename=$matches[1]', '([^/]+)/?$' => 'index.php?name=$matches[1]'),
        );
        $caught = array();
        foreach ($sets as $set) {
            try { $caught[] = speedyspec_rewrite_match($set, 'boom', 'boom'); } catch (\Throwable $t) { $caught[] = $t; }
        }
        remove_filter('query', $cb);
        $after = speedyspec_rewrite_match($sets[0], 'boom', 'boom');
        return $caught[0] === $e && $caught[1] === $e && $after['matched_query'] === 'name=boom'
            ? true : array_map(function ($c) { return is_object($c) ? get_class($c) . ': ' . $c->getMessage() : $c; }, $caught);"#,
    );
    // urlencode() encodes bytes: a URL-decoded capture that is not UTF-8 comes back as written.
    yes(
        &php,
        "matches_map_apply_encodes_bytes",
        r#"return WP_MatchesMapRegex::apply('v=$matches[1]&w=$matches[2]', array('', "\xE9t\xE9")) === 'v=%E9t%E9&w='
            && WP_MatchesMapRegex::apply("\xFF" . '=$matches[1]', array('', 'a b')) === "\xFF=a+b";"#,
    );
    // Every case against WordPress's own loop (WP::parse_request, copied here as a test oracle only).
    yes(&php, "loop_matches_wordpress_reference", REFERENCE_LOOP);
    yes(
        &php,
        "read_only_calls_write_nothing_back",
        r#"class CountingRewrite extends WP_Rewrite {
            public $assigns = 0;
            public function __speedyspec_assign($vars, $unset) { $this->assigns++; parent::__speedyspec_assign($vars, $unset); }
        }
        $r = new CountingRewrite();
        $r->assigns = 0;
        $r->get_author_permastruct();
        $r->get_author_permastruct();
        $r->get_extra_permastruct('category');
        $r->using_permalinks();
        $r->using_index_permalinks();
        $r->using_mod_rewrite_permalinks();
        $r->preg_index(2);
        return $r->assigns === 1;"#,
    );
    yes(
        &php,
        "methods_do_not_read_the_rules",
        r#"$r = new WP_Rewrite();
        $r->rules = array("caf\xE9/?$" => 'index.php?x=1');
        return $r->get_feed_permastruct() === 'feed/%feed%' && $r->rules === array("caf\xE9/?$" => 'index.php?x=1');"#,
    );
    // WordPress keeps the caller's values as given (after array_intersect_key and wp_parse_args), and later writes
    // of the state keep them.
    yes(
        &php,
        "permastruct_and_endpoint_values_keep_their_php_types",
        r#"$r = new WP_Rewrite();
        $r->init();
        $r->add_permastruct('typed', 'typed/%typed%', array('with_front' => 'yes', 'paged' => 0, 'bogus' => 1));
        $r->add_endpoint('blank', '3', '');
        $permastruct = array(
            'with_front' => 'yes', 'ep_mask' => EP_NONE, 'paged' => 0, 'feed' => true,
            'forcomments' => false, 'walk_dirs' => true, 'endpoints' => true, 'struct' => $r->front . 'typed/%typed%',
        );
        $endpoint = array('3', 'blank', '');
        $added = $r->extra_permastructs['typed'] === $permastruct && end($r->endpoints) === $endpoint;
        $r->add_permastruct('other', 'other/%other%');
        $r->add_endpoint('more', EP_ALL);
        return $added && $r->extra_permastructs['typed'] === $permastruct && $r->endpoints[0] === $endpoint
            && $r->extra_permastructs['other']['with_front'] === true;"#,
    );
    // A huge integer key must not make the port allocate up to it.
    yes(
        &php,
        "matches_map_takes_huge_keys",
        r#"return WP_MatchesMapRegex::apply('a=$matches[1]&b=$matches[9223372036854775807]', [1 => 'x', PHP_INT_MAX => 'y'])
            === 'a=x&b=y';"#,
    );
    // A PHP callback's exception reaches the caller unchanged, as it does in WordPress.
    yes(
        &php,
        "callback_exception_is_rethrown_unchanged",
        r#"$thrown = new DomainException('boom');
        $throw = function () use ($thrown) { throw $thrown; };
        add_filter('rewrite_rules_array', $throw);
        $r = new WP_Rewrite();
        $r->init();
        try {
            $r->rewrite_rules();
            $caught = null;
        } catch (Throwable $e) {
            $caught = $e;
        }
        remove_filter('rewrite_rules_array', $throw);
        return $caught === $thrown;"#,
    );
    // So does one thrown inside wp_is_random_content_redirect_enabled(), which the random rules ask.
    yes(
        &php,
        "random_content_redirect_exception_is_rethrown_unchanged",
        r#"global $wp_rewrite;
        $thrown = new DomainException('random');
        $throw = function () use ($thrown) { throw $thrown; };
        add_filter('wp_enable_random_content_redirect', $throw);
        try {
            $wp_rewrite->random_rewrite_rules();
            $caught = null;
        } catch (Throwable $e) {
            $caught = $e;
        }
        remove_filter('wp_enable_random_content_redirect', $throw);
        return $caught === $thrown;"#,
    );
    // And one thrown while the random rules read the post types, the taxonomies, the posts at the random base, or the
    // random base's translation: each propagates out of rewrite_rules(), as it does in WordPress.
    for (port, filter) in [
        ("randomable_post_types", "stub_randomable_post_types"),
        ("taxonomies", "stub_queryable_taxonomies"),
        ("viewable_posts", "query"),
        ("site_translations", "locale"),
    ] {
        yes(
            &php,
            &format!("{port}_exception_is_rethrown_unchanged"),
            &format!(
                r#"global $wp_rewrite;
                $thrown = new DomainException('{port}');
                $throw = function () use ($thrown) {{ throw $thrown; }};
                add_filter('{filter}', $throw);
                try {{
                    $wp_rewrite->rewrite_rules();
                    $caught = null;
                }} catch (Throwable $e) {{
                    $caught = $e;
                }}
                remove_filter('{filter}', $throw);
                return $caught === $thrown;"#
            ),
        );
    }
    let flushed = eval(
        &php,
        "do_action('wp_loaded'); flush_rewrite_rules(false); return true;",
    );
    check(
        "flush_writes_option",
        flushed.is_ok() && options.stored_rules().is_some_and(|r| !r.is_empty()),
        &flushed,
    );
    url_to_postid_checks(&php, &container);
}

/// WordPress 7.2-RC2's own `url_to_postid()` and `wp_resolve_numeric_slug_conflicts()`, read from the pinned release
/// and renamed, as the oracle the natives are compared with.
fn reference_functions() -> String {
    let release =
        speedyspec_compat::wordpress_release(&speedyspec_compat::area_wordpress("rewrite"))
            .expect("the pinned release");
    let source = std::fs::read_to_string(release.join("wp-includes/rewrite.php")).unwrap();
    let function = |name: &str| {
        let start = source.find(&format!("function {name}(")).unwrap();
        let end = start + source[start..].find("\n}\n").unwrap() + 3;
        source[start..end].replacen(
            &format!("function {name}("),
            &format!("function speedyspec_reference_{name}("),
            1,
        )
    };
    let url_to_postid = function("url_to_postid").replace(
        "wp_resolve_numeric_slug_conflicts( $query )",
        "speedyspec_reference_wp_resolve_numeric_slug_conflicts( $query )",
    );
    format!(
        "{}\n{url_to_postid}\nreturn true;",
        function("wp_resolve_numeric_slug_conflicts")
    )
}

/// What `url_to_postid()` calls beyond the rewrite API: `WP_Query` and the post functions over a small post table,
/// each call logged so a run of the native can be compared call for call with WordPress's.
const URL_TO_POSTID_STUBS: &str = r#"
$GLOBALS['stub_posts'][] = array('ID' => 1, 'post_name' => 'hello-world', 'post_type' => 'post', 'post_status' => 'publish', 'post_date' => '2015-01-02 00:00:00', 'post_content' => '');
$GLOBALS['stub_posts'][] = array('ID' => 50, 'post_name' => '2015', 'post_type' => 'post', 'post_status' => 'publish', 'post_date' => '2015-02-01 00:00:00', 'post_content' => 'a<!--nextpage-->b');
$GLOBALS['stub_posts'][] = array('ID' => 60, 'post_name' => 'my-book', 'post_type' => 'book', 'post_status' => 'publish', 'post_date' => '2015-02-01 00:00:00', 'post_content' => '');
function set_url_scheme($url, $scheme = null) {
    $GLOBALS['stub_calls'][] = array('set_url_scheme', $url, $scheme);
    if ('http' !== $scheme && 'https' !== $scheme) { $scheme = 'http'; }
    return preg_replace('#^\w+://#', $scheme . '://', trim($url));
}
function get_post($id) {
    $GLOBALS['stub_calls'][] = array('get_post', $id);
    foreach ($GLOBALS['stub_posts'] as $post) { if ($post['ID'] === (int) $id) { return new WP_Post($post); } }
    return null;
}
function get_option($name) { return array('permalink_structure' => '/%postname%/')[$name] ?? false; }
function absint($value) { return abs((int) $value); }
function trailingslashit($value) { return rtrim($value, '/\\') . '/'; }
#[AllowDynamicProperties]
class WP_Query {
    public $posts = array();
    public $post = null;
    public $is_singular = false;
    public function __construct($query) {
        $GLOBALS['stub_calls'][] = array('WP_Query', $query);
        if ('explode' === ($query['name'] ?? '')) { throw new DomainException('WP_Query threw'); }
        foreach ($GLOBALS['stub_posts'] as $post) {
            $wanted = $query['name'] ?? $query['pagename'] ?? null;
            if ((isset($query['p']) && (int) $query['p'] === $post['ID']) || (null !== $wanted && $wanted === $post['post_name'])) {
                $this->post = new WP_Post($post);
                $this->posts = array($this->post);
                $this->is_singular = true;
                return;
            }
        }
    }
}
$GLOBALS['wp']->public_query_vars = array('m', 'p', 'posts', 'w', 'cat', 'withcomments', 'withoutcomments', 's',
    'search', 'exact', 'sentence', 'calendar', 'page', 'paged', 'more', 'tb', 'pb', 'author', 'order', 'orderby',
    'year', 'monthnum', 'day', 'hour', 'minute', 'second', 'name', 'category_name', 'tag', 'feed', 'author_name',
    'pagename', 'page_id', 'error', 'attachment', 'attachment_id', 'subpost', 'subpost_id', 'preview', 'robots',
    'favicon', 'taxonomy', 'term', 'cpage', 'post_type', 'embed', 'random', 'book');
add_rewrite_rule('shelf/([^/]+)/?$', 'index.php?book=$matches[1]&secret=1', 'top');
flush_rewrite_rules(false);
return true;
"#;

fn url_to_postid_checks(php: &Php, container: &Container) {
    let loaded = eval(php, &reference_functions());
    check(
        "reference_functions_load",
        matches!(loaded, Ok(Value::Bool(true))),
        &loaded,
    );
    let stubs = eval(php, URL_TO_POSTID_STUBS);
    check(
        "url_to_postid_stubs_load",
        matches!(stubs, Ok(Value::Bool(true))),
        &stubs,
    );
    yes(
        php,
        "url_to_postid_and_numeric_slugs_exist",
        "return function_exists('url_to_postid') && function_exists('wp_resolve_numeric_slug_conflicts');",
    );
    yes(
        php,
        "url_to_postid_matches_wordpress_call_for_call",
        r#"$urls = array('https://example.test/hello-world/', 'https://example.test/about/', 'http://example.test/about/?x=1#y',
            'https://www.example.test/hello-world/', 'https://other.test/hello-world/', 'https://example.test/?p=7',
            'https://example.test/?page_id=0&p=2', 'https://example.test/2015/', 'https://example.test/2015/2/',
            'https://example.test/nothing/', 'https://example.test/index.php/about/', '/hello-world/', 'https://example.test',
            'https://example.test/shelf/my-book/', "https://example.test/it's/", 'https://example.test/caf%C3%A9/', '');
        foreach ($urls as $url) {
            $GLOBALS['stub_calls'] = array();
            $expected = speedyspec_reference_url_to_postid($url);
            $expected_calls = $GLOBALS['stub_calls'];
            $GLOBALS['stub_calls'] = array();
            $actual = url_to_postid($url);
            if ($expected !== $actual || $expected_calls !== $GLOBALS['stub_calls']) {
                return array($url, $expected, $actual, $expected_calls, $GLOBALS['stub_calls']);
            }
        }
        return true;"#,
    );
    yes(
        php,
        "url_to_postid_resolves_a_custom_post_types_query_var",
        "$GLOBALS['stub_calls'] = array(); return 60 === url_to_postid('https://example.test/shelf/my-book/')
            && array('WP_Query', array('book' => 'my-book', 'post_type' => 'book', 'name' => 'my-book')) === end($GLOBALS['stub_calls']);",
    );
    yes(
        php,
        "url_to_postid_filter_runs_first",
        r#"$to_hello = function ($url) { return 'https://example.test/hello-world/'; };
        add_filter('url_to_postid', $to_hello);
        $id = url_to_postid('https://other.test/elsewhere/');
        remove_filter('url_to_postid', $to_hello);
        return 1 === $id;"#,
    );
    yes(
        php,
        "url_to_postid_rethrows_wp_query_exception",
        r#"try { url_to_postid('https://example.test/explode/'); return 'no exception'; }
        catch (DomainException $e) { return 'WP_Query threw' === $e->getMessage(); }"#,
    );
    yes(
        php,
        "url_to_postid_rethrows_home_url_filter_exception",
        r#"$thrown = new LogicException('home_url');
        $throw = function () use ($thrown) { throw $thrown; };
        add_filter('home_url', $throw);
        try { url_to_postid('https://example.test/about/'); $caught = null; } catch (Throwable $e) { $caught = $e; }
        remove_filter('home_url', $throw);
        return $caught === $thrown;"#,
    );
    yes(
        php,
        "url_to_postid_reads_wp_rewrite_only_at_the_rules",
        r#"$saved = $GLOBALS['wp_rewrite'];
        unset($GLOBALS['wp_rewrite']);
        try {
            $foreign = url_to_postid('https://other.test/hello-world/');
            $p = url_to_postid('https://example.test/?p=5');
            try { url_to_postid('https://example.test/hello-world/'); $caught = null; } catch (Throwable $e) { $caught = $e; }
        } finally {
            $GLOBALS['wp_rewrite'] = $saved;
        }
        if (!$caught instanceof Error || 'Call to a member function wp_rewrite_rules() on null' !== $caught->getMessage()) {
            return array('caught', $caught ? get_class($caught) . ': ' . $caught->getMessage() : null);
        }
        return 0 === $foreign && 5 === $p ? true : array($foreign, $p);"#,
    );
    yes(
        php,
        "url_to_postid_dispatches_to_a_wp_rewrite_subclass",
        r#"$saved = $GLOBALS['wp_rewrite'];
        $GLOBALS['wp_rewrite'] = new class extends WP_Rewrite {
            public function wp_rewrite_rules() { return array('custom/([^/]+)/?$' => 'index.php?p=$matches[1]'); }
        };
        $GLOBALS['wp_rewrite']->init();
        $GLOBALS['stub_calls'] = array();
        try { $id = url_to_postid('https://example.test/custom/9/'); } finally { $GLOBALS['wp_rewrite'] = $saved; }
        $query = end($GLOBALS['stub_calls']);
        return array('WP_Query', array('p' => '9')) === $query ? true : array($id, $query);"#,
    );
    yes(
        php,
        "url_to_postid_keeps_a_filters_wp_rewrite_write",
        r#"$before = $GLOBALS['wp_rewrite']->index;
        $write = function ($url) { $GLOBALS['wp_rewrite']->index = 'x'; return $url; };
        add_filter('url_to_postid', $write);
        // No rules loaded yet: wp_rewrite_rules() loads them, so the object changes during the call.
        $GLOBALS['wp_rewrite']->rules = null;
        url_to_postid('https://example.test/hello-world/');
        remove_filter('url_to_postid', $write);
        $after = $GLOBALS['wp_rewrite']->index;
        $GLOBALS['wp_rewrite']->index = $before;
        return 'x' === $after ? true : $after;"#,
    );
    let bound = container
        .make_port::<dyn Rewrite>(keys::REWRITE)
        .map_err(|err| err.to_string())
        .and_then(|rewrite| {
            rewrite
                .url_to_postid("https://example.test/?p=5")
                .map_err(|err| err.message)
        });
    check(
        "rewrite_contract_is_bound_in_the_container",
        bound == Ok(5),
        &bound,
    );
    yes(
        php,
        "numeric_slug_conflicts_match_wordpress",
        r#"$cases = array(array('year' => '2015'), array('year' => 2015, 'monthnum' => null), array('year' => '2015', 'monthnum' => '2'),
            array('year' => '2015', 'monthnum' => '3'), array('feed' => 'rss', 'year' => '2015', 'page' => 3, 7 => 'x'),
            array('name' => 'x'), array('monthnum' => 1, 'day' => 15), array('year' => '2016'), array('year' => false, 'monthnum' => '2'),
            'not-an-array', null, array());
        foreach ($cases as $vars) {
            $expected = @speedyspec_reference_wp_resolve_numeric_slug_conflicts($vars);
            $actual = @wp_resolve_numeric_slug_conflicts($vars);
            if ($expected !== $actual) { return array($vars, $expected, $actual); }
        }
        return array() === wp_resolve_numeric_slug_conflicts();"#,
    );
    // Rules no Rust engine compiles (a lookbehind, a possessive quantifier, `\K`) reach url_to_postid() through
    // PCRE: the same IDs and the same calls as WordPress's own function.
    yes(
        php,
        "url_to_postid_matches_wordpress_over_pcre_only_rules",
        r#"$saved = $GLOBALS['wp_rewrite'];
        $GLOBALS['wp_rewrite'] = new class extends WP_Rewrite {
            public function wp_rewrite_rules() {
                return array('(?<=x)never/?$' => 'index.php?p=1', 'look(?<=k)/([0-9]+)/?$' => 'index.php?p=$matches[1]',
                    'pos(\d++)/?$' => 'index.php?p=$matches[1]', 'key\K/([0-9]+)/?$' => 'index.php?p=$matches[1]');
            }
        };
        $GLOBALS['wp_rewrite']->init();
        try {
            foreach (array('https://example.test/look/9/', 'https://example.test/pos12/', 'https://example.test/key/4/',
                'https://example.test/never/') as $url) {
                $GLOBALS['stub_calls'] = array();
                $expected = speedyspec_reference_url_to_postid($url);
                $expected_calls = $GLOBALS['stub_calls'];
                $GLOBALS['stub_calls'] = array();
                $actual = url_to_postid($url);
                if ($expected !== $actual || $expected_calls !== $GLOBALS['stub_calls']) {
                    return array($url, $expected, $actual, $expected_calls, $GLOBALS['stub_calls']);
                }
            }
        } finally {
            $GLOBALS['wp_rewrite'] = $saved;
        }
        return true;"#,
    );
    // The native goes through the bound `ResolveNumericSlugConflicts` query (a replaceable integration point), and
    // applies its answer to the array as given. Last: it rebinds the query.
    bind_query_handler::<ResolveNumericSlugConflicts>(container, |_, _| Ok(Rc::new(FixedSlugs)));
    yes(
        php,
        "numeric_slug_conflicts_dispatch_through_the_bound_query",
        r#"$r = wp_resolve_numeric_slug_conflicts(array('year' => 2015, 'x' => 7));
        return array('x' => 7, 'page' => 4, 'name' => 'bound') === $r ? true : $r;"#,
    );
}

/// A `ResolveNumericSlugConflicts` handler bound in place of the service's.
struct FixedSlugs;

impl QueryHandler<ResolveNumericSlugConflicts> for FixedSlugs {
    fn handle(
        &self,
        _: ResolveNumericSlugConflicts,
    ) -> Result<Option<NumericSlugResolution>, RewriteError> {
        Ok(Some(NumericSlugResolution {
            page: 4,
            name: "bound".into(),
        }))
    }
}

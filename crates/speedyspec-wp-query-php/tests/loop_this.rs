//! `WP_Query`'s loop, postdata, conditional and magic natives, the query.php and post.php natives, and `$this`, both
//! ways: a subclass's override runs where WordPress 7.2-RC2 calls `$this->…`, a hook given `$this` sees the live
//! state and its changes reach the rest of the loop, a callback reading the globals sees and keeps what it sees, the
//! magic methods answer from outside, each masked native maps only its mask, `parse_query( array )` makes only the
//! crossings references need, the query.php functions answer without `$wp_query`, and a PHP exception inside the
//! `get_posts()` family comes out as the same object.
//!
//! The natives are called on objects of stock WordPress's own `WP_Query` (and subclasses of it), which the prepared
//! release still declares; most cases also run stock's own method or function and compare. Each case runs in a
//! fresh request over compat/query-run/setup.php (WordPress's functions, the seed, the taxonomies, post types and
//! statuses) with the area booted. Needs MySQL (`SPEEDYSPEC_TEST_MYSQL_URL`, database `<database>_query_loop_this`).

mod support;

use speedyspec_php::Php;
use speedyspec_php_ext::Value;

/// The natives' namespace, imported in each case.
const USE: &str = "use SpeedySpec\\WpQuery\\Native as N;";

/// The subclass the override cases use: each override marks its call, then runs WordPress's own body.
const MARKED: &str = r#"
class Speedyspec_Loop_Marked extends WP_Query {
    public $marks = array();
    public function next_post() { $this->marks[] = 'next_post'; return parent::next_post(); }
    public function rewind_posts() { $this->marks[] = 'rewind_posts'; parent::rewind_posts(); }
    public function next_comment() { $this->marks[] = 'next_comment'; return parent::next_comment(); }
    public function rewind_comments() { $this->marks[] = 'rewind_comments'; parent::rewind_comments(); }
    public function setup_postdata($post) { $this->marks[] = 'setup_postdata'; return parent::setup_postdata($post); }
    public function generate_postdata($post) {
        $this->marks[] = 'generate_postdata';
        return parent::generate_postdata($post);
    }
    public function get($query_var, $default_value = '') {
        $this->marks[] = 'get:' . (is_scalar($query_var) ? $query_var : gettype($query_var));
        return parent::get($query_var, $default_value);
    }
    public function is_page($page = '') { $this->marks[] = 'is_page'; return parent::is_page($page); }
    public function is_single($post = '') { $this->marks[] = 'is_single'; return parent::is_single($post); }
    public function is_feed($feeds = '') { $this->marks[] = 'is_feed'; return parent::is_feed($feeds); }
    public function is_home() { $this->marks[] = 'is_home'; return parent::is_home(); }
    public function get_queried_object() { $this->marks[] = 'get_queried_object'; return parent::get_queried_object(); }
    public function get_queried_object_id() {
        $this->marks[] = 'get_queried_object_id';
        return parent::get_queried_object_id();
    }
    public function query($query) { $this->marks[] = 'query'; return parent::query($query); }
    public function have_posts() { $this->marks[] = 'have_posts'; return parent::have_posts(); }
    public function the_post() { $this->marks[] = 'the_post'; parent::the_post(); }
    public function reset_postdata() { $this->marks[] = 'reset_postdata'; parent::reset_postdata(); }
}

/** The paths where `$a` and `$b` differ, with both values, for a failure's report. */
function speedyspec_diff($a, $b, $path = '') {
    if (is_array($a) && is_array($b)) {
        $out = array();
        foreach (array_unique(array_merge(array_keys($a), array_keys($b))) as $k) {
            $out = array_merge($out, speedyspec_diff($a[$k] ?? '(missing)', $b[$k] ?? '(missing)', "$path/$k"));
        }
        return $out;
    }
    return $a === $b ? array() : array($path => array($a, $b));
}

/** `$q->$method( ...$args )` on the stock side, `N\query_<method>( $q, ...$args )` on the native side. */
function speedyspec_call($side, $q, $method, ...$args) {
    if ('stock' === $side) {
        return $q->$method(...$args);
    }
    // The shim's method is what a subclass overrides: a direct call of an overridden method marks it, as the
    // override would before its parent::, which is the native.
    if ($q instanceof Speedyspec_Loop_Marked && in_array($method, array('next_post', 'rewind_posts', 'next_comment',
        'rewind_comments', 'setup_postdata', 'generate_postdata', 'is_page', 'is_single', 'is_feed', 'is_home',
        'get_queried_object', 'get_queried_object_id', 'have_posts', 'the_post', 'reset_postdata'), true)) {
        $q->marks[] = $method;
    }
    $native = 'SpeedySpec\\WpQuery\\Native\\query_' . $method;
    return $native($q, ...$args);
}

/** Clears the loop's globals, as a fresh request has them. */
function speedyspec_clear_globals() {
    foreach (array('post', 'id', 'authordata', 'currentday', 'currentmonth', 'page', 'pages', 'multipage', 'more',
        'numpages', 'comment') as $name) {
        unset($GLOBALS[$name]);
    }
}

/** `generate_postdata()`'s answer as plain data: the author by ID. */
function speedyspec_elements($elements) {
    if (is_array($elements) && isset($elements['authordata']->ID)) {
        $elements['authordata'] = $elements['authordata']->ID;
    }
    return $elements;
}

/** The postdata globals, as plain data. */
function speedyspec_globals() {
    $out = array();
    foreach (array('id', 'currentday', 'currentmonth', 'page', 'pages', 'multipage', 'more', 'numpages') as $name) {
        $out[$name] = $GLOBALS[$name] ?? '(unset)';
    }
    $out['post'] = isset($GLOBALS['post']->ID) ? $GLOBALS['post']->ID : ($GLOBALS['post'] ?? '(unset)');
    $out['authordata'] = isset($GLOBALS['authordata']->ID) ? $GLOBALS['authordata']->ID : ($GLOBALS['authordata'] ?? '(unset)');
    $out['comment'] = isset($GLOBALS['comment']->comment_ID) ? $GLOBALS['comment']->comment_ID : ($GLOBALS['comment'] ?? '(unset)');
    return $out;
}

/** A query's loop properties, as plain data. */
function speedyspec_cursor($q) {
    return array($q->current_post, $q->in_the_loop, $q->before_loop, isset($q->post->ID) ? $q->post->ID : $q->post,
        $q->current_comment, isset($q->comment->comment_ID) ? $q->comment->comment_ID : $q->comment);
}
"#;

/// Runs `code` in a fresh request over the query-run setup and [`MARKED`]; passes when it returns `true`.
fn case(php: &Php, setup: &str, failures: &mut usize, name: &str, code: &str) {
    let code = format!("{USE}\n{MARKED}\n{code}");
    support::yes(php, setup, failures, name, &code);
}

/// Runs `prepare` then `code` in a fresh request; what `counter` counted across `code` alone.
fn counted<T>(
    php: &Php,
    setup: &str,
    prepare: &str,
    code: &str,
    counter: impl Fn() -> T,
) -> Result<(T, T), String> {
    php.restart_request().map_err(|e| e.to_string())?;
    php.eval("speedyspec://loop-this/setup", setup)
        .map_err(|e| e.to_string())?;
    php.eval(
        "speedyspec://loop-this/prepare",
        &format!("{USE}\n{MARKED}\n{prepare}\nreturn true;"),
    )
    .map_err(|e| e.to_string())?;
    let before = counter();
    let ran = php.eval(
        "speedyspec://loop-this/counted",
        &format!("{USE}\n{code}\nreturn true;"),
    );
    let after = counter();
    match ran {
        Ok(Value::Bool(true)) => Ok((before, after)),
        other => Err(format!("{other:?}")),
    }
}

/// The names `names` read or wrote that `mask` does not list.
fn outside(names: &[String], mask: &[&str]) -> Vec<String> {
    let mut out: Vec<String> = names
        .iter()
        .filter(|n| !mask.contains(&n.as_str()))
        .cloned()
        .collect();
    out.sort();
    out.dedup();
    out
}

fn main() {
    let Some(url) = support::mysql("query_loop_this") else {
        return;
    };
    let booted = support::boot_stock_class(&url);
    let root = support::prepared_stock();
    let setup = support::setup_code("query-run", &root, false);
    let php = &booted.php;
    let mut failures = 0;

    case(
        php,
        &setup,
        &mut failures,
        "subclass_loop_overrides",
        r#"
        update_option('sticky_posts', array());
        update_option('show_on_front', 'page');
        update_option('page_on_front', 2);
        update_option('wp_page_for_privacy_policy', 12);
        $run = static function ($side) {
            speedyspec_clear_globals();
            $q = new Speedyspec_Loop_Marked();
            $q->query(array('posts_per_page' => 3, 'post_type' => 'post', 'orderby' => 'ID', 'order' => 'ASC'));
            $q->is_single = true;
            $q->queried_object = $q->posts[0];
            $q->queried_object_id = $q->posts[0]->ID;
            $q->comments = array(get_comment(1), get_comment(2));
            $q->comment_count = 2;
            $q->marks = array();
            $GLOBALS['wp_query'] = $q;
            $out = array();
            while (speedyspec_call($side, $q, 'have_posts')) {
                speedyspec_call($side, $q, 'the_post');
                $out[] = array(speedyspec_cursor($q), speedyspec_globals());
            }
            $out[] = speedyspec_cursor($q);
            while (speedyspec_call($side, $q, 'have_comments')) {
                speedyspec_call($side, $q, 'the_comment');
                $out[] = speedyspec_cursor($q);
            }
            $out[] = speedyspec_cursor($q);
            foreach (array(array('is_front_page'), array('is_privacy_policy'), array('is_page', 2),
                array('is_single', $q->posts[0]->ID), array('is_single', 'hello-world'), array('is_feed', 'rss2'),
                array('is_singular', 'post'), array('is_attachment'), array('is_author', 1), array('is_category', 1),
                array('is_tag', 'tag-a'), array('is_tax', 'category'), array('is_post_type_archive', 'post'),
                array('is_comments_popup')) as $call) {
                $method = array_shift($call);
                $out[] = array($method, @speedyspec_call($side, $q, $method, ...$call));
            }
            // With the posts on the front, is_front_page() asks $this->is_home().
            update_option('show_on_front', 'posts');
            $out[] = array('is_front_page/posts', speedyspec_call($side, $q, 'is_front_page'));
            update_option('show_on_front', 'page');
            $out[] = speedyspec_call($side, $q, 'setup_postdata', $q->posts[1]);
            $out[] = speedyspec_globals();
            $out[] = speedyspec_elements(speedyspec_call($side, $q, 'generate_postdata', $q->posts[2]));
            speedyspec_call($side, $q, 'reset_postdata');
            $out[] = speedyspec_globals();
            // generate_postdata()'s global get_queried_object_id(): another query in $wp_query, a subclass's object.
            $other = new Speedyspec_Loop_Marked();
            $other->marks = array();
            $GLOBALS['wp_query'] = $other;
            $out[] = speedyspec_elements(speedyspec_call($side, $q, 'generate_postdata', $q->posts[0]));
            $out[] = $other->marks;
            // __construct() calls $this->query().
            if ('stock' === $side) {
                $made = new Speedyspec_Loop_Marked(array('p' => 1));
            } else {
                $made = (new ReflectionClass('Speedyspec_Loop_Marked'))->newInstanceWithoutConstructor();
                N\query_construct($made, array('p' => 1));
            }
            $out[] = array($made->marks, $made->post_count, $made->request);
            return array($out, $q->marks);
        };
        $stock = $run('stock');
        $native = $run('native');
        $wanted = array('next_post', 'rewind_posts', 'next_comment', 'rewind_comments', 'setup_postdata',
            'generate_postdata', 'get:page', 'is_page', 'is_single', 'is_feed', 'is_home', 'get_queried_object',
            'get_queried_object_id');
        $missing = array_values(array_diff($wanted, $native[1]));
        $ok = $stock === $native && array() === $missing;
        return $ok ?: var_export(array(speedyspec_diff($stock, $native), $missing, $native[1]), true);
        "#,
    );

    case(
        php,
        &setup,
        &mut failures,
        "hooks_see_and_change_live_state_loop",
        r#"
        update_option('sticky_posts', array());
        $GLOBALS['seen'] = array();
        function speedyspec_loop_start($q) {
            $GLOBALS['seen'][] = array('loop_start', $q->current_post, $q->in_the_loop, $q->before_loop);
            $q->post_count = 1;
            $q->found_posts = 99;
        }
        function speedyspec_the_post_seen($post, $q) {
            $GLOBALS['seen'][] = array('the_post', $post->ID, $q->in_the_loop, $q->current_post, $q->found_posts);
        }
        function speedyspec_loop_end($q) {
            $GLOBALS['seen'][] = array('loop_end', $q->current_post, $q->post_count);
        }
        add_action('loop_start', 'speedyspec_loop_start');
        add_action('the_post', 'speedyspec_the_post_seen', 10, 2);
        add_action('loop_end', 'speedyspec_loop_end');
        $out = array();
        foreach (array('stock', 'native') as $side) {
            $GLOBALS['seen'] = array();
            $q = new WP_Query(array('posts_per_page' => 3, 'post_type' => 'post'));
            $GLOBALS['wp_query'] = $q;
            $ids = array();
            while (speedyspec_call($side, $q, 'have_posts')) {
                speedyspec_call($side, $q, 'the_post');
                $ids[] = $GLOBALS['post']->ID;
            }
            $out[$side] = array($ids, $GLOBALS['seen'], speedyspec_cursor($q), $q->post_count, $q->found_posts);
        }
        $ok = $out['stock'] === $out['native'] && 1 === count($out['native'][0])
            && true === $out['native'][1][1][2] && 99 === $out['native'][4];
        return $ok ?: var_export(array(speedyspec_diff($out['stock'], $out['native']), $out['native']), true);
        "#,
    );

    case(
        php,
        &setup,
        &mut failures,
        "global_postdata_readers",
        r#"
        update_option('sticky_posts', array());
        $GLOBALS['seen'] = array();
        /** Reads the global query and the postdata globals, and marks both. */
        function speedyspec_global_reader($value) {
            $q = $GLOBALS['wp_query'] ?? null;
            if (!$q instanceof WP_Query) {
                return $value;
            }
            $GLOBALS['seen'][] = array(current_filter(), $q->current_post, $q->in_the_loop,
                $GLOBALS['id'] ?? '(unset)', isset($GLOBALS['post']->ID) ? $GLOBALS['post']->ID : null);
            $q->query_vars['global_mark'] = current_filter();
            $q->max_num_comment_pages = 7;
            return $value;
        }
        $out = array();
        foreach (array('stock', 'native') as $side) {
            speedyspec_clear_globals();
            wp_cache_flush();
            $q = new WP_Query(array('posts_per_page' => 2, 'post_type' => 'post', 'fields' => 'ids'));
            $GLOBALS['wp_query'] = $q;
            $GLOBALS['seen'] = array();
            add_filter('content_pagination', 'speedyspec_global_reader');
            add_filter('query', 'speedyspec_global_reader');
            while (speedyspec_call($side, $q, 'have_posts')) {
                speedyspec_call($side, $q, 'the_post');
            }
            remove_filter('content_pagination', 'speedyspec_global_reader');
            remove_filter('query', 'speedyspec_global_reader');
            $out[$side] = array($GLOBALS['seen'], $q->query_vars['global_mark'] ?? null, $q->max_num_comment_pages,
                speedyspec_cursor($q), speedyspec_globals());
        }
        $ok = $out['stock'] === $out['native'] && array() !== $out['native'][0]
            && 'content_pagination' === $out['native'][1] && 7 === $out['native'][2];
        return $ok ?: var_export(array(speedyspec_diff($out['stock'], $out['native']), $out['native']), true);
        "#,
    );

    case(
        php,
        &setup,
        &mut failures,
        "magic_from_outside",
        r#"
        $out = array();
        foreach (array('stock', 'native') as $side) {
            $q = new WP_Query(array('p' => 1));
            $read = 'stock' === $side
                ? array($q->query_vars_hash, isset($q->query_vars_changed), isset($q->stopwords), $q->stopwords ?? 'x',
                    $q->init_query_flags(), $q->no_such_method(1), $q->is_single)
                : array(N\query_magic_get($q, 'query_vars_hash'), N\query_magic_isset($q, 'query_vars_changed'),
                    N\query_magic_isset($q, 'stopwords'), N\query_magic_get($q, 'stopwords') ?? 'x',
                    N\query_magic_call($q, 'init_query_flags', array()), N\query_magic_call($q, 'no_such_method', array(1)),
                    $q->is_single);
            // A plugin that changes compat_fields changes what __get() and __isset() answer.
            (\Closure::bind(static function ($q) { $q->compat_fields = array('query_vars_changed'); }, null, WP_Query::class))($q);
            $read[] = 'stock' === $side
                ? array($q->query_vars_hash, isset($q->query_vars_hash), isset($q->query_vars_changed))
                : array(N\query_magic_get($q, 'query_vars_hash'), N\query_magic_isset($q, 'query_vars_hash'),
                    N\query_magic_isset($q, 'query_vars_changed'));
            $vars = array('cat' => '', 'category_name' => 'cat-a');
            $tax = 'stock' === $side
                ? $q->parse_tax_query($vars)
                : N\query_magic_call($q, 'parse_tax_query', array($vars));
            $read[] = array($tax, is_object($q->tax_query) ? count($q->tax_query->queries) : null);
            $out[$side] = $read;
        }
        $ok = $out['stock'] === $out['native'] && is_string($out['native'][0]) && 32 === strlen($out['native'][0])
            && false === $out['native'][5] && false === $out['native'][6];
        return $ok ?: var_export(array(speedyspec_diff($out['stock'], $out['native']), $out), true);
        "#,
    );

    // masked_reads_are_counted: each masked native reads and writes only the properties its mask lists.
    let prepare = "update_option('sticky_posts', array()); \
        $q = new WP_Query(array('posts_per_page' => 3, 'post_type' => 'page')); \
        $GLOBALS['wp_query'] = $q; $GLOBALS['speedyspec_q'] = $q;";
    let masks: [(&str, &str, &[&str]); 3] = [
        (
            "have_posts",
            "N\\query_have_posts($GLOBALS['speedyspec_q']);",
            speedyspec_wp_query::fields::HAVE_POSTS_FIELDS,
        ),
        (
            "the_post",
            "N\\query_the_post($GLOBALS['speedyspec_q']);",
            speedyspec_wp_query::fields::THE_POST_FIELDS,
        ),
        (
            "is_page(2)",
            "N\\query_is_page($GLOBALS['speedyspec_q'], 2);",
            speedyspec_wp_query::fields::IS_PAGE_FIELDS,
        ),
    ];
    let mut masked_ok = true;
    for (name, code, mask) in masks {
        let names = counted(php, &setup, prepare, code, || {
            (
                speedyspec_wp_query_php::field_names(),
                speedyspec_wp_query_php::sync_counts(),
            )
        });
        let ((read, written), names) = match names {
            Ok((before, after)) => (after.0, Ok((before.1, after.1))),
            Err(e) => ((Vec::new(), Vec::new()), Err(e)),
        };
        let read_out = outside(&read, mask);
        let written_out = outside(&written, mask);
        let mut distinct = read.clone();
        distinct.sort();
        distinct.dedup();
        println!(
            "masked_reads_are_counted: {name}: {} names read ({} distinct), {} written, (reads, writes) {:?}",
            read.len(),
            distinct.len(),
            written.len(),
            names.as_ref().map(|(b, a)| (a.0 - b.0, a.1 - b.1)),
        );
        if names.is_err() || !read_out.is_empty() || !written_out.is_empty() || read.is_empty() {
            eprintln!(
                "masked_reads_are_counted: {name}: {names:?}, read outside {read_out:?}, written outside {written_out:?}"
            );
            masked_ok = false;
        }
    }
    support::check(&mut failures, "masked_reads_are_counted", masked_ok, ());

    // parse_array_crossings_are_counted: the calls from Rust into PHP of `parse_query( array( … ) )`, after a
    // first parse warmed the request (the functions it asks about are known declared from then on).
    let parse_calls = counted(
        php,
        &setup,
        "N\\query_parse_query(new WP_Query(), array('p' => 2)); $GLOBALS['speedyspec_q'] = new WP_Query();",
        "N\\query_parse_query($GLOBALS['speedyspec_q'], array('p' => 1, 'post_type' => 'post', 'posts_per_page' => 3));",
        speedyspec_wp_query_php::php_calls,
    );
    let listed = parse_calls.map(|(_, after)| after);
    println!(
        "parse_array_crossings_are_counted: {:?} crossings: {listed:?}",
        listed.as_ref().map(Vec::len)
    );
    support::check(
        &mut failures,
        "parse_array_crossings_are_counted",
        listed.as_ref().map(Vec::len) == Ok(PARSE_ARRAY_CROSSINGS),
        &listed,
    );

    case(
        php,
        &setup,
        &mut failures,
        "query_functions_without_global",
        r#"
        $GLOBALS['notices'] = array();
        $GLOBALS['gettext_seen'] = array();
        function speedyspec_notice($function, $message, $version) {
            $GLOBALS['notices'][] = array($function, $message, $version);
        }
        function speedyspec_gettext($translation, $text) {
            if (str_starts_with($text, 'Conditional query tags')) {
                $GLOBALS['gettext_seen'][] = array_key_exists('wp_query', $GLOBALS) ? gettype($GLOBALS['wp_query']) : 'unset';
                return 'Translated: ' . $translation;
            }
            return $translation;
        }
        add_action('doing_it_wrong_run', 'speedyspec_notice', 10, 3);
        add_filter('doing_it_wrong_trigger_error', '__return_false');
        add_filter('gettext', 'speedyspec_gettext', 10, 2);
        $functions = array('is_archive', 'is_post_type_archive', 'is_attachment', 'is_author', 'is_category', 'is_tag',
            'is_tax', 'is_date', 'is_day', 'is_feed', 'is_comment_feed', 'is_front_page', 'is_home',
            'is_privacy_policy', 'is_month', 'is_page', 'is_paged', 'is_preview', 'is_robots', 'is_favicon',
            'is_sitemap', 'is_random', 'is_search', 'is_single', 'is_singular', 'is_time', 'is_trackback', 'is_year',
            'is_404', 'is_embed', 'is_main_query');
        $out = array();
        foreach (array('stock', 'native') as $side) {
            $GLOBALS['notices'] = array();
            $GLOBALS['gettext_seen'] = array();
            $answers = array();
            foreach ($functions as $function) {
                unset($GLOBALS['wp_query']);
                $answers[$function] = 'stock' === $side ? $function() : ('SpeedySpec\\WpQuery\\Native\\' . $function)();
            }
            $loop = array();
            foreach (array('have_posts', 'in_the_loop', 'rewind_posts', 'the_post', 'have_comments', 'the_comment') as $function) {
                unset($GLOBALS['wp_query']);
                $loop[$function] = 'stock' === $side ? $function() : ('SpeedySpec\\WpQuery\\Native\\' . $function)();
            }
            $loop['global'] = array_key_exists('wp_query', $GLOBALS) ? gettype($GLOBALS['wp_query']) : 'unset';
            $out[$side] = array($answers, $GLOBALS['notices'], $GLOBALS['gettext_seen'], $loop);
        }
        $all_false = array() === array_filter($out['native'][0], static fn ($a) => false !== $a);
        $translated = 31 === count($out['native'][1])
            && str_starts_with($out['native'][1][0][1], 'Translated: ')
            && 'is_random' === $out['native'][1][21][0] && '7.2.0' === $out['native'][1][21][2];
        $ok = $out['stock'] === $out['native'] && $all_false && $translated;
        return $ok ?: var_export(array(speedyspec_diff($out['stock'], $out['native']), $out['native']), true);
        "#,
    );

    case(
        php,
        &setup,
        &mut failures,
        "query_functions_dispatch",
        r#"
        function speedyspec_main_in_pre_get_posts($q) {
            $GLOBALS['speedyspec_main'][] = ($GLOBALS['speedyspec_f'])('is_main_query');
        }
        update_option('sticky_posts', array());
        update_option('show_on_front', 'posts');
        $out = array();
        foreach (array('stock', 'native') as $side) {
            $f = static fn ($name, ...$args) => 'stock' === $side ? $name(...$args) : ('SpeedySpec\\WpQuery\\Native\\' . $name)(...$args);
            $answers = array();
            // An exact WP_Query.
            $GLOBALS['wp_the_query'] = new WP_Query();
            $GLOBALS['wp_query'] = $GLOBALS['wp_the_query'];
            $answers[] = array_map(static fn ($p) => $p->ID, $f('query_posts', array('p' => 1)));
            $answers[] = array($f('is_single'), $f('is_home'), $f('is_front_page'), $f('is_single', 1),
                $f('is_singular', 'post'), $f('get_query_var', 'p'), $f('get_query_var', 'nope', 'dflt'),
                $f('get_queried_object_id'), $f('is_main_query'), $f('in_the_loop'));
            $f('set_query_var', 'speedyspec', array(1, 2));
            $answers[] = $GLOBALS['wp_query']->query_vars['speedyspec'];
            $ids = array();
            while ($f('have_posts')) {
                $f('the_post');
                $ids[] = $GLOBALS['post']->ID;
            }
            $answers[] = array($ids, $f('in_the_loop'));
            $f('rewind_posts');
            $answers[] = $GLOBALS['wp_query']->current_post;
            $answers[] = $f('setup_postdata', get_post(2));
            $answers[] = array_keys($f('generate_postdata', get_post(3)) ?: array());
            $f('wp_reset_query');
            $answers[] = array($GLOBALS['wp_query'] === $GLOBALS['wp_the_query'], isset($GLOBALS['post']->ID) ? $GLOBALS['post']->ID : null);
            // A subclass: its overrides run.
            $sub = new Speedyspec_Loop_Marked(array('p' => 1));
            $sub->marks = array();
            $GLOBALS['wp_query'] = $sub;
            $answers[] = array($f('is_home'), $f('is_page', 2), $f('get_query_var', 'p'), $f('get_queried_object_id'));
            $f('the_post');
            $answers[] = $sub->marks;
            // An object of another class, and a value that is no object.
            $GLOBALS['wp_query'] = new stdClass();
            try { $answers[] = $f('is_home'); } catch (Throwable $e) { $answers[] = array(get_class($e), $e->getMessage()); }
            $GLOBALS['wp_query'] = 5;
            try { $answers[] = $f('is_page', 2); } catch (Throwable $e) { $answers[] = array(get_class($e), $e->getMessage()); }
            try { $answers[] = $f('get_query_var', 'p'); } catch (Throwable $e) { $answers[] = array(get_class($e), $e->getMessage()); }
            $answers[] = $f('setup_postdata', get_post(2));
            // A queried object a plugin set is the one the conditionals read (the mask maps it).
            $page = new WP_Query(array('page_id' => 2));
            $page->queried_object = get_post(3);
            $page->queried_object_id = 3;
            $GLOBALS['wp_query'] = $page;
            $answers[] = array($f('is_page', 3), $f('is_page', 2), $f('is_singular', 'page'),
                $f('get_queried_object_id'));
            // is_main_query() inside pre_get_posts raises its notice.
            $GLOBALS['speedyspec_main'] = array();
            $GLOBALS['speedyspec_f'] = $f;
            $GLOBALS['wp_query'] = $GLOBALS['wp_the_query'];
            $notices = array();
            $record = static function ($function, $message, $version) use (&$notices) {
                $notices[] = array($function, $message, $version);
            };
            add_action('doing_it_wrong_run', $record, 10, 3);
            add_filter('doing_it_wrong_trigger_error', '__return_false');
            add_action('pre_get_posts', 'speedyspec_main_in_pre_get_posts');
            new WP_Query(array('p' => 1));
            remove_action('pre_get_posts', 'speedyspec_main_in_pre_get_posts');
            remove_action('doing_it_wrong_run', $record, 10);
            $answers[] = array($GLOBALS['speedyspec_main'], $notices);
            $out[$side] = $answers;
        }
        $ok = $out['stock'] === $out['native'] && 3 === $out['native'][14][3]
            && 1 === count($out['native'][15][1]) && 'is_main_query' === $out['native'][15][1][0][0];
        return $ok ?: var_export(array(speedyspec_diff($out['stock'], $out['native']), $out['native']), true);
        "#,
    );

    case(
        php,
        &setup,
        &mut failures,
        "family_exception_identity",
        r#"
        update_option('sticky_posts', array());
        $GLOBALS['speedyspec_thrown'] = null;
        function speedyspec_throw_query($q) {
            $GLOBALS['speedyspec_thrown'] = new RuntimeException('from pre_get_posts');
            throw $GLOBALS['speedyspec_thrown'];
        }
        function speedyspec_throw_pages($pages) {
            $GLOBALS['speedyspec_thrown'] = new DomainException('from get_pages');
            throw $GLOBALS['speedyspec_thrown'];
        }
        $calls = array(
            'get_posts' => array(array('post_type' => 'post')),
            'get_children' => array(array('post_parent' => 2)),
            'get_pages' => array(array('child_of' => 0)),
            'wp_get_recent_posts' => array(array('numberposts' => 2)),
        );
        $out = array();
        foreach (array('pre_get_posts' => 'speedyspec_throw_query', 'get_pages' => 'speedyspec_throw_pages') as $hook => $callback) {
            add_filter($hook, $callback);
            foreach ($calls as $function => $args) {
                if ('get_pages' === $hook && 'get_pages' !== $function) {
                    continue;
                }
                $GLOBALS['speedyspec_thrown'] = null;
                try {
                    ('SpeedySpec\\WpQuery\\Native\\' . $function)(...$args);
                    $out["$hook/$function"] = 'no throw';
                } catch (Throwable $e) {
                    $out["$hook/$function"] = $e === $GLOBALS['speedyspec_thrown'] ? 'same' : array(get_class($e), $e->getMessage());
                }
                // Nothing stays kept: the next native answers.
                try {
                    $left = N\query_get_queried_object_id(new WP_Query());
                    $out["$hook/$function/after"] = $left;
                } catch (Throwable $e) {
                    $out["$hook/$function/after"] = array(get_class($e), $e->getMessage());
                }
            }
            remove_filter($hook, $callback);
        }
        $want = array();
        foreach (array_keys($out) as $key) {
            $want[$key] = str_ends_with($key, '/after') ? 0 : 'same';
        }
        return $want === $out ?: var_export($out, true);
        "#,
    );

    // As RC2 calls `$wp_query->method()`: an object of another class from the global scope (its private method is
    // PHP's `Error` "from global scope"), a subclass's `setup_postdata()` answer as is, and the random-content
    // functions' typed `WP_Query $query` (PHP's own `TypeError`; stock's `called in` suffix is a user function's).
    case(
        php,
        &setup,
        &mut failures,
        "query_functions_dispatch_like_rc2",
        r#"
        class Speedyspec_Private_Conditionals {
            private function is_page($page = '') { return 'private'; }
            private function is_home() { return 'private'; }
            public function is_single($post = '') { return array('mine', $post); }
        }
        class Speedyspec_Postdata_Null extends WP_Query {
            public function setup_postdata($post) { parent::setup_postdata($post); return null; }
        }
        class Speedyspec_Postdata_Int extends WP_Query {
            public function setup_postdata($post) { return 7; }
        }
        update_option('sticky_posts', array());
        $error = static function (callable $run) {
            try { return $run(); } catch (Throwable $e) {
                return array(get_class($e), preg_replace('/, called in .* on line \d+$/', '', $e->getMessage()));
            }
        };
        $out = array();
        foreach (array('stock', 'native') as $side) {
            $f = static fn ($name, ...$args) => 'stock' === $side ? $name(...$args) : ('SpeedySpec\\WpQuery\\Native\\' . $name)(...$args);
            $answers = array();
            $GLOBALS['wp_query'] = new Speedyspec_Private_Conditionals();
            $answers[] = $error(fn () => $f('is_page', 2));
            $answers[] = $error(fn () => $f('is_home'));
            $answers[] = $error(fn () => $f('is_single', 4));
            $answers[] = $error(fn () => $f('is_tax', 'category', 'a'));
            speedyspec_clear_globals();
            $GLOBALS['wp_query'] = new Speedyspec_Postdata_Null(array('p' => 1));
            $answers[] = array($f('setup_postdata', get_post(2)), speedyspec_globals());
            $GLOBALS['wp_query'] = new Speedyspec_Postdata_Int(array('p' => 1));
            $answers[] = $f('setup_postdata', get_post(2));
            $q = new WP_Query(array('posts_per_page' => 1));
            foreach (array(5, 'x', null, 1.5, true, false, array(1), new stdClass(), $q) as $value) {
                $answers[] = array(
                    $error(fn () => $f('wp_is_random_content_query', $value)),
                    $error(fn () => $f('wp_get_random_content_post_types', $value)),
                    $error(fn () => $f('wp_random_content_pre_get_posts', $value)),
                    $error(fn () => $f('wp_random_content_posts_where', ' AND 1=1', $value)),
                    $error(fn () => $f('wp_random_content_posts_orderby', 'x', $value)),
                    $error(fn () => $f('wp_random_content_post_limits', 'LIMIT 1', $value)),
                    $error(fn () => $f('wp_random_content_posts_fields', 'x', $value)),
                    $error(fn () => $f('wp_random_content_posts_pre_query', null, $value)),
                );
            }
            $out[$side] = $answers;
        }
        $ok = $out['stock'] === $out['native']
            && array('Error', 'Call to private method Speedyspec_Private_Conditionals::is_page() from global scope')
                === $out['native'][0]
            && null === $out['native'][4][0] && 7 === $out['native'][5];
        return $ok ?: var_export(array(speedyspec_diff($out['stock'], $out['native']), $out['native']), true);
        "#,
    );

    case(
        php,
        &setup,
        &mut failures,
        "redirect_and_random_functions",
        r#"
        update_option('sticky_posts', array());
        foreach (array('MINUTE_IN_SECONDS' => 60, 'HOUR_IN_SECONDS' => 3600) as $name => $value) {
            defined($name) || define($name, $value);
        }
        $out = array();
        foreach (array('stock', 'native') as $side) {
            $f = static fn ($name, ...$args) => 'stock' === $side ? $name(...$args) : ('SpeedySpec\\WpQuery\\Native\\' . $name)(...$args);
            $a = array();
            $a[] = $f('wp_is_random_content_redirect_enabled');
            $a[] = $f('_wp_random_content_sample_clause', array(3, '7', 9.5));
            $q = new WP_Query(array('posts_per_page' => 2));
            $GLOBALS['wp_the_query'] = $q;
            $GLOBALS['wp_query'] = $q;
            $a[] = $f('wp_is_random_content_query', $q);
            $a[] = $f('wp_get_random_content_post_types', $q);
            $a[] = $f('wp_random_content_posts_where', ' AND 1=1', $q);
            $a[] = $f('wp_random_content_posts_orderby', 'wp_posts.post_date DESC', $q);
            $a[] = $f('wp_random_content_post_limits', 'LIMIT 0, 2', $q);
            $a[] = $f('wp_random_content_posts_fields', 'wp_posts.*', $q);
            $a[] = $f('wp_random_content_posts_pre_query', null, $q);
            // A random-content main query: pre_get_posts sets its vars (the sample is wp_rand()'s, so left out).
            $_SERVER['REQUEST_METHOD'] = 'get';
            $random = new WP_Query();
            $random->is_random = true;
            $GLOBALS['wp_the_query'] = $random;
            $a[] = $f('wp_is_random_content_query', $random);
            $f('wp_random_content_pre_get_posts', $random);
            $vars = $random->query_vars;
            $a[] = array(count($vars['random_sample_ids'] ?? array()), array_diff_key($vars, array('random_sample_ids' => 1)));
            unset($_SERVER['REQUEST_METHOD']);
            $GLOBALS['wp_the_query'] = $q;
            $q->query_vars['name'] = 'old-name';
            $a[] = $f('_find_post_by_old_slug', 'post');
            $a[] = $f('_find_post_by_old_date', 'post');
            $a[] = (bool) $f('wp_old_slug_redirect');
            $a[] = (bool) $f('wp_random_content_redirect');
            $GLOBALS['wp_query'] = null;
            try { $a[] = $f('_find_post_by_old_slug', 'post'); } catch (Throwable $e) { $a[] = array(get_class($e), $e->getMessage()); }
            $out[$side] = $a;
        }
        $ok = $out['stock'] === $out['native'];
        return $ok ?: var_export(array(speedyspec_diff($out['stock'], $out['native']), $out['native']), true);
        "#,
    );

    // phase_4_adapters_answer_from_php: PhpRandom's shuffle() is PHP's own over mt_srand()'s state, its
    // random_between() PHP's wp_rand(), and PhpLinks' answers WordPress's.
    php.restart_request().unwrap();
    let adapters = php
        .eval("speedyspec://loop-this/setup", &setup)
        .map_err(|e| e.to_string())
        .and_then(|_| {
            use speedyspec_php_serialize::PhpValue;
            use speedyspec_wp_query_contracts::{Links, Random};
            let stock = php
                .eval(
                    "speedyspec://loop-this/shuffle",
                    "mt_srand(11); $a = range(1, 40); shuffle($a); return $a;",
                )
                .map_err(|e| e.to_string())?;
            let stock = speedyspec_wp_query_php::from_php(&stock).map_err(|e| format!("{e:?}"))?;
            php.eval("speedyspec://loop-this/seed", "mt_srand(11); return true;")
                .map_err(|e| e.to_string())?;
            let random = speedyspec_wp_query_php::PhpRandom::new();
            let shuffled = random.shuffle((1..=40).map(PhpValue::Int).collect());
            let PhpValue::Array(stock) = stock else {
                return Err("shuffle answered no array".into());
            };
            let stock: Vec<PhpValue> = stock.into_iter().map(|(_, v)| v).collect();
            let _ = speedyspec_wp_query_php::php_calls();
            let drawn = random.random_between(1, 100).map_err(|e| e.to_string())?;
            let calls = speedyspec_wp_query_php::php_calls();
            let links = speedyspec_wp_query_php::PhpLinks;
            let permalink = links
                .get_permalink(&PhpValue::Int(1))
                .map_err(|e| e.to_string())?;
            // link-template.php is not loaded here: the contract's neutral answers.
            let wordpress = PhpValue::Str(Vec::new());
            let unslashed = links
                .user_trailingslashit(b"a/b//", b"single")
                .map_err(|e| e.to_string())?;
            let slashed = links.trailingslashit(b"a/b\\//");
            Ok(stock == shuffled
                && (1..=100).contains(&drawn)
                && calls.iter().any(|c| c == "wp_rand")
                && permalink == wordpress
                && slashed == b"a/b/"
                && unslashed == b"a/b")
        });
    support::check(
        &mut failures,
        "phase_4_adapters_answer_from_php",
        adapters == Ok(true),
        &adapters,
    );

    // setup_postdata's boundaries: crossings and state syncs of one call on a WP_Query that is not the global.
    let postdata = counted(
        php,
        &setup,
        "update_option('sticky_posts', array()); $GLOBALS['speedyspec_q'] = new WP_Query(array('p' => 1)); \
         $GLOBALS['wp_query'] = new WP_Query(); foreach (array('id','authordata','currentday','currentmonth','page',\
         'pages','multipage','more','numpages') as $n) { $GLOBALS[$n] = null; }",
        "N\\query_setup_postdata($GLOBALS['speedyspec_q'], get_post(1));",
        || {
            (
                speedyspec_wp_query_php::crossing_count(),
                speedyspec_wp_query_php::sync_counts(),
            )
        },
    );
    let postdata = postdata.map(|(b, a)| (a.0 - b.0, (a.1.0 - b.1.0, a.1.1 - b.1.1)));
    println!("setup_postdata_boundaries: {postdata:?} (crossings, (reads, writes))");
    support::check(
        &mut failures,
        "setup_postdata_boundaries",
        postdata == Ok(SETUP_POSTDATA_COUNTS),
        &postdata,
    );

    rust_callers_resolve_loop_and_conditionals(&booted, &setup, &mut failures);

    // A read-back that fails after a crossing: the other query's get_queried_object_id() resets this query as a lazy
    // ghost whose initializer throws, so the object cannot be read back. Stock throws it at its next `$this->` read;
    // the native's crossing fails with it, and nothing after it runs on the stale state.
    case(
        php,
        &setup,
        &mut failures,
        "read_back_failure_is_the_exception",
        r#"
        class Speedyspec_Lazy_Other extends WP_Query {
            public $target;
            public function get_queried_object_id() {
                (new ReflectionClass(WP_Query::class))->resetAsLazyGhost($this->target, static function () {
                    throw new RuntimeException('lazy');
                });
                return 0;
            }
        }
        update_option('sticky_posts', array());
        $out = array();
        foreach (array('stock', 'native') as $side) {
            speedyspec_clear_globals();
            $q = new WP_Query(array('p' => 1));
            $other = new Speedyspec_Lazy_Other();
            $other->target = $q;
            $GLOBALS['wp_query'] = $other;
            try {
                speedyspec_call($side, $q, 'generate_postdata', get_post(1));
                $out[$side] = 'no exception';
            } catch (Throwable $e) {
                $out[$side] = array(get_class($e), $e->getMessage());
            }
            $out[$side . ' next'] = N\query_have_posts(new WP_Query(array('p' => 1)));
        }
        return array(array('RuntimeException', 'lazy'), array('RuntimeException', 'lazy'), true, true)
            === array($out['stock'], $out['native'], $out['stock next'], $out['native next'])
            ?: var_export($out, true);
        "#,
    );

    support::finish(failures);
}

/// A Rust caller resolves the loop and conditionals at their contract keys, each guarded: a throwing hook's exception
/// is the call's `QueryError::Thrown`, nothing stays kept, and a PHP query in the same request then runs normally.
fn rust_callers_resolve_loop_and_conditionals(
    booted: &support::Booted,
    setup: &str,
    failures: &mut usize,
) {
    use std::rc::Rc;

    use speedyspec_wp_hooks_contracts::HookValue;
    use speedyspec_wp_query_contracts::{
        QUERY_CONDITIONALS, QUERY_LOOP, QueryConditionals, QueryError, QueryLoop, QueryState,
    };

    let php = &booted.php;
    let prepare = |hook: &str| -> Result<(), String> {
        php.restart_request().map_err(|e| e.to_string())?;
        php.eval("speedyspec://loop-this/setup", setup)
            .map_err(|e| e.to_string())?;
        php.eval(
            "speedyspec://loop-this/throw",
            &format!(
                "add_filter('{hook}', static function () {{ throw new RuntimeException('from {hook}'); }}); \
                 return true;"
            ),
        )
        .map_err(|e| e.to_string())
        .map(|_| ())
    };
    let thrown = |met: &Result<bool, QueryError>, hook: &str| {
        matches!(met, Err(QueryError::Thrown { class, message })
            if class == "RuntimeException" && *message == format!("from {hook}"))
    };
    let after = || {
        php.eval(
            "speedyspec://loop-this/after",
            "remove_all_filters('loop_no_results'); remove_all_filters('pre_option_show_on_front'); \
             $q = new WP_Query(array('p' => 1)); return $q->have_posts() && 1 === $q->post_count;",
        )
    };

    // have_posts() on a query with no posts fires loop_no_results.
    let looped = prepare("loop_no_results").and_then(|_| {
        let rules: Rc<dyn QueryLoop> = booted
            .container
            .make_port(QUERY_LOOP)
            .map_err(|e| format!("{e:?}"))?;
        let met = rules.have_posts(&mut QueryState::default(), &HookValue::Null);
        let ok = thrown(&met, "loop_no_results") && !speedyspec_wp_query_php::is_parked();
        let after = after();
        Ok((ok && matches!(after, Ok(Value::Bool(true))), met, after))
    });
    support::check(
        failures,
        "rust_caller_query_loop_is_guarded",
        matches!(looped, Ok((true, _, _))),
        &looped,
    );

    // is_front_page() reads show_on_front.
    let conditional = prepare("pre_option_show_on_front").and_then(|_| {
        let rules: Rc<dyn QueryConditionals> = booted
            .container
            .make_port(QUERY_CONDITIONALS)
            .map_err(|e| format!("{e:?}"))?;
        let met = rules.is_front_page(&mut QueryState::default());
        let ok = thrown(&met, "pre_option_show_on_front") && !speedyspec_wp_query_php::is_parked();
        let after = after();
        Ok((ok && matches!(after, Ok(Value::Bool(true))), met, after))
    });
    support::check(
        failures,
        "rust_caller_query_conditionals_is_guarded",
        matches!(conditional, Ok((true, _, _))),
        &conditional,
    );
}

/// The crossings from Rust into PHP `parse_query( array( 'p' => 1, 'post_type' => 'post', 'posts_per_page' => 3 ) )`
/// makes after the trim.
const PARSE_ARRAY_CROSSINGS: usize = 4;

/// One `setup_postdata()`'s boundaries after the batching: `(crossings, (state reads, state writes))`.
const SETUP_POSTDATA_COUNTS: (u64, (u64, u64)) = (11, (4, 0));

//! `WP_Query`'s run natives and `$this`, both ways: a subclass's override runs where WordPress 7.2-RC2 calls
//! `$this->…` (the private `set_found_posts()` never), a hook given `$this` sees the state as WordPress has set it
//! and its changes reach the rest of `get_posts()`, a callback that is not given `$this` but reads
//! `$GLOBALS['wp_query']` sees the current state and keeps its writes (decision 4, on the run and the parse path),
//! the aliased query vars, live rows from `posts_pre_query`, and how often a `get_posts()` reads and writes the
//! object.
//!
//! The natives are called on objects of stock WordPress's own `WP_Query` (and subclasses of it), which the prepared
//! release still declares; most cases also run stock's own method on a second object and compare. Each case runs in
//! a fresh request over compat/query-run/setup.php (WordPress's functions, the seed, the taxonomies, post types and
//! statuses) with the area booted. Needs MySQL (`SPEEDYSPEC_TEST_MYSQL_URL`, database `<database>_query_run_this`).

mod support;

use std::rc::Rc;

use speedyspec_container::Container;
use speedyspec_php::Php;
use speedyspec_php_ext::Value;
use speedyspec_wp_i18n_contracts::LocaleStrings;
use speedyspec_wp_object_cache_contracts::ObjectCache;
use speedyspec_wp_posts_contracts::{Clock, PostQuery, PostStatuses, PostTypes};
use speedyspec_wp_query::{
    NoComments, NoHookRegistry, NoMenuItems, NoMimeTypes, NoPostObjects, NoPostStatuses,
    NoPostTypes, NoRequest, NoStickies, NoTaxonomies, NoTerms, NoTranslations, NobodyLoggedIn,
    PlainFormatting, PlainSqlText, PlainStrings, SystemMicrotime, UtcClock,
};
use speedyspec_wp_query_contracts::{
    COMMENTS, Comments, Formatting, HookRegistry, MenuItems, PostMimeTypes, PostObjects,
    QueryClock, Request, SqlText, TAX_QUERY, TERMS, TaxQuery, Terms, Translator, USERS, Users,
};
use speedyspec_wp_query_php::{
    CLOCK, FORMATTING, HOOK_REGISTRY, LOCALE_STRINGS, MENU_ITEMS, OBJECT_CACHE, POST_MIME_TYPES,
    POST_OBJECTS, POST_STATUSES, POST_TYPES, QUERY_CLOCK, REQUEST, SQL_TEXT, STICKY_POSTS,
    TRANSLATOR, sync_counts,
};

/// The natives' namespace, imported in each case.
const USE: &str = "use SpeedySpec\\WpQuery\\Native as N;";

/// The subclass the override cases use: each override marks its call, then runs WordPress's own body (stock's,
/// or the native where `$native` holds, for the methods the run side ports).
const MARKED: &str = r#"
trait Speedyspec_Run_Marks {
    public $marks = array();
    public $native = false;
    public function parse_query($query = '') { $this->marks[] = 'parse_query'; parent::parse_query($query); }
    public function init() { $this->marks[] = 'init'; parent::init(); }
    public function fill_query_vars($query_vars) {
        $this->marks[] = 'fill_query_vars';
        return parent::fill_query_vars($query_vars);
    }
    public function parse_tax_query(&$query_vars) {
        $this->marks[] = 'parse_tax_query';
        parent::parse_tax_query($query_vars);
    }
    public function parse_search(&$query_vars) {
        $this->marks[] = 'parse_search';
        return parent::parse_search($query_vars);
    }
    protected function parse_search_order(&$query_vars) {
        $this->marks[] = 'parse_search_order';
        return parent::parse_search_order($query_vars);
    }
    protected function parse_orderby($orderby) {
        $this->marks[] = 'parse_orderby:' . $orderby;
        return parent::parse_orderby($orderby);
    }
    protected function parse_order($order) {
        $this->marks[] = 'parse_order:' . (is_scalar($order) ? $order : gettype($order));
        return parent::parse_order($order);
    }
    public function set($query_var, $value) {
        $this->marks[] = 'set:' . $query_var;
        parent::set($query_var, $value);
    }
    protected function generate_cache_key(array $args, $sql) {
        $this->marks[] = 'generate_cache_key';
        return $this->native ? N\query_generate_cache_key($this, $args, $sql) : parent::generate_cache_key($args, $sql);
    }
    public function get_posts() {
        $this->marks[] = 'get_posts';
        return $this->native ? N\query_get_posts($this) : parent::get_posts();
    }
    private function set_found_posts($query_vars, $limits) {
        $this->marks[] = 'set_found_posts';
        throw new LogicException('Speedyspec_Run_Marked::set_found_posts() is never called');
    }
}
class Speedyspec_Run_Marked extends WP_Query { use Speedyspec_Run_Marks; }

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

/** Runs `$args` through stock's query() and the native's on two objects of `$class`; answers both sides. */
function speedyspec_both($args, $class = 'WP_Query') {
    $out = array();
    foreach (array('stock', 'native') as $side) {
        wp_cache_flush();
        $q = new $class();
        if ('native' === $side && property_exists($q, 'native')) {
            $q->native = true;
        }
        try {
            $posts = 'stock' === $side ? $q->query($args) : N\query_query($q, $args);
            $answer = is_array($posts)
                ? array_map(static fn ($p) => is_object($p) ? $p->ID : $p, $posts)
                : $posts;
        } catch (Throwable $e) {
            $answer = array(get_class($e), $e->getMessage());
        }
        $out[$side] = array(
            'answer' => $answer,
            'request' => $q->request,
            'found_posts' => $q->found_posts,
            'max_num_pages' => $q->max_num_pages,
            'post_count' => $q->post_count,
            'marks' => property_exists($q, 'marks') ? $q->marks : null,
            'vars' => $q->query_vars,
        );
    }
    return $out;
}
"#;

/// A user `ArrayAccess` list that logs each call PHP makes of it, so a case can compare the calls with stock's;
/// `offsetGet( 'throw' )` throws, keeping the exception in `$GLOBALS['speedyspec_thrown']`.
const LOGGED_ACCESS: &str = r#"
class Speedyspec_Logged_Access implements ArrayAccess, Countable, IteratorAggregate {
    public $data;
    public $log = array();
    public function __construct($data) { $this->data = $data; }
    public function offsetExists($key): bool { $this->log[] = "offsetExists($key)"; return isset($this->data[$key]); }
    public function offsetGet($key): mixed {
        $this->log[] = "offsetGet($key)";
        if ('throw' === $key) {
            throw $GLOBALS['speedyspec_thrown'] = new LogicException("offsetGet($key)");
        }
        return $this->data[$key] ?? null;
    }
    public function offsetSet($key, $value): void { $this->log[] = "offsetSet($key)"; $this->data[$key] = $value; }
    public function offsetUnset($key): void { $this->log[] = "offsetUnset($key)"; unset($this->data[$key]); }
    public function count(): int { $this->log[] = 'count'; return count($this->data); }
    public function getIterator(): Iterator { $this->log[] = 'getIterator'; return new ArrayIterator($this->data); }
}
"#;

/// Runs `code` in a fresh request over the query-run setup and [`MARKED`]; passes when it returns `true`.
fn case(php: &Php, setup: &str, failures: &mut usize, name: &str, code: &str) {
    let code = format!("{USE}\n{MARKED}\n{code}");
    support::yes(php, setup, failures, name, &code);
}

/// Binds a native (Rust) double at every query port, so no port call reaches PHP.
fn bind_native_doubles(container: &Rc<Container>, cache: Rc<dyn ObjectCache>) {
    container.bind_port::<dyn TaxQuery>(TAX_QUERY, |_, _| Ok(Rc::new(NoTaxonomies)));
    container.bind_port::<dyn Terms>(TERMS, |_, _| Ok(Rc::new(NoTerms)));
    container.bind_port::<dyn Users>(USERS, |_, _| Ok(Rc::new(NobodyLoggedIn)));
    container.bind_port::<dyn PostObjects>(POST_OBJECTS, |_, _| Ok(Rc::new(NoPostObjects)));
    container.bind_port::<dyn Request>(REQUEST, |_, _| Ok(Rc::new(NoRequest)));
    container.bind_port::<dyn Formatting>(FORMATTING, |_, _| Ok(Rc::new(PlainFormatting)));
    container.bind_port::<dyn Translator>(TRANSLATOR, |_, _| Ok(Rc::new(NoTranslations)));
    container.bind_port::<dyn Comments>(COMMENTS, |_, _| Ok(Rc::new(NoComments)));
    container.bind_port::<dyn MenuItems>(MENU_ITEMS, |_, _| Ok(Rc::new(NoMenuItems)));
    container.bind_port::<dyn PostMimeTypes>(POST_MIME_TYPES, |_, _| Ok(Rc::new(NoMimeTypes)));
    container.bind_port::<dyn SqlText>(SQL_TEXT, |_, _| Ok(Rc::new(PlainSqlText)));
    container.bind_port::<dyn QueryClock>(QUERY_CLOCK, |_, _| Ok(Rc::new(SystemMicrotime)));
    container.bind_port::<dyn HookRegistry>(HOOK_REGISTRY, |_, _| Ok(Rc::new(NoHookRegistry)));
    container.bind_port::<dyn PostTypes>(POST_TYPES, |_, _| Ok(Rc::new(NoPostTypes)));
    container.bind_port::<dyn PostStatuses>(POST_STATUSES, |_, _| Ok(Rc::new(NoPostStatuses)));
    container.bind_port::<dyn PostQuery>(STICKY_POSTS, |_, _| Ok(Rc::new(NoStickies)));
    container.bind_port::<dyn Clock>(CLOCK, |_, _| Ok(Rc::new(UtcClock)));
    container.bind_port::<dyn LocaleStrings>(LOCALE_STRINGS, |_, _| Ok(Rc::new(PlainStrings)));
    container.bind_port::<dyn ObjectCache>(OBJECT_CACHE, move |_, _| Ok(cache.clone()));
}

/// The home query's reads and writes of the object, through `query_get_posts` alone: `(reads, writes)`.
fn home_counts(php: &Php, prepare: &str) -> Result<(u64, u64), String> {
    let code = format!(
        "{USE}\n{prepare}\n$q = new WP_Query(); $q->query = $q->query_vars = array(); \
         $GLOBALS['speedyspec_q'] = $q; return true;"
    );
    php.eval("speedyspec://run-this/prepare", &code)
        .map_err(|e| e.to_string())?;
    let before = sync_counts();
    let ran = php.eval(
        "speedyspec://run-this/home",
        &format!("{USE}\n$q = $GLOBALS['speedyspec_q']; N\\query_get_posts($q); return true;"),
    );
    let after = sync_counts();
    match ran {
        Ok(Value::Bool(true)) => Ok((after.0 - before.0, after.1 - before.1)),
        other => Err(format!("{other:?}")),
    }
}

fn main() {
    let Some(url) = support::mysql("query_run_this") else {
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
        "subclass_run_overrides",
        r#"
        update_option('sticky_posts', array());
        $cases = array(
            array('s' => 'foo bar', 'category_name' => 'cat-a', 'posts_per_page' => 3),
            array('orderby' => 'title menu_order', 'order' => 'asc'),
            array('orderby' => array('title' => 'DESC', 'ID' => 'asc'), 'post_type' => 'any'),
            array('tag' => 'tag-a', 'posts_per_page' => -1, 'fields' => 'ids'),
            array('posts_per_page' => 2, 'paged' => 2),
            array(),
        );
        $wrong = array();
        $seen = array();
        foreach ($cases as $i => $args) {
            $both = speedyspec_both($args, 'Speedyspec_Run_Marked');
            $marks = $both['native']['marks'];
            $seen = array_merge($seen, $marks);
            if ($both['stock'] !== $both['native'] || in_array('set_found_posts', $marks, true)) {
                $wrong[$i] = $both;
            }
        }
        $wanted = array('init', 'parse_query', 'fill_query_vars', 'parse_tax_query', 'parse_search',
            'parse_search_order', 'parse_orderby:title', 'parse_order:asc', 'set:cat', 'generate_cache_key',
            'get_posts');
        $missing = array_values(array_diff($wanted, $seen));
        $wrong = array_map(static fn ($both) => speedyspec_diff($both['stock'], $both['native']), $wrong);
        return (array() === $wrong && array() === $missing) ?: var_export(array($wrong, $missing), true);
        "#,
    );

    case(
        php,
        &setup,
        &mut failures,
        "hooks_see_and_change_live_state_run",
        r#"
        update_option('sticky_posts', array());
        $GLOBALS['seen'] = array();
        function speedyspec_where_ppp($where, $q) {
            $GLOBALS['seen']['where'][] = array($q->is_home, $q->query_vars['posts_per_page']);
            $q->query_vars['posts_per_page'] = 2;
            return $where;
        }
        function speedyspec_pre_found($posts, $q) {
            $q->found_posts = 7;
            return array(get_post(1), get_post(2));
        }
        function speedyspec_the_posts($posts, $q) {
            $GLOBALS['seen']['the_posts'][] = $q->post_count;
            return array_slice($posts, 0, 1);
        }
        add_filter('posts_where', 'speedyspec_where_ppp', 10, 2);
        $where = speedyspec_both(array());
        remove_filter('posts_where', 'speedyspec_where_ppp', 10);
        add_filter('posts_pre_query', 'speedyspec_pre_found', 10, 2);
        $found = speedyspec_both(array('posts_per_page' => 5));
        remove_filter('posts_pre_query', 'speedyspec_pre_found', 10);
        add_filter('the_posts', 'speedyspec_the_posts', 10, 2);
        $the_posts = speedyspec_both(array('posts_per_page' => 4));
        $ok = $where['stock'] === $where['native']
            && str_ends_with($where['native']['request'], 'LIMIT 0, 2')
            && array(array(true, 5), array(true, 5)) === $GLOBALS['seen']['where']
            && $found['stock'] === $found['native'] && 7 === $found['native']['found_posts']
            && $the_posts['stock'] === $the_posts['native'] && 1 === $the_posts['native']['post_count']
            // `the_posts` runs before the recount (L3670): it sees the count init() left, 0.
            && array(0, 0) === $GLOBALS['seen']['the_posts'];
        $report = array(
            speedyspec_diff($where['stock'], $where['native']),
            speedyspec_diff($found['stock'], $found['native']),
            speedyspec_diff($the_posts['stock'], $the_posts['native']),
            $where['native']['request'], $found['native']['found_posts'], $the_posts['native']['post_count'],
            $GLOBALS['seen'],
        );
        return $ok ?: var_export($report, true);
        "#,
    );

    case(
        php,
        &setup,
        &mut failures,
        "global_reader_sees_current_state",
        r#"
        update_option('sticky_posts', array());
        $GLOBALS['seen'] = array();
        /** Records what the global query holds when the hook runs, and marks it. */
        function speedyspec_global_mark($value = null) {
            $q = $GLOBALS['wp_query'];
            $hook = current_filter();
            $GLOBALS['seen'][] = array($hook, $q->is_single, $q->is_home, $q->is_search,
                is_array($q->query_vars) ? ($q->query_vars['post_type'] ?? null) : null);
            $q->query_vars['mark_' . $hook] = true;
            return $value;
        }
        $runs = array(
            // posts_selection, the formatting port's sanitize_title, and the posts port's get_post_status.
            array(array('name' => 'post-3'), array('sanitize_title', 'posts_selection', 'get_post_status')),
            // The sticky posts option.
            array(array(), array('option_sticky_posts')),
            // The attachment filename filter.
            array(array('s' => 'image1'), array('wp_allow_query_attachment_by_filename')),
            // The users port's capability check of a private post.
            array(array('p' => 22), array('map_meta_cap')),
        );
        wp_set_current_user(1);
        $out = array();
        foreach ($runs as $i => [$args, $hooks]) {
            $sides = array();
            foreach (array('stock', 'native') as $side) {
                // get_posts() removes every wp_allow_query_attachment_by_filename callback once it ran.
                foreach ($hooks as $hook) {
                    add_filter($hook, 'speedyspec_global_mark', 10, 1);
                }
                wp_cache_flush();
                $GLOBALS['seen'] = array();
                $q = new WP_Query();
                $GLOBALS['wp_query'] = $q;
                'stock' === $side ? $q->query($args) : N\query_query($q, $args);
                $marks = array_values(array_filter(array_keys($q->query_vars), static fn ($k) => str_starts_with($k, 'mark_')));
                $sides[$side] = array($GLOBALS['seen'], $marks, $q->request, $q->query_vars['posts_per_page'] ?? null);
            }
            foreach ($hooks as $hook) {
                remove_filter($hook, 'speedyspec_global_mark', 10);
            }
            $out[$i] = $sides;
        }
        // The parse path: sanitize_key on the post type, during parse_query().
        add_filter('sanitize_key', 'speedyspec_global_mark', 10, 1);
        $parse = array();
        foreach (array('stock', 'native') as $side) {
            $GLOBALS['seen'] = array();
            $q = new WP_Query();
            $GLOBALS['wp_query'] = $q;
            'stock' === $side ? $q->parse_query(array('post_type' => 'page')) : N\query_parse_query($q, array('post_type' => 'page'));
            $parse[$side] = array($GLOBALS['seen'], isset($q->query_vars['mark_sanitize_key']));
        }
        remove_filter('sanitize_key', 'speedyspec_global_mark', 10);
        $ok = $parse['stock'] === $parse['native'] && true === $parse['native'][1]
            && array() !== $parse['native'][0] && 'page' === $parse['native'][0][0][4];
        foreach ($out as $sides) {
            $ok = $ok && $sides['stock'] === $sides['native'] && array() !== $sides['native'][0]
                && array() !== $sides['native'][1];
        }
        $report = array(speedyspec_diff($parse['stock'], $parse['native']), $parse['native']);
        foreach ($out as $i => $sides) {
            $report[] = array($i, speedyspec_diff($sides['stock'], $sides['native']), $sides['native'][0], $sides['native'][1]);
        }
        return $ok ?: var_export($report, true);
        "#,
    );

    case(
        php,
        &setup,
        &mut failures,
        "aliased_query_vars_after_post_search_columns",
        r#"
        update_option('sticky_posts', array());
        function speedyspec_columns_ppp($columns, $search, $q) {
            $q->query_vars['posts_per_page'] = 1;
            $q->query_vars['orderby'] = 'ID';
            return $columns;
        }
        add_filter('post_search_columns', 'speedyspec_columns_ppp', 10, 3);
        $both = speedyspec_both(array('s' => 'foo'));
        $ok = $both['stock'] === $both['native'] && str_ends_with($both['native']['request'], 'LIMIT 0, 1')
            && str_contains($both['native']['request'], 'ORDER BY wp_posts.ID DESC')
            && 1 === $both['native']['vars']['posts_per_page'];
        return $ok ?: var_export($both, true);
        "#,
    );

    case(
        php,
        &setup,
        &mut failures,
        "id_parent_mutates_live_rows",
        r#"
        update_option('sticky_posts', array());
        function speedyspec_live_rows($posts, $q) {
            $GLOBALS['rows'] = array(
                (object) array('ID' => '3', 'post_parent' => '0'),
                (object) array('ID' => '31', 'post_parent' => '30'),
            );
            return $GLOBALS['rows'];
        }
        add_filter('posts_pre_query', 'speedyspec_live_rows', 10, 2);
        $out = array();
        foreach (array('stock', 'native') as $side) {
            $q = new WP_Query();
            $args = array('fields' => 'id=>parent', 'posts_per_page' => 2);
            $map = 'stock' === $side ? $q->query($args) : N\query_query($q, $args);
            $out[$side] = array($map, $GLOBALS['rows'][0]->ID, $GLOBALS['rows'][1]->post_parent,
                $q->posts[0] === $GLOBALS['rows'][0], $q->posts[1] === $GLOBALS['rows'][1], $q->post_count);
        }
        $ok = $out['stock'] === $out['native'] && array(3 => 0, 31 => 30) === $out['native'][0]
            && 3 === $out['native'][1] && 30 === $out['native'][2] && true === $out['native'][3];
        return $ok ?: var_export($out, true);
        "#,
    );

    case(
        php,
        &setup,
        &mut failures,
        "global_reader_on_every_boundary",
        r#"
        update_option('sticky_posts', array());
        /** Records what the global query holds when the hook runs, and marks it. */
        function speedyspec_boundary_mark($value = null) {
            $q = $GLOBALS['wp_query'];
            $hook = current_filter();
            if ('query' === $hook && !(is_string($value) && str_contains($value, 'WHERE ID = 3 LIMIT 1'))) {
                return $value;
            }
            $vars = is_array($q->query_vars) ? $q->query_vars : array();
            $GLOBALS['seen'][] = array($hook, $q->is_home, $q->is_date, $q->is_tag, $q->is_search,
                $vars['posts_per_page'] ?? null, $vars['year'] ?? null,
                is_array($q->posts) ? count($q->posts) : null, $vars['author__in'] ?? null);
            // Kept only where the rules read the object back: the limit, or the vars written back, show it.
            $q->query_vars['mark_' . $hook] = true;
            $q->query_vars['posts_per_page'] = 1;
            return $value;
        }
        /** A posts_pre_query answer of IDs, so get_post() reads post 3 through wpdb. */
        function speedyspec_boundary_ids($posts) {
            return array(3, 4);
        }
        $runs = array(
            // 1. new WP_Date_Query() and its get_sql(): date_query_valid_columns.
            'date' => array(array('year' => 2026, 'monthnum' => 1), array('date_query_valid_columns')),
            // 2. WP_Meta_Query::get_sql(): sanitize_key and the compatible table alias filter.
            // (`author` is parsed just before, with no boundary between: a stale object would not have it.)
            'meta' => array(array('author' => '3', 'meta_query' => array('relation' => 'OR',
                array('key' => 'color', 'value' => '00ff00'), array('key' => 'color', 'value' => 'ff0000'))),
                array('sanitize_key', 'meta_query_find_compatible_table_alias')),
            // 3. get_option()'s alloptions filters.
            'options' => array(array(), array('pre_wp_load_alloptions', 'alloptions')),
            // 4. parse_tax_query()'s slugs: sanitize_title, pre_term_slug and pre_post_tag_slug.
            'tax' => array(array('tag' => 'tag-a', 'tag_slug__in' => array('tag-a')),
                array('sanitize_title', 'pre_term_slug', 'pre_post_tag_slug')),
            // 5. get_post() of a post not cached: wpdb's query filter on its own statement.
            'get_post' => array(array('posts_per_page' => 2), array('query')),
        );
        $report = array();
        $ok = true;
        foreach ($runs as $name => [$args, $hooks]) {
            $sides = array();
            foreach (array('stock', 'native') as $side) {
                foreach ($hooks as $hook) {
                    add_filter($hook, 'speedyspec_boundary_mark', 10, 1);
                }
                if ('get_post' === $name) {
                    add_filter('posts_pre_query', 'speedyspec_boundary_ids', 10, 1);
                }
                wp_cache_flush();
                $GLOBALS['seen'] = array();
                $q = new WP_Query();
                $GLOBALS['wp_query'] = $q;
                try {
                    'stock' === $side ? $q->query($args) : N\query_query($q, $args);
                } catch (Throwable $e) {
                    $GLOBALS['seen'][] = array(get_class($e), $e->getMessage());
                }
                foreach ($hooks as $hook) {
                    remove_filter($hook, 'speedyspec_boundary_mark', 10);
                }
                remove_filter('posts_pre_query', 'speedyspec_boundary_ids', 10);
                $marks = array_values(array_filter(array_keys((array) $q->query_vars),
                    static fn ($k) => str_starts_with((string) $k, 'mark_')));
                $sides[$side] = array($GLOBALS['seen'], $marks, $q->request);
            }
            $same = $sides['stock'] === $sides['native'] && array() !== $sides['native'][0]
                && array() !== $sides['native'][1];
            $ok = $ok && $same;
            if (!$same) {
                $report[$name] = speedyspec_diff($sides['stock'], $sides['native']);
            }
        }
        return $ok ?: var_export($report, true);
        "#,
    );

    case(
        php,
        &setup,
        &mut failures,
        "countable_live_posts",
        r#"
        update_option('sticky_posts', array());
        function speedyspec_countable($posts, $q) {
            return new ArrayObject($posts);
        }
        $out = array();
        foreach (array('posts_results', 'the_posts') as $hook) {
            add_filter($hook, 'speedyspec_countable', 10, 2);
            $out[$hook] = speedyspec_both(array('posts_per_page' => 3));
            remove_filter($hook, 'speedyspec_countable', 10);
        }
        $ok = $out['posts_results']['stock'] === $out['posts_results']['native']
            && $out['the_posts']['stock'] === $out['the_posts']['native']
            && 3 === $out['the_posts']['native']['post_count'];
        $report = array(
            speedyspec_diff($out['posts_results']['stock'], $out['posts_results']['native']),
            speedyspec_diff($out['the_posts']['stock'], $out['the_posts']['native']),
        );
        return $ok ?: var_export($report, true);
        "#,
    );

    case(
        php,
        &setup,
        &mut failures,
        "array_access_query_works",
        &format!(
            r#"
        {LOGGED_ACCESS}
        update_option('sticky_posts', array());
        $out = array();
        foreach (array('stock', 'native') as $side) {{
            $stock = 'stock' === $side;
            $row = array();
            // new WP_Query( new ArrayObject( array( 'p' => 3 ) ) ): wp_parse_args() reads its (no) properties.
            wp_cache_flush();
            $q = new WP_Query();
            $stock ? $q->__construct(new ArrayObject(array('p' => 3))) : N\query_construct($q, new ArrayObject(array('p' => 3)));
            $row['construct'] = array($q->request, $q->post_count, $q->query);
            // fill_query_vars() of an ArrayObject and of a logged ArrayAccess: each offset read as `??=` reads it.
            $object = new ArrayObject(array('p' => 3, 'm' => null));
            $filled = $stock ? $q->fill_query_vars($object) : N\query_fill_query_vars($q, $object);
            $row['fill'] = array($filled === $object, $object->getArrayCopy());
            $logged = new Speedyspec_Logged_Access(array('p' => 3, 'm' => null));
            $filled = $stock ? $q->fill_query_vars($logged) : N\query_fill_query_vars($q, $logged);
            $row['fill_logged'] = array($filled === $logged, $logged->data, $logged->log);
            // get() and set() of query vars held as an ArrayAccess object.
            $q->query_vars = new Speedyspec_Logged_Access(array('p' => 3, 'n' => null, 'z' => 0));
            $get = static fn ($var, $default) => $stock ? $q->get($var, $default) : N\query_get($q, $var, $default);
            $set = static fn ($var, $value) => $stock ? $q->set($var, $value) : N\query_set($q, $var, $value);
            $row['get'] = array($get('p', 'd'), $get('n', 'd'), $get('z', 'd'), $get('missing', 'd'), $get(7, 'd'));
            $set('x', 5);
            $set('list', array(1, 2));
            $row['set'] = array($q->query_vars->data, $q->query_vars->log);
            $q->query_vars = new ArrayObject(array('p' => 3));
            $row['array_object'] = array($get('p', 'd'), $get('q', 'd'));
            $set('q', 'v');
            $row['array_object'][] = $q->query_vars->getArrayCopy();
            // An offsetGet() that throws: the very exception, as stock lets it through.
            $q->query_vars = new Speedyspec_Logged_Access(array('throw' => 1));
            try {{
                $get('throw', 'd');
                $row['thrown'] = 'nothing';
            }} catch (Throwable $e) {{
                $row['thrown'] = array(get_class($e), $e->getMessage(), $e === $GLOBALS['speedyspec_thrown']);
            }}
            $out[$side] = $row;
        }}
        $ok = $out['stock'] === $out['native']
            && array(true, array('p' => 3, 'm' => '')) === array($out['native']['fill'][0],
                array_intersect_key($out['native']['fill'][1], array('p' => 1, 'm' => 1)))
            && array(3, 'd', 0, 'd', 'd') === $out['native']['get']
            && array('LogicException', 'offsetGet(throw)', true) === $out['native']['thrown'];
        return $ok ?: var_export(array(speedyspec_diff($out['stock'], $out['native']), $out['native']), true);
        "#
        ),
    );

    case(
        php,
        &setup,
        &mut failures,
        "array_access_posts_id_parent",
        &format!(
            r#"
        {LOGGED_ACCESS}
        function speedyspec_rows() {{
            return array(
                (object) array('ID' => '3', 'post_parent' => '0'),
                (object) array('ID' => '31', 'post_parent' => '30'),
            );
        }}
        function speedyspec_pre_array_object($posts, $q) {{
            $GLOBALS['rows'] = speedyspec_rows();
            return new ArrayObject($GLOBALS['rows']);
        }}
        function speedyspec_pre_logged($posts, $q) {{
            $GLOBALS['rows'] = speedyspec_rows();
            return $GLOBALS['logged'] = new Speedyspec_Logged_Access($GLOBALS['rows']);
        }}
        /** The outer query's posts as a logged ArrayAccess; the nested sticky get_posts() keeps its array. */
        function speedyspec_results_logged($posts, $q) {{
            if ($q->get('ignore_sticky_posts')) {{
                return $posts;
            }}
            return $GLOBALS['logged'] = new Speedyspec_Logged_Access($posts);
        }}
        $attempt = static function (callable $call) {{
            try {{
                $answer = $call();
                return is_array($answer) ? $answer : array('answer' => gettype($answer));
            }} catch (Throwable $e) {{
                return array(get_class($e), $e->getMessage());
            }}
        }};
        $out = array();
        foreach (array('stock', 'native') as $side) {{
            $stock = 'stock' === $side;
            $run = static function ($args) use ($stock) {{
                $q = new WP_Query();
                $GLOBALS['q'] = $q;
                return $stock ? $q->query($args) : N\query_query($q, $args);
            }};
            $row = array();
            // id=>parent over a posts_pre_query answer of an ArrayObject and of a logged ArrayAccess.
            update_option('sticky_posts', array());
            $args = array('fields' => 'id=>parent', 'posts_per_page' => 2);
            foreach (array('speedyspec_pre_array_object', 'speedyspec_pre_logged') as $filter) {{
                $GLOBALS['logged'] = null;
                add_filter('posts_pre_query', $filter, 10, 2);
                wp_cache_flush();
                $map = $attempt(static fn () => $run($args));
                remove_filter('posts_pre_query', $filter, 10);
                $q = $GLOBALS['q'];
                $row[$filter] = array($map, $GLOBALS['rows'][0]->ID, $GLOBALS['rows'][1]->post_parent,
                    $q->post_count, $q->found_posts, $GLOBALS['logged'] ? $GLOBALS['logged']->log : null);
            }}
            // The sticky loop over a posts_results answer of a logged ArrayAccess: a sticky post on the page
            // reaches array_splice()'s TypeError; with no sticky post on the page and none to fetch, the list
            // passes through to array_map()'s TypeError at L3670.
            $page = wp_list_pluck(get_posts(array('posts_per_page' => 3, 'ignore_sticky_posts' => true)), 'ID');
            $later = wp_list_pluck(get_posts(array('posts_per_page' => 1, 'offset' => 3)), 'ID');
            add_filter('posts_results', 'speedyspec_results_logged', 10, 2);
            foreach (array('on_page' => array($page[1]), 'fetched' => $later, 'none' => array(999999)) as $name => $sticky) {{
                $GLOBALS['logged'] = null;
                update_option('sticky_posts', $sticky);
                wp_cache_flush();
                $answer = $attempt(static fn () => $run(array('posts_per_page' => 3)));
                $row['sticky_' . $name] = array($answer, $GLOBALS['logged'] ? $GLOBALS['logged']->log : null);
            }}
            remove_filter('posts_results', 'speedyspec_results_logged', 10);
            $out[$side] = $row;
        }}
        $ok = $out['stock'] === $out['native']
            && array(3 => 0, 31 => 30) === $out['native']['speedyspec_pre_array_object'][0]
            && 3 === $out['native']['speedyspec_pre_array_object'][1]
            && 30 === $out['native']['speedyspec_pre_logged'][2]
            && 'TypeError' === $out['native']['sticky_on_page'][0][0]
            && str_starts_with($out['native']['sticky_fetched'][0][1], 'array_splice()')
            && str_starts_with($out['native']['sticky_none'][0][1], 'array_map()');
        return $ok ?: var_export(array(speedyspec_diff($out['stock'], $out['native']), $out['native']), true);
        "#
        ),
    );

    // id=>parent over a posts_pre_query ArrayObject whose rows are arrays, not objects: `$post->ID` reads null with
    // PHP's warning, and `$this->posts[ $key ]->ID = …` is the assignment's Error, on both sides.
    case(
        php,
        &setup,
        &mut failures,
        "array_access_posts_non_object_rows",
        r#"
        function speedyspec_pre_array_rows($posts, $q) {
            return new ArrayObject(array(array('ID' => '3', 'post_parent' => '0')));
        }
        update_option('sticky_posts', array());
        $out = array();
        foreach (array('stock', 'native') as $side) {
            $stock = 'stock' === $side;
            $q = new WP_Query();
            add_filter('posts_pre_query', 'speedyspec_pre_array_rows', 10, 2);
            wp_cache_flush();
            $args = array('fields' => 'id=>parent', 'posts_per_page' => 2);
            try {
                $answer = $stock ? $q->query($args) : N\query_query($q, $args);
                $out[$side] = array('answer', $answer);
            } catch (Throwable $e) {
                $out[$side] = array(get_class($e), $e->getMessage());
            }
            remove_filter('posts_pre_query', 'speedyspec_pre_array_rows', 10);
            $out[$side][] = $q->post_count;
        }
        $ok = $out['stock'] === $out['native'] && 'Error' === $out['native'][0];
        return $ok ?: var_export($out, true);
        "#,
    );

    // array_access_parse_body_break: compat/query-parse/breaks.json's `query-parse:array-access-parse-body`, pinned.
    // parse_query() over query vars that are an ArrayObject fills the object in place through its offsets, then
    // raises PHP's Error at the body's first read of the vars; stock goes on through the whole body.
    case(
        php,
        &setup,
        &mut failures,
        "array_access_parse_body_break",
        r#"
        $q = new WP_Query();
        $vars = new ArrayObject(array('p' => 3));
        $q->query_vars = $vars;
        try {
            N\query_parse_query($q);
            $thrown = 'nothing';
        } catch (Throwable $e) {
            $thrown = array(get_class($e), $e->getMessage());
        }
        $stock = new WP_Query();
        $stock->query_vars = new ArrayObject(array('p' => 3));
        $stock->parse_query();
        $ok = array('Error', 'Cannot use object of type ArrayObject as array') === $thrown
            && $q->query_vars === $vars
            && 3 === $vars['p'] && '' === $vars['name'] && array() === $vars['post__in']
            && $stock->query_vars instanceof ArrayObject;
        return $ok ?: var_export(array($thrown, $vars->getArrayCopy()), true);
        "#,
    );

    // exact_path_never_dispatches_run: an exact WP_Query runs every step in Rust, so no `$this->` call reaches PHP.
    php.restart_request().unwrap();
    let dispatched = php
        .eval("speedyspec://run-this/setup", &setup)
        .map_err(|e| e.to_string())
        .and_then(|_| {
            let before = speedyspec_wp_query_php::dispatch_count();
            php.eval(
                "speedyspec://run-this/exact",
                &format!(
                    "{USE}\nupdate_option('sticky_posts', array(3)); \
                     foreach (array(array(), array('s' => 'foo bar', 'orderby' => 'title'), \
                     array('category_name' => 'cat-a'), array('fields' => 'ids')) as $args) \
                     {{ N\\query_query(new WP_Query(), $args); }} return true;"
                ),
            )
            .map_err(|e| e.to_string())?;
            Ok(speedyspec_wp_query_php::dispatch_count() - before)
        });
    support::check(
        &mut failures,
        "exact_path_never_dispatches_run",
        dispatched == Ok(0),
        &dispatched,
    );

    // property_reads_are_counted: the home query's reads and writes of the object, three ways.
    let hooked = "foreach (compat_run_hook_names() as $hook) { add_filter($hook, 'compat_hook_noop', 10, 5); }";
    php.restart_request().unwrap();
    let php_adapters = php
        .eval("speedyspec://run-this/setup", &setup)
        .map_err(|e| e.to_string())
        .and_then(|_| home_counts(php, ""));
    php.restart_request().unwrap();
    let hooks_recorded = php
        .eval("speedyspec://run-this/setup", &setup)
        .map_err(|e| e.to_string())
        .and_then(|_| home_counts(php, hooked));
    php.restart_request().unwrap();
    let doubles = php
        .eval("speedyspec://run-this/setup", &setup)
        .map_err(|e| e.to_string())
        .and_then(|_| {
            bind_native_doubles(&booted.container, booted.cache.clone());
            home_counts(php, "")
        });
    println!("property_reads_are_counted: native doubles, unhooked: {doubles:?} (reads, writes)");
    println!(
        "property_reads_are_counted: PHP adapters, unhooked: {php_adapters:?} (reads, writes)"
    );
    println!(
        "property_reads_are_counted: PHP adapters, 39 hooks recorded: {hooks_recorded:?} (reads, writes)"
    );
    support::check(
        &mut failures,
        "property_reads_are_counted",
        doubles == Ok((1, 1)) && php_adapters.is_ok() && hooks_recorded.is_ok(),
        (&doubles, &php_adapters, &hooks_recorded),
    );

    support::finish(failures);
}

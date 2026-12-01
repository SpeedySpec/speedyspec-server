//! `WP_Query`'s parse natives and `$this`, both ways: a subclass's override runs where WordPress calls `$this->…`,
//! a hook given `$this` sees the state as WordPress has set it and its changes reach the rest of the body, and the
//! properties `init()` unset, the private ones and a plugin's own survive the round trip through the Rust state.
//!
//! The natives are called on objects of stock WordPress's own `WP_Query` (and subclasses of it), which the prepared
//! release still declares. Each case runs in a fresh request over compat/query-parse/setup.php (WordPress's
//! functions, the seed, the taxonomies and post types) with the area booted. Needs MySQL
//! (`SPEEDYSPEC_TEST_MYSQL_URL`, database `<database>_query_this`).

mod support;

/// The natives' namespace, imported in each case.
const USE: &str = "use SpeedySpec\\WpQuery\\Native as N;";

/// The search vars every search case starts from.
const SEARCH_VARS: &str =
    "['s' => 'the foo bar', 'sentence' => '', 'exact' => '', 'search_columns' => []]";

fn main() {
    let Some(url) = support::mysql("query_this") else {
        return;
    };
    let booted = support::boot_stock_class(&url);
    let root = support::prepared_stock();
    let setup = support::setup_code("query-parse", &root, false);
    let php = &booted.php;
    let mut failures = 0;
    let mut yes = |name: &str, code: &str| {
        let code = format!("{USE}\n{}", code.replace("SEARCH_VARS", SEARCH_VARS));
        support::yes(php, &setup, &mut failures, name, &code)
    };

    yes(
        "subclass_override_runs",
        r#"
        class Speedyspec_Marked_Query extends WP_Query {
            public $marks = array();
            public function init() { $this->marks[] = 'init'; parent::init(); }
            public function fill_query_vars($query_vars) {
                $this->marks[] = 'fill_query_vars';
                return parent::fill_query_vars($query_vars);
            }
            public function parse_tax_query(&$query_vars) {
                $this->marks[] = 'parse_tax_query';
                parent::parse_tax_query($query_vars);
            }
            public function set_404() { $this->marks[] = 'set_404'; parent::set_404(); }
            public function is_main_query() { $this->marks[] = 'is_main_query'; return false; }
            public function get($query_var, $default_value = '') {
                $this->marks[] = 'get';
                return parent::get($query_var, $default_value);
            }
            protected function get_search_stopwords() { $this->marks[] = 'get_search_stopwords'; return array('foo'); }
            public function get_queried_object() {
                $this->marks[] = 'get_queried_object';
                return get_post(1);
            }
            protected function parse_search_terms($terms) {
                $this->marks[] = 'parse_search_terms';
                return N\query_parse_search_terms($this, $terms);
            }
            public function parse_query($query = '') { $this->marks[] = 'parse_query'; }
        }
        $out = array();
        // parse_query(): init(), fill_query_vars(), parse_tax_query() and set_404(); is_main_query() is asked only
        // while serving a REST request.
        $q = new Speedyspec_Marked_Query();
        N\query_parse_query($q, array('year' => '2026', 'error' => '404'));
        $out['parse_query'] = $q->marks;
        // get_queried_object() asks $this->get().
        $q = new Speedyspec_Marked_Query();
        $q->query_vars = array('cat' => '5');
        $q->is_category = true;
        N\query_get_queried_object($q);
        $out['get'] = array_values(array_unique($q->marks));
        // get_queried_object_id() asks $this->get_queried_object(), which answers post 1 without an ID.
        $q = new Speedyspec_Marked_Query();
        $id = N\query_get_queried_object_id($q);
        $out['get_queried_object'] = array($q->marks, $id);
        // parse_search(): is_main_query() where $_GET['s'] is empty, then parse_search_terms(), whose native asks
        // get_search_stopwords().
        $q = new Speedyspec_Marked_Query();
        $sql = N\query_parse_search($q, SEARCH_VARS, null);
        $out['parse_search'] = array($q->marks, substr_count($sql, 'LIKE'));
        // parse_query_vars() asks $this->parse_query(), once.
        $q = new Speedyspec_Marked_Query();
        N\query_parse_query_vars($q);
        $out['parse_query_vars'] = $q->marks;
        $expected = array(
            'parse_query' => array('init', 'fill_query_vars', 'parse_tax_query', 'set_404'),
            'get' => array('get'),
            'get_queried_object' => array(array('get_queried_object'), 0),
            'parse_search' => array(array('is_main_query', 'parse_search_terms', 'get_search_stopwords'), 6),
            'parse_query_vars' => array('parse_query'),
        );
        return $expected === $out ?: var_export($out, true);
        "#,
    );

    yes(
        "hooks_see_and_change_live_state",
        r#"
        $GLOBALS['seen'] = array();
        function speedyspec_tax_hook($q) {
            $GLOBALS['seen']['tax'] = array($q->is_date, $q->query_vars['year'], $q->query_vars['p'], $q->query_vars['cat']);
            $q->tax_query->queries[0]['operator'] = 'NOT IN';
            $q->query_vars['paged'] = 3;
        }
        function speedyspec_columns_hook($columns, $search, $q) {
            $GLOBALS['seen']['columns'] = array($q->query_vars['search_terms'], $search);
            return $columns;
        }
        add_action('parse_tax_query', 'speedyspec_tax_hook');
        add_filter('post_search_columns', 'speedyspec_columns_hook', 10, 3);
        $q = new WP_Query();
        N\query_parse_query($q, array('cat' => '5', 'year' => '2026'));
        $flags = array($q->is_category, $q->is_paged, $q->is_archive, $q->is_date);
        $s = new WP_Query();
        $s->query_vars = SEARCH_VARS;
        // The accessor is the property's, as get_posts()'s `$q = &$this->query_vars` makes it.
        N\query_parse_search($s, $s->query_vars, static function &(...$v) use ($s) {
            if ($v) { $s->query_vars = $v[0]; }
            return $s->query_vars;
        });
        $expected = array(
            'tax' => array(true, 2026, 0, '5'),
            'columns' => array(array('foo', 'bar'), 'the foo bar'),
        );
        return ($expected === $GLOBALS['seen'] && array(false, true, true, true) === $flags)
            ?: var_export(array($GLOBALS['seen'], $flags), true);
        "#,
    );

    yes(
        "unset_survives_round_trip",
        r#"
        $q = new WP_Query();
        N\query_init($q);
        $vars = (fn () => get_object_vars($this))->call($q);
        $gone = array_values(array_diff(
            array('posts', 'query', 'queried_object', 'queried_object_id', 'request', 'post', 'comments', 'comment'),
            array_keys($vars)
        ));
        // A read of an unset property reaches stock __get(), which answers null for anything but its compat fields.
        return (8 === count($gone) && !isset($q->posts) && null === $q->query && array() === $q->query_vars)
            ?: var_export(array($gone, $vars), true);
        "#,
    );

    yes(
        "private_properties_from_subclass",
        r#"
        class Speedyspec_Plain_Query extends WP_Query {}
        $sub = new Speedyspec_Plain_Query();
        $exact = new WP_Query();
        N\query_parse_query($sub, array('p' => '1'));
        N\query_parse_query($exact, array('p' => '1'));
        $private = fn () => array($this->query_vars_hash, $this->query_vars_changed);
        $slots = $private->call($sub);
        // Written in WP_Query's scope: no public property of the same name appeared on the subclass's object.
        $public = array_key_exists('query_vars_hash', get_object_vars($sub));
        return (32 === strlen($slots[0]) && false === $slots[1] && $slots === $private->call($exact)
            && $slots[0] === $sub->__get('query_vars_hash') && !$public)
            ?: var_export(array($slots, $public), true);
        "#,
    );

    yes(
        "dynamic_properties_survive",
        r#"
        $q = new WP_Query();
        $q->speedyspec_extra = array('a' => 1);
        N\query_init($q);
        N\query_parse_query($q, array('cat' => '5'));
        $sub = new class extends WP_Query { public $declared = 'kept'; };
        $sub->speedyspec_extra = 7;
        N\query_parse_query($sub, array('p' => '1'));
        return (array('a' => 1) === $q->speedyspec_extra && property_exists($q, 'speedyspec_extra')
            && 7 === $sub->speedyspec_extra && 'kept' === $sub->declared)
            ?: var_export(get_object_vars($q), true);
        "#,
    );

    yes(
        "by_reference_setter",
        r#"
        // Phase 4's WP_Query::parse_tax_query() body, the vars by reference.
        function speedyspec_parse_tax_query(WP_Query $q, &$query_vars) {
            N\query_parse_tax_query($q, $query_vars, static function &(...$v) use (&$query_vars) { if ($v) { $query_vars = $v[0]; } return $query_vars; });
        }
        function speedyspec_seen_vars($q) {
            $GLOBALS['seen'][] = $q->query_vars['category__in'] ?? 'missing';
        }
        add_action('parse_tax_query', 'speedyspec_seen_vars');
        $GLOBALS['seen'] = array();
        $q = new WP_Query();
        $q->query_vars = array('category__in' => array('3', '1', '3'));
        speedyspec_parse_tax_query($q, $q->query_vars);
        // A local variable is changed too, and the property is not: the action sees the property as it was.
        $r = new WP_Query();
        $local = array('category__in' => array('9'));
        speedyspec_parse_tax_query($r, $local);
        return (array(array(1, 3), 'missing') === $GLOBALS['seen'] && array(1, 3) === $q->query_vars['category__in']
            && array(9) === $local['category__in'] && array() === $r->query_vars)
            ?: var_export(array($GLOBALS['seen'], $q->query_vars, $local, $r->query_vars), true);
        "#,
    );

    yes(
        "exact_path_never_dispatches",
        r#"
        // A trap on the hooks the parse steps reach: none of them may run below a WP_Query method frame (a `$this->`
        // step called on the object) or below the subclass path's call helpers.
        $GLOBALS['trapped'] = array();
        $GLOBALS['fired'] = 0;
        function speedyspec_trap($value = null) {
            $GLOBALS['fired']++;
            foreach (debug_backtrace(DEBUG_BACKTRACE_IGNORE_ARGS) as $frame) {
                $function = $frame['function'] ?? '';
                if ((($frame['class'] ?? '') === 'WP_Query' && '__get' !== $function)
                    || str_starts_with($function, 'SpeedySpec\\WpQuery\\Php\\call')) {
                    $GLOBALS['trapped'][] = current_filter() . ' in ' . ($frame['class'] ?? '') . '::' . $function;
                }
            }
            return $value;
        }
        foreach (array('parse_query', 'parse_tax_query', 'set_404', 'wp_search_stopwords', 'gettext_with_context',
            'get_term', 'get_category', 'sanitize_title', 'post_search_columns') as $hook) {
            add_filter($hook, 'speedyspec_trap', 10, 1);
        }
        $q = new WP_Query();
        N\query_parse_query($q, array('cat' => '5', 'error' => '404'));
        N\query_get_queried_object_id($q);
        N\query_parse_query_vars($q);
        $s = new WP_Query();
        N\query_parse_search($s, SEARCH_VARS, null);
        N\query_parse_search_terms($s, array('the', 'foo'));
        return (array() === $GLOBALS['trapped'] && $GLOBALS['fired'] >= 8)
            ?: var_export(array($GLOBALS['trapped'], $GLOBALS['fired']), true);
        "#,
    );

    yes(
        "bound_twins_answer",
        r#"
        // PHP implementations of the ports to unported code, bound in the container, answer in place of WordPress's
        // functions: a user logged in drops the post_password clause, and a tax query port that builds nothing
        // leaves $q->tax_query null.
        class Speedyspec_Logged_In implements SpeedySpec\WpQuery\Users {
            public function is_user_logged_in(): mixed { return true; }
            public function get_current_user_id(): mixed { return 1; }
            public function current_user_can($capability, $args): mixed { return false; }
            public function get_user_by($field, $value): mixed { return false; }
            public function get_userdata($user_id): mixed { return false; }
        }
        class Speedyspec_No_Tax_Query implements SpeedySpec\WpQuery\TaxQuery {
            public function query_var_taxonomies(): mixed { return array(); }
            public function build($tax_query): mixed { return null; }
            public function get_sql($tax_query, $primary_table, $primary_id_column): mixed { return array(); }
        }
        $anonymous = N\query_parse_search(new WP_Query(), SEARCH_VARS, null);
        $container = SpeedySpec\Container\Container::getInstance();
        $container->bind('SpeedySpec\WpQuery\Users', fn () => new Speedyspec_Logged_In(), true);
        $container->bind('SpeedySpec\WpQuery\TaxQuery', fn () => new Speedyspec_No_Tax_Query(), true);
        $logged_in = N\query_parse_search(new WP_Query(), SEARCH_VARS, null);
        $q = new WP_Query();
        N\query_parse_query($q, array('cat' => '5'));
        return (str_contains($anonymous, 'post_password') && !str_contains($logged_in, 'post_password')
            && null === $q->tax_query && !$q->is_category)
            ?: var_export(array($anonymous, $logged_in, $q->tax_query), true);
        "#,
    );

    yes(
        "live_objects_cast_as_php_does",
        r#"
        // parse_tax_query()'s `(array) $query_vars['tag__in']` of objects: PHP's cast takes every property (the
        // private and protected ones too) and an ArrayObject's storage; a filter's object answer is cast the same.
        #[AllowDynamicProperties]
        class Speedyspec_Ids { private $a = '4'; protected $b = '9'; }
        $ids = new Speedyspec_Ids();
        $ids->{'5'} = '2';
        $vars = array('tag__in' => $ids, 'category__in' => new ArrayObject(array('7', '3')));
        N\query_parse_tax_query(new WP_Query(), $vars, static function &(...$v) use (&$vars) {
            if ($v) { $vars = $v[0]; }
            return $vars;
        });
        function speedyspec_object_columns() { return new ArrayObject(array('post_title')); }
        add_filter('post_search_columns', 'speedyspec_object_columns');
        $sql = N\query_parse_search(new WP_Query(), SEARCH_VARS, null);
        return (array(2, 4, 9) === $vars['tag__in'] && array(3, 7) === $vars['category__in']
            && str_contains($sql, 'post_title LIKE') && !str_contains($sql, 'post_content'))
            ?: var_export(array($vars['tag__in'], $vars['category__in'], $sql), true);
        "#,
    );

    yes(
        "aliased_search_vars_follow_callbacks",
        r#"
        // A post_search_columns callback changes the vars through the property they alias, as get_posts()'s
        // `$query_vars = &$this->query_vars` lets it: the rest of parse_search() reads its terms, and keeps its flag.
        function speedyspec_search_columns_edit($columns, $search, $q) {
            $q->query_vars['search_terms'] = array('baz');
            $q->query_vars['speedyspec_flag'] = 1;
            return $columns;
        }
        add_filter('post_search_columns', 'speedyspec_search_columns_edit', 10, 3);
        // Phase 4's WP_Query::parse_search() body, the vars by reference.
        function speedyspec_parse_search(WP_Query $q, &$query_vars) {
            return N\query_parse_search($q, $query_vars, static function &(...$v) use (&$query_vars) {
                if ($v) { $query_vars = $v[0]; }
                return $query_vars;
            });
        }
        $native = new WP_Query();
        $native->query_vars = SEARCH_VARS;
        $native_sql = speedyspec_parse_search($native, $native->query_vars);
        // Stock WordPress on the same input, the property passed by reference.
        $stock = new WP_Query();
        $stock->query_vars = SEARCH_VARS;
        $stock_sql = (fn () => $this->parse_search($this->query_vars))->call($stock);
        // A caller's own variable is not what the callback reaches: it keeps the method's terms.
        $local = SEARCH_VARS;
        $local_sql = speedyspec_parse_search(new WP_Query(), $local);
        $stock_local = SEARCH_VARS;
        $stock_local_sql = (function () use (&$stock_local) { return $this->parse_search($stock_local); })
            ->call(new WP_Query());
        return ($native_sql === $stock_sql && $native->query_vars === $stock->query_vars
            && str_contains($stock_sql, 'baz') && 1 === $stock->query_vars['speedyspec_flag']
            && $local_sql === $stock_local_sql && $local === $stock_local)
            ?: var_export(array($native_sql, $stock_sql, $native->query_vars, $stock->query_vars, $local, $stock_local), true);
        "#,
    );

    yes(
        "steps_take_wordpress_arguments",
        r#"
        // RC2 calls `$this->get( 'cat' )` and `$this->parse_query()` with no default: an override's own applies.
        class Speedyspec_Defaults_Query extends WP_Query {
            public $seen = array();
            public function get($query_var, $default_value = 'x') {
                $this->seen[] = array($query_var, func_num_args(), $default_value);
                return parent::get($query_var, $default_value);
            }
            public function parse_query($query = 'y') { $this->seen[] = array('parse_query', func_num_args(), $query); }
        }
        $q = new Speedyspec_Defaults_Query();
        $q->query_vars = array('cat' => '5');
        $q->is_category = true;
        N\query_get_queried_object($q);
        $r = new Speedyspec_Defaults_Query();
        N\query_parse_query_vars($r);
        return (array(array('cat', 1, 'x'), array('category_name', 1, 'x')) === array_slice($q->seen, 0, 2)
            && array(array('parse_query', 0, 'y')) === $r->seen)
            ?: var_export(array($q->seen, $r->seen), true);
        "#,
    );

    yes(
        "references_inside_arrays_survive",
        r#"
        // A plugin's reference inside query_vars stays one across the parse, as WordPress's in-place writes keep it.
        $y = 1;
        $q = new WP_Query();
        $q->query_vars = array('cat' => '5', 'nested' => array('a' => 1));
        $q->query_vars['speedyspec_ref'] = &$y;
        $q->query_vars['nested']['r'] = &$y;
        N\query_parse_query($q);
        $z = 1;
        $s = new WP_Query();
        $s->query_vars = array('cat' => '5', 'nested' => array('a' => 1));
        $s->query_vars['speedyspec_ref'] = &$z;
        $s->query_vars['nested']['r'] = &$z;
        $s->parse_query();
        $y = 2;
        $z = 2;
        return (2 === $q->query_vars['speedyspec_ref'] && 2 === $q->query_vars['nested']['r']
            && $q->query_vars === $s->query_vars)
            ?: var_export(array($q->query_vars, $s->query_vars), true);
        "#,
    );

    yes(
        "whole_replacements_break_references",
        r#"
        // parse_query( $query ) replaces query_vars whole (init(), then `= $this->query`, L829-L831): PHP drops the
        // references the old array held, so a plugin's variable is not written through.
        $y = 1;
        $q = new WP_Query();
        $q->query_vars = array();
        $q->query_vars['cat'] = &$y;
        N\query_parse_query($q, array('cat' => '7'));
        $z = 1;
        $s = new WP_Query();
        $s->query_vars = array();
        $s->query_vars['cat'] = &$z;
        $s->parse_query(array('cat' => '7'));
        // Changed in place (parse_query() with no argument), a reference stays one, as references_inside_arrays_survive
        // pins; a later change to the plugin's variable shows only there.
        $y2 = 1;
        $r = new WP_Query();
        $r->query_vars = array('cat' => '5');
        $r->query_vars['speedyspec_ref'] = &$y2;
        N\query_parse_query($r);
        $untouched = array($y, $z);
        $y2 = 2;
        $y = 3;
        $z = 3;
        return (array(1, 1) === $untouched && '7' === $q->query_vars['cat'] && '7' === $s->query_vars['cat']
            && $q->query_vars === $s->query_vars && 2 === $r->query_vars['speedyspec_ref'])
            ?: var_export(array($untouched, $q->query_vars['cat'], $s->query_vars['cat']), true);
        "#,
    );

    yes(
        "accessor_writes_keep_references",
        r#"
        // Phase 4's parse_search() body over the property: the method's in-place changes reach the caller's variable
        // entry by entry, so a plugin's reference inside the vars stays one, as with stock's reference.
        function speedyspec_ref_search(WP_Query $q, &$query_vars) {
            return N\query_parse_search($q, $query_vars, static function &(...$v) use (&$query_vars) {
                if ($v) { $query_vars = $v[0]; }
                return $query_vars;
            });
        }
        function speedyspec_ref_columns($columns) { return $columns; }
        add_filter('post_search_columns', 'speedyspec_ref_columns');
        $y = 1;
        $q = new WP_Query();
        $q->query_vars = SEARCH_VARS;
        $q->query_vars['speedyspec_ref'] = &$y;
        speedyspec_ref_search($q, $q->query_vars);
        $z = 1;
        $s = new WP_Query();
        $s->query_vars = SEARCH_VARS;
        $s->query_vars['speedyspec_ref'] = &$z;
        (fn () => $this->parse_search($this->query_vars))->call($s);
        $y = 2;
        $z = 2;
        return (2 === $q->query_vars['speedyspec_ref'] && $q->query_vars === $s->query_vars)
            ?: var_export(array($q->query_vars, $s->query_vars), true);
        "#,
    );

    yes(
        "subclass_steps_see_the_aliased_vars",
        r#"
        // A subclass's is_main_query() and parse_search_terms(), called inside parse_search() over the property,
        // see the vars as the method has changed them, and what they change through the property is kept.
        class Speedyspec_Watching_Query extends WP_Query {
            public $seen = array();
            public function is_main_query() {
                $this->seen[] = array('is_main_query', $this->query_vars['s'], $this->query_vars['search_terms_count'] ?? null);
                $this->query_vars['speedyspec_main'] = 1;
                return false;
            }
            protected function parse_search_terms($terms) {
                $this->seen[] = array('parse_search_terms', $this->query_vars['search_terms_count'], $this->query_vars['speedyspec_main'] ?? null);
                $this->query_vars['speedyspec_terms'] = 1;
                return parent::parse_search_terms($terms);
            }
        }
        function speedyspec_watched_search(WP_Query $q, &$query_vars) {
            return N\query_parse_search($q, $query_vars, static function &(...$v) use (&$query_vars) {
                if ($v) { $query_vars = $v[0]; }
                return $query_vars;
            });
        }
        $vars = array('s' => 'the\\ foo bar', 'sentence' => '', 'exact' => '', 'search_columns' => array());
        $q = new Speedyspec_Watching_Query();
        $q->query_vars = $vars;
        $sql = speedyspec_watched_search($q, $q->query_vars);
        $s = new Speedyspec_Watching_Query();
        $s->query_vars = $vars;
        $stock_sql = (fn () => $this->parse_search($this->query_vars))->call($s);
        return ($q->seen === $s->seen && $q->query_vars === $s->query_vars && $sql === $stock_sql
            && 1 === $q->query_vars['speedyspec_main'] && 1 === $q->query_vars['speedyspec_terms'])
            ?: var_export(array($q->seen, $s->seen, $q->query_vars, $s->query_vars), true);
        "#,
    );

    yes(
        "query_copy_shares_references",
        r#"
        // parse_query() with no argument on a query whose $query is not set: `$this->query = $this->query_vars`
        // (L833) shares the vars' references, both ways, and a write the method makes through one (`p`) shows in both
        // properties. On the class itself and on a subclass's object.
        class Speedyspec_Copy_Query extends WP_Query {}
        $run = static function (string $class, bool $native) {
            $y = 1;
            $p = '12abc';
            $q = new $class();
            $q->query_vars = array('cat' => '5');
            $q->query_vars['speedyspec_ref'] = &$y;
            $q->query_vars['p'] = &$p;
            $native ? N\query_parse_query($q) : $q->parse_query();
            $after = array($p, $q->query['p'], $q->query_vars['p']);
            $y = 2;
            $followed = array($q->query['speedyspec_ref'], $q->query_vars['speedyspec_ref']);
            $q->query['speedyspec_ref'] = 9;
            return array($after, $followed, $y, $q->query_vars['speedyspec_ref'], $q->query, $q->query_vars);
        };
        $out = array();
        foreach (array('WP_Query', 'Speedyspec_Copy_Query') as $class) {
            $native = $run($class, true);
            $stock = $run($class, false);
            $out[$class] = $native === $stock && array(12, 12, 12) === $native[0] && array(2, 2) === $native[1]
                && 9 === $native[2] && 9 === $native[3];
        }
        return array('WP_Query' => true, 'Speedyspec_Copy_Query' => true) === $out
            ?: var_export(array($out, $run('WP_Query', true), $run('WP_Query', false)), true);
        "#,
    );

    yes(
        "parse_query_keeps_argument_references",
        r#"
        // Phase 4's parse_query() body: wp_parse_args() hands an array on as it is, so $this->query and
        // $this->query_vars hold the caller's references (L830-L831), and a write the method makes through one (`p`)
        // reaches the caller's variable. On the class itself and on a subclass's object, with the argument alone
        // ('native') and with its accessor ('accessor').
        class Speedyspec_Argument_Query extends WP_Query {}
        function speedyspec_parse_query(WP_Query $q, $query = '') {
            N\query_parse_query($q, $query, static function &() use (&$query) { return $query; });
        }
        $parse = static function (WP_Query $q, $query, string $how) {
            match ($how) {
                'stock' => $q->parse_query($query),
                'native' => N\query_parse_query($q, $query),
                'accessor' => speedyspec_parse_query($q, $query),
            };
        };
        $run = static function (string $class, string $how) use ($parse) {
            $y = 1;
            $p = '12abc';
            $old = 1;
            $q = new $class();
            $q->query_vars['speedyspec_old'] = &$old;
            $query = array('cat' => '5', 'speedyspec_ref' => &$y, 'p' => &$p);
            $parse($q, $query, $how);
            $after = array($p, $q->query['p'], $q->query_vars['p'], $query['p']);
            $y = 2;
            $followed = array($q->query['speedyspec_ref'], $q->query_vars['speedyspec_ref']);
            $q->query_vars['speedyspec_ref'] = 9;
            return array($after, $followed, $y, $old, $q->query, $q->query_vars);
        };
        $out = array();
        foreach (array('WP_Query', 'Speedyspec_Argument_Query') as $class) {
            $stock = $run($class, 'stock');
            foreach (array('native', 'accessor') as $how) {
                $native = $run($class, $how);
                $out[$class . ' ' . $how] = $native === $stock && array(12, 12, 12, 12) === $native[0]
                    && array(2, 2) === $native[1] && 9 === $native[2] && 1 === $native[3];
            }
        }
        // An object's properties are handed on the same way.
        $object = static function (string $how) use ($parse) {
            $y = 1;
            $o = new stdClass();
            $o->cat = '5';
            $o->speedyspec_ref = &$y;
            $q = new WP_Query();
            $parse($q, $o, $how);
            $y = 2;
            return array($q->query['speedyspec_ref'], $q->query_vars['speedyspec_ref'], $q->query, $q->query_vars);
        };
        foreach (array('native', 'accessor') as $how) {
            $native = $object($how);
            $out['object ' . $how] = $native === $object('stock') && 2 === $native[0] && 2 === $native[1];
        }
        // A NAN in the array is not equal to itself in PHP; the array is handed on as it is all the same.
        $nan = static function (string $how) use ($parse) {
            $y = 1;
            $q = new WP_Query();
            $parse($q, array('speedyspec_nan' => NAN, 'speedyspec_ref' => &$y), $how);
            $y = 2;
            return array(
                is_nan($q->query['speedyspec_nan']), is_nan($q->query_vars['speedyspec_nan']),
                $q->query['speedyspec_ref'], $q->query_vars['speedyspec_ref'],
            );
        };
        foreach (array('stock', 'native', 'accessor') as $how) {
            $out['nan ' . $how] = array(true, true, 2, 2) === $nan($how);
        }
        // A string is parsed, not handed on: nothing changes there.
        $t = new WP_Query();
        speedyspec_parse_query($t, 'cat=5&p=12abc');
        $u = new WP_Query();
        $u->parse_query('cat=5&p=12abc');
        $out['string'] = $t->query === $u->query && $t->query_vars === $u->query_vars;
        return (10 === count($out) && array(true) === array_values(array_unique($out)))
            ?: var_export(array($out, $run('WP_Query', 'native'), $run('WP_Query', 'stock')), true);
        "#,
    );

    yes(
        "set_keeps_value_references",
        r#"
        // Phase 4's set() body: `$this->query_vars[ $query_var ] = $value` copies the array, and PHP's copy shares
        // the references inside it.
        function speedyspec_set(WP_Query $q, $query_var, $value) {
            N\query_set($q, $query_var, $value, static function &() use (&$value) { return $value; });
        }
        $run = static function (string $how) {
            $set = static function (WP_Query $q, $query_var, $value) use ($how) {
                match ($how) {
                    'stock' => $q->set($query_var, $value),
                    'native' => N\query_set($q, $query_var, $value),
                    'accessor' => speedyspec_set($q, $query_var, $value),
                };
            };
            $y = 1;
            $q = new WP_Query();
            $q->query_vars = array('cat' => '5');
            $value = array('a' => &$y, 'deep' => array('b' => &$y), 'c' => 3);
            $set($q, 'speedyspec_list', $value);
            $set($q, 'speedyspec_plain', 'x');
            $y = 2;
            $followed = array($q->query_vars['speedyspec_list']['a'], $q->query_vars['speedyspec_list']['deep']['b']);
            $q->query_vars['speedyspec_list']['a'] = 9;
            return array($followed, $y, $q->query_vars);
        };
        $native = $run('native');
        $stock = $run('stock');
        return ($native === $stock && $run('accessor') === $stock && array(2, 2) === $native[0] && 9 === $native[1])
            ?: var_export(array($native, $stock), true);
        "#,
    );

    yes(
        "answers_keep_references",
        r#"
        // get() returns the entry, or the default, as it is, and get_search_stopwords() the property: PHP's copy of
        // an array shares the references inside it, both ways. fill_query_vars() answers its own copy of its
        // argument, filled.
        $run = static function (bool $native) {
            $get = static fn (WP_Query $q, ...$args) => $native ? N\query_get($q, ...$args) : $q->get(...$args);
            $y = 1;
            $w = 1;
            $q = new WP_Query();
            $q->query_vars = array('cat' => '5', 'speedyspec_null' => null);
            $q->query_vars['speedyspec_list'] = array('a' => &$y, 'deep' => array('b' => &$y));
            $default = array('d' => &$w);
            $hit = $get($q, 'speedyspec_list');
            $miss = $get($q, 'speedyspec_missing', $default);
            $null = $get($q, 'speedyspec_null', $default);
            $y = 2;
            $w = 2;
            $followed = array($hit['a'], $hit['deep']['b'], $miss['d'], $null['d']);
            $hit['a'] = 8;
            $miss['d'] = 9;
            $plain = array($get($q, 'cat'), $get($q, 'speedyspec_missing'), $get($q, 'speedyspec_missing', 7));
            (function () use (&$y) { $this->stopwords = array('the', 'r' => &$y); })->call($q);
            $stopwords = $native
                ? N\query_get_search_stopwords($q)
                : (fn () => $this->get_search_stopwords())->call($q);
            $y = 3;
            $filled_in = array('cat' => '5');
            $filled_in['r'] = &$w;
            $filled = $native ? N\query_fill_query_vars($q, $filled_in) : $q->fill_query_vars($filled_in);
            $w = 4;
            return array($followed, $y, $w, $plain, $stopwords, $filled, $filled_in, $q->query_vars);
        };
        $native = $run(true);
        $stock = $run(false);
        return ($native === $stock && array(2, 2, 2, 2) === $native[0] && 3 === $native[4]['r']
            && 4 === $native[5]['r'] && '' === $native[5]['error'] && !isset($native[6]['error']))
            ?: var_export(array($native, $stock), true);
        "#,
    );

    yes(
        "fill_override_answer_decides_references",
        r#"
        // `$this->query_vars = $this->fill_query_vars( $this->query_vars )` (L836) keeps the references the answer
        // holds: an override that changes its argument keeps them, one that builds a new array drops them.
        class Speedyspec_Kept_Fill extends WP_Query {
            public function fill_query_vars($query_vars) {
                $query_vars = parent::fill_query_vars($query_vars);
                $query_vars['speedyspec_extra'] = 1;
                return $query_vars;
            }
        }
        class Speedyspec_Fresh_Fill extends WP_Query {
            public function fill_query_vars($query_vars) {
                $fresh = array();
                foreach (parent::fill_query_vars($query_vars) as $key => $value) {
                    $fresh[$key] = $value;
                }
                return $fresh;
            }
        }
        $run = static function (string $class, bool $native) {
            $y = 1;
            $q = new $class();
            $q->query_vars = array('cat' => '5');
            $q->query_vars['speedyspec_ref'] = &$y;
            $native ? N\query_parse_query($q) : $q->parse_query();
            $y = 2;
            return array($q->query_vars['speedyspec_ref'], $q->query['speedyspec_ref'], $q->query, $q->query_vars);
        };
        $kept = $run('Speedyspec_Kept_Fill', true);
        $fresh = $run('Speedyspec_Fresh_Fill', true);
        return ($kept === $run('Speedyspec_Kept_Fill', false) && $fresh === $run('Speedyspec_Fresh_Fill', false)
            && 2 === $kept[0] && 1 === $fresh[0] && 2 === $fresh[1] && 1 === $kept[3]['speedyspec_extra'])
            ?: var_export(array($kept, $fresh, $run('Speedyspec_Fresh_Fill', false)), true);
        "#,
    );

    yes(
        "fill_query_vars_fills_the_callers_variable",
        r#"
        // Phase 4's fill_query_vars() body: the missing vars are written into the method's own copy of its argument,
        // so the references PHP's copy shares are in the answer, as they are in stock's.
        function speedyspec_fill(WP_Query $q, $query_vars) {
            N\query_fill_query_vars($q, $query_vars, static function &(...$v) use (&$query_vars) {
                if ($v) { $query_vars = $v[0]; }
                return $query_vars;
            });
            return $query_vars;
        }
        $run = static function (bool $native) {
            $y = 1;
            $q = new WP_Query();
            $in = array('cat' => '5', 'm' => null);
            $in['speedyspec_ref'] = &$y;
            $out = $native ? speedyspec_fill($q, $in) : $q->fill_query_vars($in);
            $y = 2;
            return array($out['speedyspec_ref'], $out, $in);
        };
        $native = $run(true);
        $stock = $run(false);
        $plain = N\query_fill_query_vars(new WP_Query(), array('cat' => '5'));
        return ($native === $stock && 2 === $native[0] && '' === $native[1]['m'] && null === $native[2]['m']
            && $plain === (new WP_Query())->fill_query_vars(array('cat' => '5')))
            ?: var_export(array($native, $stock), true);
        "#,
    );

    support::finish(failures);
}

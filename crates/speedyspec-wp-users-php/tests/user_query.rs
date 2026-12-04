//! The native `WP_User_Query`, `get_users()` and the user counts in a worker over the prepared release, with
//! `compat/users-query`'s fixture loaded: the class has WordPress 7.2-RC2's shape, wpdb's placeholder escape stays out
//! of the cache key, a subclass's overrides run in RC2's order, callbacks change the object as in WordPress, the cache
//! round-trips, the private properties behave through the magic methods, the meta query is PHP's own object, and a
//! capability query makes `$wp_roles` when it is unset. PHP boots once per process (`harness = false`); each case is
//! a request.
//!
//! Needs MySQL (`SPEEDYSPEC_TEST_MYSQL_URL`); without it the test reports that it was skipped.

mod support;

fn main() {
    let Some(url) = support::mysql("users_query") else {
        return;
    };
    let booted = support::boot(&url);
    let php = &booted.php;
    let root = support::prepared();
    let setup = support::area_fixture_code("users-query", &root, false);
    let mut failures = 0;
    let mut yes = |name: &str, code: &str| support::yes(php, &setup, &mut failures, name, code);

    yes(
        "class_is_whole",
        "$c = new ReflectionClass('WP_User_Query'); \
         $vis = fn ($m) => $m->isPublic() ? 'public' : ($m->isPrivate() ? 'private' : 'protected'); \
         $props = array(); foreach ($c->getProperties() as $p) { $props[$p->getName()] = $vis($p); } \
         $want_props = array('query_vars' => 'public', 'results' => 'private', 'total_users' => 'private', \
             'meta_query' => 'public', 'request' => 'public', 'compat_fields' => 'private', 'query_fields' => 'public', \
             'query_from' => 'public', 'query_where' => 'public', 'query_orderby' => 'public', 'query_limit' => 'public'); \
         $defaults = $c->getDefaultProperties(); \
         $want_defaults = array('query_vars' => array(), 'results' => null, 'total_users' => 0, 'meta_query' => false, \
             'request' => null, 'compat_fields' => array('results', 'total_users'), 'query_fields' => null, \
             'query_from' => null, 'query_where' => null, 'query_orderby' => null, 'query_limit' => null); \
         $methods = array(); foreach ($c->getMethods() as $m) { $methods[$m->getName()] = $vis($m) . ($m->isStatic() ? ' static' : ''); } \
         ksort($methods); \
         $want_methods = array('__call' => 'public', '__construct' => 'public', '__get' => 'public', '__isset' => 'public', \
             '__set' => 'public', '__unset' => 'public', 'fill_query_vars' => 'public static', \
             'generate_cache_key' => 'protected', 'get' => 'public', 'get_cache_last_changed' => 'protected', \
             'get_results' => 'public', 'get_search_sql' => 'protected', 'get_total' => 'public', \
             'parse_order' => 'protected', 'parse_orderby' => 'protected', 'prepare_query' => 'public', \
             'query' => 'public', 'set' => 'public'); \
         $sig = function ($f) { $out = array(); foreach ($f->getParameters() as $p) { \
             $out[] = $p->getName() . ($p->isDefaultValueAvailable() ? '=' . var_export($p->getDefaultValue(), true) : '') \
                 . ($p->hasType() ? ':' . $p->getType() : ''); } return implode(',', $out); }; \
         $method_sigs = array('__construct' => 'query=NULL', 'prepare_query' => \"query=array (\\n)\", \
             'get_search_sql' => 'search,columns,wild=false', 'generate_cache_key' => 'deprecated:array,sql', \
             'get_cache_last_changed' => 'args:array', 'parse_orderby' => 'orderby', 'parse_order' => 'order', \
             'fill_query_vars' => 'args', 'get' => 'query_var', 'set' => 'query_var,value', '__call' => 'name,arguments'); \
         foreach ($method_sigs as $m => $want) { if ($sig($c->getMethod($m)) !== $want) { return 'method ' . $m . ': ' . $sig($c->getMethod($m)); } } \
         $functions = array('get_users' => \"args=array (\\n)\", 'count_users' => \"strategy='time',site_id=NULL\", \
             'get_user_count' => 'network_id=NULL', 'wp_is_large_user_count' => 'network_id=NULL', \
             'wp_maybe_update_user_counts' => 'network_id=NULL', 'wp_update_user_counts' => 'network_id=NULL', \
             'wp_schedule_update_user_counts' => '', 'wp_get_users_with_no_role' => 'site_id=NULL', \
             'count_user_posts' => \"userid,post_type='post',public_only=false\", \
             'count_many_users_posts' => \"users,post_type='post',public_only=false\"); \
         foreach ($functions as $f => $want) { $r = new ReflectionFunction($f); \
             if ($sig($r) !== $want || 'speedyspec://wp-users-query' !== $r->getFileName()) { return 'function ' . $f . ': ' . $sig($r) . ' ' . $r->getFileName(); } } \
         return $props === $want_props && $defaults === $want_defaults && $methods === $want_methods \
             && 1 === count($c->getAttributes('AllowDynamicProperties')) && !$c->isInternal() \
             && 'speedyspec://wp-users-query' === $c->getFileName();",
    );

    yes(
        "placeholder_escape_round_trips",
        "global $wpdb; $ph = $wpdb->placeholder_escape(); $seen = null; \
         $watch = function ($q) use (&$seen) { $seen = $q->query_where; }; add_action('pre_user_query', $watch); \
         $sent = array(); $log = function ($sql) use (&$sent) { $sent[] = $sql; return $sql; }; add_filter('query', $log); \
         $q = new WP_User_Query(array('search' => '*50%_off*', 'fields' => 'ID')); \
         $first = count($sent); \
         $again = new WP_User_Query(array('search' => '*50%_off*', 'fields' => 'ID')); \
         $key = 'get_users:' . md5($wpdb->remove_placeholder_escape($q->request)); \
         $entry = wp_cache_get($key, 'user-queries'); \
         return str_contains($seen, $ph) && str_contains($q->query_where, $ph) && $q->request === $again->request \
             && is_array($entry) && isset($entry['data']['user_data']) && 2 === $first && count($sent) === $first \
             && $again->get_results() === $q->get_results();",
    );

    yes(
        "subclass_steps_run",
        "class Guide_User_Query extends WP_User_Query { public static $log = array(); \
             public function prepare_query($query = array()) { self::$log[] = 'prepare_query'; parent::prepare_query($query); } \
             public function query() { self::$log[] = 'query'; parent::query(); } \
             public static function fill_query_vars($args) { self::$log[] = 'fill_query_vars'; return parent::fill_query_vars($args); } \
             protected function parse_orderby($orderby) { self::$log[] = 'parse_orderby ' . $orderby . ' ' . $this->query_from; return parent::parse_orderby($orderby); } \
             protected function get_search_sql($search, $columns, $wild = false) { self::$log[] = 'get_search_sql ' . $search . ' ' . $wild; return ' AND 2=2' . parent::get_search_sql($search, $columns, $wild); } \
             protected function generate_cache_key(array $deprecated, $sql) { self::$log[] = 'generate_cache_key'; return 'guide:' . parent::generate_cache_key($deprecated, $sql); } } \
         $q = new Guide_User_Query(array('search' => 'ed*', 'orderby' => 'login email', 'fields' => 'ID')); \
         $want = array('prepare_query', 'fill_query_vars', 'fill_query_vars', 'parse_orderby login FROM wp_users', \
             'parse_orderby email FROM wp_users', 'get_search_sql ed trailing', 'query', 'generate_cache_key'); \
         return $want === Guide_User_Query::$log && str_contains($q->query_where, ' AND 2=2 AND (') \
             && is_array(wp_cache_get('guide:get_users:' . md5($GLOBALS['wpdb']->remove_placeholder_escape($q->request)), 'user-queries')) \
             ? true : json_encode(Guide_User_Query::$log);",
    );

    yes(
        "callbacks_change_the_query",
        "function guide_unset($q) { unset($q->query_vars['number'], $q->query_vars['fields']); } \
         add_action('pre_get_users', 'guide_unset'); \
         $a = new WP_User_Query(array('number' => 2, 'fields' => 'ID')); \
         remove_action('pre_get_users', 'guide_unset'); \
         $refilled = 'all' === $a->query_vars['fields'] && '' === $a->query_vars['number'] && null === $a->query_limit \
             && $a->get_results()[0] instanceof WP_User; \
         function guide_fields($q) { $q->query_vars['fields'] = 'display_name'; } \
         add_action('pre_get_users', 'guide_fields'); \
         $b = new WP_User_Query(array('fields' => 'ID')); \
         remove_action('pre_get_users', 'guide_fields'); \
         function guide_where($q) { $q->query_where .= ' AND 1=1'; } \
         add_action('pre_user_query', 'guide_where'); \
         $c = new WP_User_Query(array('fields' => 'ID')); \
         remove_action('pre_user_query', 'guide_where'); \
         function guide_pre($results, $q) { $q->total_users = 1; return array(555); } \
         add_filter('users_pre_query', 'guide_pre', 10, 2); \
         $d = new WP_User_Query(array('fields' => 'ID')); \
         remove_filter('users_pre_query', 'guide_pre', 10); \
         return $refilled && str_starts_with($b->request, 'SELECT SQL_CALC_FOUND_ROWS wp_users.display_name') \
             && str_contains($c->request, 'WHERE 1=1 AND 1=1') && array(555) === $d->get_results() && 1 === $d->get_total();",
    );

    yes(
        "cache_round_trip",
        "$sent = 0; $count = function ($sql) use (&$sent) { if (str_starts_with($sql, 'SELECT SQL_CALC_FOUND_ROWS')) { $sent++; } return $sql; }; \
         add_filter('query', $count); \
         $args = array('fields' => 'ID', 'role' => 'editor'); \
         new WP_User_Query($args); new WP_User_Query($args); $before = $sent; \
         wp_update_user(array('ID' => $GLOBALS['speedyspec_compat_users_ids']['user:ed'], 'display_name' => 'Zed')); \
         new WP_User_Query($args); \
         return 1 === $before && 2 === $sent;",
    );

    yes(
        "compat_fields",
        "final class Guide_Notices implements SpeedySpec\\WpUsers\\Notices { public static $raised = array(); \
             public function doing_it_wrong($f, $m, $v) {} public function deprecated_function($f, $v, $r) {} \
             public function deprecated_hook($h, $v, $r) {} public function deprecated_argument($f, $v, $m) {} \
             public function trigger_error($f, $m, $l) { self::$raised[] = array($f, $m, $l); } } \
         SpeedySpec\\Container\\Container::getInstance()->bind('SpeedySpec\\WpUsers\\Notices', fn () => new Guide_Notices(), true); \
         $q = new WP_User_Query(array('fields' => 'ID', 'include' => array($GLOBALS['speedyspec_compat_users_ids']['user:ed']))); \
         $got = array($GLOBALS['speedyspec_compat_users_ids']['user:ed'] . '') === array_map('strval', $q->results) && 1 === $q->total_users; \
         $q->total_users = 7; $set = 7 === $q->get_total(); \
         $isset = isset($q->results) && !isset($q->foo); \
         unset($q->total_users); $unset = !isset($q->total_users); \
         $foo = $q->foo; $q->foo = 1; unset($q->foo); \
         $want = array( \
             array('WP_User_Query::__get', 'The property `foo` is not declared. Getting a dynamic property is deprecated since version 6.4.0! Instead, declare the property on the class.', E_USER_DEPRECATED), \
             array('WP_User_Query::__isset', 'The property `foo` is not declared. Checking `isset()` on a dynamic property is deprecated since version 6.4.0! Instead, declare the property on the class.', E_USER_DEPRECATED), \
             array('WP_User_Query::__get', 'The property `foo` is not declared. Getting a dynamic property is deprecated since version 6.4.0! Instead, declare the property on the class.', E_USER_DEPRECATED), \
             array('WP_User_Query::__set', 'The property `foo` is not declared. Setting a dynamic property is deprecated since version 6.4.0! Instead, declare the property on the class.', E_USER_DEPRECATED), \
             array('WP_User_Query::__unset', 'A property `foo` is not declared. Unsetting a dynamic property is deprecated since version 6.4.0! Instead, declare the property on the class.', E_USER_DEPRECATED)); \
         $raised = Guide_Notices::$raised; \
         return $got && $set && $isset && $unset && null === $foo && $raised === array($want[1], $want[2], $want[3], $want[4]) \
             && \" AND (ID = 'a')\" === $q->get_search_sql('a', array('ID')) && false === $q->nope() ? true : json_encode($raised);",
    );

    yes(
        "meta_query_is_real",
        "$q = new WP_User_Query(array('meta_key' => 'rank', 'fields' => 'ID')); \
         $clauses = $q->meta_query->get_clauses(); \
         return $q->meta_query instanceof WP_Meta_Query && 1 === count($clauses) && 'rank' === reset($clauses)['key'];",
    );

    yes(
        "roles_made_when_unset",
        "unset($GLOBALS['wp_roles']); \
         $users = get_users(array('capability' => 'edit_posts', 'fields' => 'ID')); \
         return 6 === count($users) && isset($GLOBALS['wp_roles']) && $GLOBALS['wp_roles'] instanceof WP_Roles;",
    );

    yes(
        "users_pre_query_ids_build_users",
        "function guide_pre_all($r, $q) { return array(555); } add_filter('users_pre_query', 'guide_pre_all', 10, 2); \
         $r = (new WP_User_Query(array('fields' => 'all')))->get_results(); \
         return 1 === count($r) && $r[0] instanceof WP_User && 0 === $r[0]->ID;",
    );
    // A users_pre_query answer of live objects: RC2's `new WP_User( $userid, … )` takes a WP_User (L889-L893), and
    // the `id` copy writes onto the very rows the filter answered (L880-L884).
    yes(
        "users_pre_query_live_users_build_users",
        "function guide_pre_live_users($r, $q) { return array(get_userdata($GLOBALS['speedyspec_compat_users_ids']['user:ed'])); } \
         add_filter('users_pre_query', 'guide_pre_live_users', 10, 2); \
         $r = (new WP_User_Query(array('fields' => 'all')))->get_results(); \
         remove_filter('users_pre_query', 'guide_pre_live_users', 10); \
         return 1 === count($r) && $r[0] instanceof WP_User \
             && $GLOBALS['speedyspec_compat_users_ids']['user:ed'] === $r[0]->ID ? true : var_export($r, true);",
    );
    // all_with_meta keys by the answer (`$r[ $userid ]`), and an object is no array key in PHP 8.
    yes(
        "users_pre_query_live_users_as_keys_throw",
        "function guide_pre_live_keys($r, $q) { return array(get_userdata($GLOBALS['speedyspec_compat_users_ids']['user:ed'])); } \
         add_filter('users_pre_query', 'guide_pre_live_keys', 10, 2); \
         $threw = null; \
         try { new WP_User_Query(array('fields' => 'all_with_meta')); } catch (TypeError $e) { $threw = $e->getMessage(); } \
         remove_filter('users_pre_query', 'guide_pre_live_keys', 10); \
         return 'Cannot access offset of type WP_User on array' === $threw ? true : var_export($threw, true);",
    );
    yes(
        "users_pre_query_live_rows_get_id",
        "function guide_pre_live_rows($r, $q) { $row = new stdClass(); $row->ID = '42'; $row->user_login = 'guide'; \
             $GLOBALS['guide_row'] = $row; return array($row); } \
         add_filter('users_pre_query', 'guide_pre_live_rows', 10, 2); \
         $r = (new WP_User_Query(array('fields' => array('ID', 'user_login'))))->get_results(); \
         remove_filter('users_pre_query', 'guide_pre_live_rows', 10); \
         return 1 === count($r) && $r[0] === $GLOBALS['guide_row'] && '42' === $r[0]->id ? true : var_export($r, true);",
    );
    // A get_meta_sql callback's change to its $context is kept: RC2 appends with `.=` (L625-L626).
    yes(
        "meta_sql_context_change_kept",
        "function guide_meta_where($sql, $queries, $type, $table, $column, $context) { \
             if ($context instanceof WP_User_Query) { $context->query_where .= ' AND 1=0'; } return $sql; } \
         add_filter('get_meta_sql', 'guide_meta_where', 10, 6); \
         $q = new WP_User_Query(array('meta_key' => 'rank', 'fields' => 'ID')); \
         remove_filter('get_meta_sql', 'guide_meta_where', 10); \
         return str_starts_with($q->query_where, 'WHERE 1=1 AND 1=0') && array() === $q->get_results() \
             ? true : $q->query_where;",
    );
    // A user_search_columns callback's change to query_vars is read by exclude and date_query (`$qv` is a reference
    // to `$this->query_vars`, L746-L759).
    yes(
        "search_columns_query_vars_change_kept",
        "function guide_search_exclude($columns, $search, $q) { \
             $q->query_vars['exclude'] = array($GLOBALS['speedyspec_compat_users_ids']['user:ed']); \
             $q->query_vars['date_query'] = array(array('before' => '2000-01-01')); return $columns; } \
         add_filter('user_search_columns', 'guide_search_exclude', 10, 3); \
         $q = new WP_User_Query(array('search' => 'e', 'fields' => 'ID')); \
         remove_filter('user_search_columns', 'guide_search_exclude', 10); \
         $ed = $GLOBALS['speedyspec_compat_users_ids']['user:ed']; \
         return str_contains($q->query_where, 'wp_users.ID NOT IN (' . $ed . ')') \
             && str_contains($q->query_where, 'wp_users.user_registered <') ? true : $q->query_where;",
    );
    // The counts and their wiring (default-filters.php L117-L122, ms-default-filters.php L91-L92).
    yes(
        "count_wiring",
        "return 10 === has_action('admin_init', 'wp_schedule_update_user_counts') \
             && 10 === has_action('wp_update_user_counts', 'wp_schedule_update_user_counts') \
             && 10 === has_action('user_register', 'wp_maybe_update_user_counts') \
             && 10 === has_action('deleted_user', 'wp_maybe_update_user_counts') \
             && false === has_action('wp_update_user_counts', 'wp_update_user_counts');",
    );
    yes(
        "maybe_update_on_register",
        "update_option('user_count', 3); \
         wp_insert_user(array('user_login' => 'guide_new', 'user_pass' => 'x', 'user_email' => 'guide_new@example.org')); \
         $after = (int) get_option('user_count'); \
         add_filter('enable_live_network_counts', '__return_false'); \
         wp_insert_user(array('user_login' => 'guide_newer', 'user_pass' => 'x', 'user_email' => 'guide_newer@example.org')); \
         return 13 === $after && 13 === (int) get_option('user_count');",
    );
    let multisite = support::area_fixture_code("users-query", &root, true);
    support::yes(
        php,
        &multisite,
        &mut failures,
        "count_wiring_on_multisite",
        "return did_action('ms_loaded') > 0 && false === has_action('admin_init', 'wp_schedule_update_user_counts') \
             && false === has_action('wp_update_user_counts', 'wp_schedule_update_user_counts') \
             && 10 === has_action('user_register', 'wp_maybe_update_user_counts') \
             && 10 === has_action('deleted_user', 'wp_maybe_update_user_counts');",
    );
    support::yes(
        php,
        &multisite,
        &mut failures,
        "counts_on_multisite",
        "$guide_switches = array(); $seen = function ($new, $old) use (&$guide_switches) { $guide_switches[] = array($new, $old); }; \
         add_action('switch_blog', $seen, 10, 2); \
         $time = count_users('time', '1'); \
         $sent = 0; $count = function ($sql) use (&$sent) { $sent++; return $sql; }; add_filter('query', $count, PHP_INT_MAX); \
         $abc = get_user_count('abc'); $none = $sent; \
         $many = count_many_users_posts(array('3', 0, 3)); \
         return array(array('1', 1), array(1, 1)) === $guide_switches && 11 === $time['total_users'] \
             && 0 === $abc && 0 === $none && array(3) === array_keys($many);",
    );
    // Without WP_Meta_Query or WP_Date_Query, RC2's `new WP_Meta_Query()` (L379) and `new WP_Date_Query()` (L757)
    // are PHP's "Class not found" Error: the query fails closed rather than answering every user. The setup runs
    // without its fixture (which needs both classes); the earlier cases left the tables filled.
    let without_meta = setup_without(&root, "class-wp-meta-query.php");
    support::yes(
        php,
        &without_meta,
        &mut failures,
        "role_query_without_meta_query_throws",
        "$users = null; $threw = null; \
         try { $users = get_users(array('role' => 'administrator', 'fields' => 'ID')); } \
         catch (Error $e) { $threw = $e->getMessage(); } \
         return !class_exists('WP_Meta_Query', false) && null === $users \
             && 'Class \"WP_Meta_Query\" not found' === $threw ? true : var_export(array($users, $threw), true);",
    );
    let without_date = setup_without(&root, "class-wp-date-query.php");
    support::yes(
        php,
        &without_date,
        &mut failures,
        "date_query_without_date_query_throws",
        "$users = null; $threw = null; \
         try { $users = get_users(array('date_query' => array(array('before' => '2000-01-01')), 'fields' => 'ID')); } \
         catch (Error $e) { $threw = $e->getMessage(); } \
         return !class_exists('WP_Date_Query', false) && null === $users \
             && 'Class \"WP_Date_Query\" not found' === $threw ? true : var_export(array($users, $threw), true);",
    );
    support::finish(failures);
}

/// `compat/users-query`'s setup (without its fixture) over a copy that leaves out `wp-includes/<file>`.
fn setup_without(root: &std::path::Path, file: &str) -> String {
    let source = speedyspec_compat::compat_dir()
        .join("users-query")
        .join("setup.php");
    let text = std::fs::read_to_string(&source).expect("the setup reads");
    let line = format!("require ABSPATH . WPINC . '/{file}';\n");
    assert!(text.contains(&line), "the setup loads {file}");
    let dir = std::path::Path::new(env!("CARGO_TARGET_TMPDIR"))
        .join("users-query-without")
        .join(file);
    std::fs::create_dir_all(&dir).expect("the copy's folder is made");
    let copy = dir.join("setup.php");
    std::fs::write(&copy, text.replace(&line, "")).expect("the copy writes");
    support::area_setup_code("users-query", root, false).replace(
        &support::literal(&source.display().to_string()),
        &support::literal(&copy.display().to_string()),
    )
}

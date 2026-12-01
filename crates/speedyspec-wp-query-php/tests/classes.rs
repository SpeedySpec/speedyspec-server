//! The native classes as PHP code sees them: declared by the area with WordPress's properties, an override in a
//! subclass running where WordPress runs it, properties read live and written back without losing a plugin's own,
//! and the by-reference clause and query.
//!
//! Each case runs in a fresh request over compat/date-query/setup.php (WordPress's functions, `wpdb`, an emptied
//! options table) with the release prepared for the native classes. Needs MySQL (`SPEEDYSPEC_TEST_MYSQL_URL`).

mod support;

const PREPARE: &str = "compat_date_options_table(); wp_cache_flush(); return true;";

fn main() {
    let Some(url) = support::mysql("query_classes") else {
        return;
    };
    let booted = support::boot_stock_class(&url);
    let root = support::prepared_stock();
    let setup = format!(
        "{} {PREPARE}",
        support::setup_code("date-query", &root, false)
    );
    let php = &booted.php;
    let mut failures = 0;
    let mut yes = |name: &str, code: &str| support::yes(php, &setup, &mut failures, name, code);

    yes(
        "classes_are_native",
        r#"
        foreach (['WP_Meta_Query', 'WP_Date_Query'] as $class) {
            $reflection = new ReflectionClass($class);
            if ('speedyspec://wp-query-classes' !== $reflection->getFileName()) { return $reflection->getFileName(); }
            if (!$reflection->getAttributes('AllowDynamicProperties')) { return "$class allows no dynamic properties"; }
        }
        $declared = function (string $class): array {
            $out = [];
            foreach ((new ReflectionClass($class))->getProperties() as $p) {
                $out[$p->getName()] = [$p->isPublic() ? 'public' : 'protected', $p->getDefaultValue()];
            }
            return $out;
        };
        $meta = [
            'queries' => ['public', []], 'relation' => ['public', null], 'meta_table' => ['public', null],
            'meta_id_column' => ['public', null], 'primary_table' => ['public', null],
            'primary_id_column' => ['public', null], 'table_aliases' => ['protected', []],
            'clauses' => ['protected', []], 'has_or_relation' => ['protected', false],
        ];
        $date = [
            'queries' => ['public', []], 'relation' => ['public', 'AND'], 'column' => ['public', 'post_date'],
            'compare' => ['public', '='],
            'time_keys' => ['public', ['after', 'before', 'year', 'month', 'monthnum', 'week', 'w', 'dayofyear',
                'day', 'dayofweek', 'dayofweek_iso', 'hour', 'minute', 'second']],
        ];
        return $declared('WP_Meta_Query') === $meta && $declared('WP_Date_Query') === $date;
        "#,
    );

    yes(
        "subclass_override_runs",
        r#"
        class Speedyspec_Marked_Meta_Query extends WP_Meta_Query {
            public function get_sql_for_clause(&$clause, $parent_query, $clause_key = '') {
                $sql = parent::get_sql_for_clause($clause, $parent_query, $clause_key);
                // The properties get_sql() set are on the object while the walk runs.
                $sql['where'] = array_map(fn ($w) => "$w /*x {$this->meta_table}*/", $sql['where']);
                return $sql;
            }
        }
        class Speedyspec_Marked_Date_Query extends WP_Date_Query {
            public function build_value($compare, $value) {
                return parent::build_value($compare, $value) . ' /*x*/';
            }
        }
        $mq = new Speedyspec_Marked_Meta_Query([['key' => 'color', 'value' => 'red'], ['key' => 'size']]);
        $sql = $mq->get_sql('post', 'wp_posts', 'ID');
        $dq = new Speedyspec_Marked_Date_Query([['year' => 2026, 'monthnum' => 3]]);
        $where = $dq->get_sql();
        $clauses = $mq->get_clauses();
        return 2 === substr_count($sql['where'], '/*x wp_postmeta*/')
            && 'INNER JOIN wp_postmeta ON ( wp_posts.ID = wp_postmeta.post_id )  INNER JOIN wp_postmeta AS mt1 ON ( wp_posts.ID = mt1.post_id )' === trim($sql['join'])
            && 'mt1' === $clauses['mt1']['alias']
            && str_contains($where, 'YEAR( wp_posts.post_date ) = 2026 /*x*/')
            && str_contains($where, 'MONTH( wp_posts.post_date ) = 3 /*x*/');
        "#,
    );

    yes(
        "subclass_protected_overrides_run",
        r#"
        class Speedyspec_Aliased_Meta_Query extends WP_Meta_Query {
            public $asked = [];
            protected function find_compatible_table_alias($clause, $parent_query) {
                $this->asked[] = $clause['key'];
                return parent::find_compatible_table_alias($clause, $parent_query);
            }
            public function get_cast_for_type($type = '') {
                return 'BINARY';
            }
        }
        class Speedyspec_Column_Date_Query extends WP_Date_Query {
            public function validate_column($column) {
                return 'custom.when';
            }
            protected function get_sql_for_query($query, $depth = 0) {
                $sql = parent::get_sql_for_query($query, $depth);
                $sql['where'] .= " /*depth $depth*/";
                return $sql;
            }
        }
        $mq = new Speedyspec_Aliased_Meta_Query([['key' => 'a', 'value' => '1'], ['key' => 'b', 'value' => '2']]);
        $sql = $mq->get_sql('post', 'wp_posts', 'ID');
        $dq = new Speedyspec_Column_Date_Query([['year' => 2026], [['month' => 3], ['day' => 4]]]);
        $where = $dq->get_sql();
        return ['a', 'b'] === $mq->asked
            && str_contains($sql['where'], "CAST(mt1.meta_value AS BINARY) = '2'")
            && 'custom.when' === $dq->column
            && str_contains($where, 'YEAR( custom.when ) = 2026')
            && str_contains($where, 'MONTH( custom.when ) = 3')
            && str_contains($where, '/*depth 1*/')
            && str_ends_with($where, '/*depth 0*/');
        "#,
    );

    yes(
        "live_property_writes",
        r#"
        $mq = new WP_Meta_Query([['key' => 'first']]);
        $mq->queries = [['key' => 'second', 'value' => '2', 'compare' => '='], 'relation' => 'OR'];
        $sql = $mq->get_sql('post', 'wp_posts', 'ID');
        // A clause without its own column is compared on the property, as WordPress reads $this->column.
        $dq = new WP_Date_Query([['year' => 2026]]);
        $dq->queries = [['year' => 2025], 'relation' => 'AND'];
        $dq->column = 'post_modified';
        $where = $dq->get_sql();
        return str_contains($sql['where'], "wp_postmeta.meta_key = 'second'")
            && !str_contains($sql['where'], 'first')
            && str_contains($where, 'YEAR( wp_posts.post_modified ) = 2025')
            && 'post_modified' === $dq->column;
        "#,
    );

    yes(
        "dynamic_properties_survive",
        r#"
        $mq = new WP_Meta_Query([['key' => 'a']]);
        $mq->plugin_flag = ['kept' => true];
        $mq->relation = 'OR';
        $mq->get_sql('post', 'wp_posts', 'ID');
        $dq = new WP_Date_Query([['year' => 2026]]);
        $dq->plugin_flag = 'kept';
        $dq->get_sql();
        // get_sql() leaves the relation alone, so it keeps what the plugin wrote.
        return ['kept' => true] === $mq->plugin_flag && 'kept' === $dq->plugin_flag && 'OR' === $mq->relation;
        "#,
    );

    yes(
        "by_reference_clause",
        r#"
        $mq = new WP_Meta_Query();
        $mq->get_sql('post', 'wp_posts', 'ID');
        $clause = ['key' => 'price', 'type' => 'NUMERIC', 'value' => '10'];
        $sql = $mq->get_sql_for_clause($clause, [], 'named');
        $set = 'wp_postmeta' === $clause['alias'] && 'SIGNED' === $clause['cast'] && '=' === $clause['compare'];
        $second = ['key' => 'other'];
        $mq->get_sql_for_clause($second, [], 'named');
        // WordPress keeps each clause by reference: changing one afterwards changes get_clauses(), the first one
        // too after the second call wrote its own entry.
        $clause['later'] = 'seen';
        $second['also'] = 'seen';
        $clauses = $mq->get_clauses();
        return $set
            && ["( wp_postmeta.meta_key = 'price' AND CAST(wp_postmeta.meta_value AS SIGNED) = '10' )"] === $sql['where']
            && ['where', 'join'] === array_keys($sql)
            && ['named', 'named-1'] === array_keys($clauses)
            && 'seen' === $clauses['named']['later']
            && 'seen' === $clauses['named-1']['also'];
        "#,
    );

    yes(
        "by_reference_query",
        r#"
        class Speedyspec_Walked_Meta_Query extends WP_Meta_Query {
            public function walk(array $query): array {
                $sql = $this->get_sql_for_query($query);
                return [$sql, $query];
            }
        }
        $mq = new Speedyspec_Walked_Meta_Query();
        $mq->get_sql('post', 'wp_posts', 'ID');
        [$sql, $query] = $mq->walk([['key' => 'a', 'value' => '1'], 'relation' => 'AND']);
        return 'wp_postmeta' === $query[0]['alias'] && 'CHAR' === $query[0]['cast']
            && str_contains($sql['where'], "wp_postmeta.meta_key = 'a'");
        "#,
    );

    yes(
        "filters_given_this_see_its_current_state",
        r#"
        $GLOBALS['seen'] = [];
        $aliases = Closure::bind(static fn (WP_Meta_Query $q) => $q->table_aliases, null, WP_Meta_Query::class);
        add_filter('meta_query_find_compatible_table_alias', function ($alias, $clause, $parent, $query) use ($aliases) {
            $GLOBALS['seen'][] = [$clause['key'], $query->meta_table, $query->primary_table, $aliases($query), count($query->get_clauses())];
            return $alias;
        }, 10, 4);
        add_filter('get_date_sql', function ($where, $query) {
            $GLOBALS['seen'][] = [$query->column, array_keys($query->queries)];
            return $where;
        }, 10, 2);
        $mq = new WP_Meta_Query([['key' => 'a', 'value' => '1'], ['key' => 'b', 'value' => '2']]);
        $mq->get_sql('post', 'wp_posts', 'ID');
        $dq = new WP_Date_Query([['year' => 2026]]);
        $dq->get_sql();
        return [
            ['a', 'wp_postmeta', 'wp_posts', [], 0],
            ['b', 'wp_postmeta', 'wp_posts', ['wp_postmeta'], 1],
            ['wp_posts.post_date', [0, 'column', 'compare', 'relation']],
        ] === $GLOBALS['seen'];
        "#,
    );

    yes(
        "override_answers_are_kept_as_given",
        r#"
        class Speedyspec_Relation_Meta_Query extends WP_Meta_Query {
            public function sanitize_relation($relation) { return is_string($relation) ? 7 : ['kept']; }
        }
        $mq = new Speedyspec_Relation_Meta_Query(['relation' => 'or', ['key' => 'a', 'relation' => ['x']], ['key' => 'b']]);
        class Speedyspec_Typed_Date_Query extends WP_Date_Query {
            public $column = 5;
            public $given;
            public function validate_column($column) { $this->given = get_debug_type($column); return parent::validate_column('post_modified'); }
            public function get_compare($query) { return 9; }
        }
        $dq = new Speedyspec_Typed_Date_Query([['year' => 2026]]);
        return 7 === $mq->relation
            && ['kept'] === $mq->queries[0]['relation']
            && 'AND' === $mq->queries['relation']
            && 'int' === $dq->given
            && 'wp_posts.post_modified' === $dq->column
            && 9 === $dq->compare;
        "#,
    );

    yes(
        "properties_keep_their_types",
        r#"
        $set = Closure::bind(static function (WP_Meta_Query $q, $v) { $q->has_or_relation = $v; }, null, WP_Meta_Query::class);
        $untouched = new WP_Meta_Query();
        $set($untouched, 1);
        $untouched->sanitize_query([['key' => 'a'], ['key' => 'b']]);
        $assigned = new WP_Meta_Query();
        $set($assigned, 1);
        $assigned->sanitize_query(['relation' => 'OR', ['key' => 'a'], ['key' => 'b']]);
        $dq = new WP_Date_Query([['year' => 2026]]);
        $dq->compare = 7;
        $dq->relation = ['odd'];
        $dq->get_sql();
        $mq = new WP_Meta_Query([['key' => 'a']]);
        $mq->meta_table = 12;
        $mq->has_or_relation();
        return 1 === $untouched->has_or_relation()
            && true === $assigned->has_or_relation()
            && 7 === $dq->compare && ['odd'] === $dq->relation
            && 12 === $mq->meta_table;
        "#,
    );

    yes(
        "override_answers_used_as_arrays_raise_php_errors",
        r#"
        class Speedyspec_Answer_Meta_Query extends WP_Meta_Query {
            public $answer;
            public function get_sql_for_clause(&$clause, $parent_query, $clause_key = '') { return $this->answer; }
        }
        class Speedyspec_Answer_Date_Query extends WP_Date_Query {
            public $answer;
            protected function get_sql_for_clause($query, $parent_query) { return $this->answer; }
        }
        $messages = [];
        foreach ([null, 'abc', ['where' => []], ['where' => 'x', 'join' => []]] as $answer) {
            $mq = new Speedyspec_Answer_Meta_Query([['key' => 'a']]);
            $mq->answer = $answer;
            try { $mq->get_sql('post', 'wp_posts', 'ID'); $messages[] = 'none'; }
            catch (TypeError $e) { $messages[] = $e->getMessage(); }
        }
        $dq = new Speedyspec_Answer_Date_Query([['year' => 2026]]);
        try { $dq->get_sql(); $messages[] = 'none'; } catch (TypeError $e) { $messages[] = $e->getMessage(); }
        return [
            'count(): Argument #1 ($value) must be of type Countable|array, null given',
            'Cannot access offset of type string on string',
            'array_merge(): Argument #2 must be of type array, null given',
            'count(): Argument #1 ($value) must be of type Countable|array, string given',
            'count(): Argument #1 ($value) must be of type Countable|array, null given',
        ] === $messages ? true : $messages;
        "#,
    );

    yes(
        "step_answers_flow_on_as_given",
        r#"
        class Speedyspec_Shaped_Meta_Query extends WP_Meta_Query {
            public $clauses_answer;
            protected function get_sql_clauses() { return $this->clauses_answer ?? parent::get_sql_clauses(); }
            protected function get_sql_for_query(&$query, $depth = 0) {
                // A nested level answers empty arrays, which array_filter() drops.
                return $depth > 0 ? ['join' => [], 'where' => []] : parent::get_sql_for_query($query, $depth);
            }
        }
        $GLOBALS['seen'] = null;
        $mq = new Speedyspec_Shaped_Meta_Query();
        $mq->clauses_answer = ['join' => '', 'where' => ' AND 1=1', 'extra' => 5];
        add_filter('get_meta_sql', function ($sql) { $GLOBALS['seen'] = array_keys($sql); return $sql; });
        $extra = $mq->get_sql('post', 'wp_posts', 'ID');
        remove_all_filters('get_meta_sql');
        $mq->clauses_answer = ['join' => ['x'], 'where' => ''];
        try { $mq->get_sql('post', 'wp_posts', 'ID'); $type_error = 'none'; } catch (TypeError $e) { $type_error = $e->getMessage(); }
        $mq = new Speedyspec_Shaped_Meta_Query([['key' => 'a'], [['key' => 'b'], ['key' => 'c']]]);
        $nested = $mq->get_sql('post', 'wp_posts', 'ID');
        class Speedyspec_Shaped_Date_Query extends WP_Date_Query {
            protected function get_sql_clauses() { return ['where' => ['kept']]; }
        }
        $dq = new Speedyspec_Shaped_Date_Query([['year' => 2026]]);
        return ['join' => '', 'where' => ' AND 1=1', 'extra' => 5] === $extra
            && ['join', 'where', 'extra'] === $GLOBALS['seen']
            && 'str_contains(): Argument #1 ($haystack) must be of type string, array given' === $type_error
            && " AND ( \n  wp_postmeta.meta_key = 'a'\n)" === $nested['where']
            && ['kept'] === $dq->get_sql();
        "#,
    );

    yes(
        "filtered_sql_is_returned_as_the_filter_answered",
        r#"
        add_filter('get_meta_sql', fn ($sql) => 'plain');
        $plain = (new WP_Meta_Query([['key' => 'a']]))->get_sql('post', 'wp_posts', 'ID');
        remove_all_filters('get_meta_sql');
        add_filter('get_meta_sql', fn ($sql) => $sql + ['extra' => [1]]);
        $extra = (new WP_Meta_Query([['key' => 'a']]))->get_sql('post', 'wp_posts', 'ID');
        add_filter('get_date_sql', fn ($where) => ['where' => $where, 'n' => 2]);
        $date = (new WP_Date_Query([['year' => 2026]]))->get_sql();
        return 'plain' === $plain
            && [1] === $extra['extra'] && str_contains($extra['where'], "meta_key = 'a'")
            && 2 === $date['n'] && str_contains($date['where'], 'YEAR( wp_posts.post_date ) = 2026');
        "#,
    );

    yes(
        "objects_in_sql_convert_as_php_does",
        r#"
        class Speedyspec_Sql_Word { public function __construct(private string $word) {} public function __toString(): string { return $this->word; } }
        class Speedyspec_Object_Cast_Meta_Query extends WP_Meta_Query {
            public $cast;
            public function get_cast_for_type($type = '') { return $this->cast; }
        }
        class Speedyspec_Object_Column_Date_Query extends WP_Date_Query {
            public function validate_column($column) { return new Speedyspec_Sql_Word('custom.when'); }
        }
        $mq = new Speedyspec_Object_Cast_Meta_Query([['key' => 'a', 'value' => '1']]);
        $mq->cast = new Speedyspec_Sql_Word('DECIMAL');
        $stringable = $mq->get_sql('post', 'wp_posts', 'ID')['where'];
        $mq->cast = new stdClass();
        try { $mq->get_sql('post', 'wp_posts', 'ID'); $error = 'none'; } catch (Error $e) { $error = get_class($e) . ': ' . $e->getMessage(); }
        $date = (new Speedyspec_Object_Column_Date_Query([['year' => 2026]]))->get_sql();
        // The class's own path: a property a plugin set to an object, interpolated by a direct call.
        $exact = new WP_Meta_Query();
        $exact->get_sql('post', 'wp_posts', 'ID');
        $exact->primary_table = new Speedyspec_Sql_Word('wp_custom');
        $clause = ['key' => 'k'];
        $direct = $exact->get_sql_for_clause($clause, [], 'x');
        $exact->primary_id_column = new ArrayObject();
        $other = ['key' => 'j'];
        try { $exact->get_sql_for_clause($other, [], 'y'); $exact_error = 'none'; } catch (Error $e) { $exact_error = $e->getMessage(); }
        return str_contains($stringable, 'CAST(wp_postmeta.meta_value AS DECIMAL)')
            && 'Error: Object of class stdClass could not be converted to string' === $error
            && str_contains($date, 'YEAR( custom.when ) = 2026')
            && str_contains($direct['join'][0], 'ON ( wp_custom.ID = wp_postmeta.post_id )')
            && 'Object of class ArrayObject could not be converted to string' === $exact_error;
        "#,
    );

    // I3: get_meta_sql is not given $this, but its $context is (WP_Query passes itself, whose meta_query is this
    // very object): a callback there sees this call's state, and what it writes is kept.
    yes(
        "get_meta_sql_sees_the_query_state_through_its_context",
        r#"
        $GLOBALS['seen'] = null;
        $aliases = Closure::bind(static fn (WP_Meta_Query $q) => $q->table_aliases, null, WP_Meta_Query::class);
        add_filter('get_meta_sql', function ($sql, $queries, $type, $table, $column, $context) use ($aliases) {
            $q = $context->meta_query;
            $GLOBALS['seen'] = [array_keys($q->get_clauses()), $q->meta_table, $q->meta_id_column, $q->primary_table,
                $q->primary_id_column, $aliases($q)];
            $q->primary_table = 'written_by_the_filter';
            return $sql;
        }, 10, 6);
        $context = new stdClass();
        $context->meta_query = new WP_Meta_Query([['key' => 'a', 'value' => '1'], ['key' => 'b', 'value' => '2']]);
        $context->meta_query->get_sql('post', 'wp_posts', 'ID', $context);
        $expected = [['wp_postmeta', 'mt1'], 'wp_postmeta', 'post_id', 'wp_posts', 'ID', ['wp_postmeta', 'mt1']];
        if ($expected !== $GLOBALS['seen']) { return var_export($GLOBALS['seen'], true); }
        return 'written_by_the_filter' === $context->meta_query->primary_table
            ?: var_export($context->meta_query->primary_table, true);
        "#,
    );

    // I1: SQL text is bytes; a latin1 key, value and compare reach the SQL as they are.
    yes(
        "latin1_bytes_reach_the_sql_unchanged",
        r#"
        $mq = new WP_Meta_Query([['key' => "caf\xE9", 'value' => "\xE9t\xE9"]]);
        $meta = $mq->get_sql('post', 'wp_posts', 'ID')['where'];
        $not = new WP_Meta_Query([['key' => "caf\xE9", 'compare' => 'NOT EXISTS']]);
        $join = $not->get_sql('post', 'wp_posts', 'ID')['join'];
        $dq = new WP_Date_Query([['year' => 2026]]);
        $dq->compare = "\xE9";
        $dq->queries[0]['compare'] = 'none';
        $date = $dq->get_sql();
        $before = (new WP_Date_Query([['before' => "\xE9t\xE9"]]))->get_sql();
        $out = [
            " AND ( \n  ( wp_postmeta.meta_key = 'caf\xE9' AND wp_postmeta.meta_value = '\xE9t\xE9' )\n)" === $meta,
            " LEFT JOIN wp_postmeta ON ( wp_posts.ID = wp_postmeta.post_id AND wp_postmeta.meta_key = 'caf\xE9' )" === $join,
            " AND ( \n  YEAR( wp_posts.post_date ) \xE9 2026\n)" === $date,
            " AND ( \n  wp_posts.post_date < '1970-01-01 00:00:00'\n)" === $before,
        ];
        return [true, true, true, true] === $out ?: bin2hex(var_export([$meta, $join, $date, $before], true));
        "#,
    );

    // I2: a Stringable object where WordPress expects a string converts as PHP converts it.
    yes(
        "stringable_values_convert_as_php_does",
        r#"
        class Speedyspec_Word { public function __construct(private string $w) {} public function __toString(): string { return $this->w; } }
        $w = fn (string $s) => new Speedyspec_Word($s);
        $sql = fn (array $q) => (new WP_Meta_Query($q))->get_sql('post', 'wp_posts', 'ID')['where'];
        $dq = new WP_Date_Query([['year' => 2026]]);
        $out = [
            'key' => $sql([['key' => $w(' Ab '), 'value' => '1']]),
            'compare' => $sql([['key' => 'a', 'value' => 'x', 'compare' => $w('like')]]),
            'type' => $sql([['key' => 'a', 'value' => '5', 'type' => $w('numeric')]]),
            'like' => $sql([['key' => 'a', 'value' => $w('5_%'), 'compare' => 'LIKE']]),
            'in' => $sql([['key' => 'a', 'value' => $w('x,y'), 'compare' => 'IN']]),
            'key_in' => $sql([['key' => $w('k'), 'compare_key' => 'LIKE']]),
            'column' => $dq->validate_column($w('wp_posts.post_modified')),
            'unknown_column' => $dq->validate_column($w('comment_date')),
            'relation' => $dq->sanitize_relation($w('or')),
            'before' => $dq->build_mysql_datetime($w('2026-03')),
            'parsed' => $dq->build_mysql_datetime($w('2026-03-05 10:11:12')),
            'date_relation' => (new WP_Date_Query(['relation' => $w('or'), ['year' => 2026], ['month' => 3]]))->relation,
        ];
        $expected = [
            'key' => " AND ( \n  ( wp_postmeta.meta_key = 'Ab' AND wp_postmeta.meta_value = '1' )\n)",
            'compare' => " AND ( \n  ( wp_postmeta.meta_key = 'a' AND wp_postmeta.meta_value LIKE '{%}x{%}' )\n)",
            'type' => " AND ( \n  ( wp_postmeta.meta_key = 'a' AND CAST(wp_postmeta.meta_value AS SIGNED) = '5' )\n)",
            'like' => " AND ( \n  ( wp_postmeta.meta_key = 'a' AND wp_postmeta.meta_value LIKE '{%}5\\\\_\\\\{%}{%}' )\n)",
            'in' => " AND ( \n  ( wp_postmeta.meta_key = 'a' AND wp_postmeta.meta_value IN ('x','y') )\n)",
            'key_in' => " AND ( \n  wp_postmeta.meta_key LIKE '{%}k{%}'\n)",
            'column' => 'wp_posts.post_modified',
            'unknown_column' => 'wp_posts.post_date',
            'relation' => 'OR',
            'before' => '2026-03-01 00:00:00',
            'parsed' => '2026-03-05 10:11:12',
            'date_relation' => 'OR',
        ];
        global $wpdb;
        $out = array_map(fn ($v) => is_string($v) ? $wpdb->remove_placeholder_escape($v) : $v, $out);
        $expected = array_map(fn ($v) => str_replace('{%}', '%', $v), $expected);
        return $expected === $out ?: var_export(array_diff_assoc($out, $expected), true);
        "#,
    );

    // I2: an object without __toString() raises what PHP raises at that call site: the internal function's
    // TypeError, or interpolation's Error.
    yes(
        "non_stringable_objects_raise_what_php_raises",
        r#"
        class Speedyspec_Join_Object_Meta_Query extends WP_Meta_Query {
            protected function get_sql_clauses() { return ['join' => new stdClass(), 'where' => '']; }
        }
        $o = new stdClass();
        $sql = fn (array $q) => (new WP_Meta_Query($q))->get_sql('post', 'wp_posts', 'ID');
        $dq = new WP_Date_Query([['year' => 2026]]);
        $cases = [
            'key' => fn () => $sql([['key' => $o, 'value' => '1']]),
            'compare' => fn () => $sql([['key' => 'a', 'value' => '1', 'compare' => $o]]),
            'type' => fn () => $sql([['key' => 'a', 'value' => '1', 'type' => $o]]),
            'like' => fn () => $sql([['key' => 'a', 'value' => $o, 'compare' => 'LIKE']]),
            'in' => fn () => $sql([['key' => 'a', 'value' => $o, 'compare' => 'IN']]),
            'join' => fn () => (new Speedyspec_Join_Object_Meta_Query([['key' => 'a']]))->get_sql('post', 'wp_posts', 'ID'),
            'column' => fn () => $dq->validate_column($o),
            'relation' => fn () => $dq->sanitize_relation($o),
            'before' => fn () => $dq->build_mysql_datetime($o),
            'enum' => fn () => $dq->sanitize_relation(Speedyspec_Suit::Hearts),
        ];
        enum Speedyspec_Suit { case Hearts; }
        $out = [];
        foreach ($cases as $name => $case) {
            try { $case(); $out[$name] = 'none'; } catch (Throwable $e) { $out[$name] = get_class($e) . ': ' . $e->getMessage(); }
        }
        $expected = [
            'key' => 'TypeError: trim(): Argument #1 ($string) must be of type string, stdClass given',
            'compare' => 'TypeError: strtoupper(): Argument #1 ($string) must be of type string, stdClass given',
            'type' => 'TypeError: strtoupper(): Argument #1 ($string) must be of type string, stdClass given',
            'like' => 'TypeError: addcslashes(): Argument #1 ($string) must be of type string, stdClass given',
            'in' => 'TypeError: preg_split(): Argument #2 ($subject) must be of type string, stdClass given',
            'join' => 'TypeError: str_contains(): Argument #1 ($haystack) must be of type string, stdClass given',
            'column' => 'TypeError: str_contains(): Argument #1 ($haystack) must be of type string, stdClass given',
            'relation' => 'TypeError: strtoupper(): Argument #1 ($string) must be of type string, stdClass given',
            'before' => 'TypeError: preg_match(): Argument #2 ($subject) must be of type string, stdClass given',
            'enum' => 'TypeError: strtoupper(): Argument #1 ($string) must be of type string, Speedyspec_Suit given',
        ];
        return $expected === $out ?: var_export(array_diff_assoc($out, $expected), true);
        "#,
    );

    // M1: array_merge() of a clause's joins replaces an equal string key in place and renumbers int keys.
    yes(
        "clause_joins_merge_as_array_merge_does",
        r#"
        class Speedyspec_Keyed_Join_Meta_Query extends WP_Meta_Query {
            public $n = 0;
            public function get_sql_for_clause(&$clause, $parent_query, $clause_key = '') {
                $n = ++$this->n;
                return ['where' => ["w$n"], 'join' => ['mine' => " J$n", 0 => " K$n"]];
            }
        }
        $mq = new Speedyspec_Keyed_Join_Meta_Query([['key' => 'a'], ['key' => 'b']]);
        $join = $mq->get_sql('post', 'wp_posts', 'ID')['join'];
        return ' J2  K1  K2' === $join ?: var_export($join, true);
        "#,
    );

    // M2: values are interpolated where WordPress interpolates them, and steps get each other's answers as given.
    yes(
        "values_are_interpolated_where_wordpress_interpolates_them",
        r#"
        class Speedyspec_Odd_Column_Date_Query extends WP_Date_Query {
            public $seen = [];
            public function validate_column($column) { return new stdClass(); }
        }
        class Speedyspec_Word_Column_Date_Query extends WP_Date_Query {
            public $seen = [];
            public function validate_column($column) { return new Speedyspec_Late_Word('custom.when'); }
            public function build_time_query($column, $compare, $hour = null, $minute = null, $second = null) {
                $this->seen[] = get_class($column);
                return parent::build_time_query($column, $compare, $hour, $minute, $second);
            }
        }
        class Speedyspec_Late_Word { public function __construct(private string $w) {} public function __toString(): string { return $this->w; } }
        // A reused alias needs no join, so an unconvertible meta_table is never interpolated.
        $mq = new WP_Meta_Query();
        $mq->get_sql('post', 'wp_posts', 'ID');
        $mq->meta_table = new stdClass();
        $clause = ['key' => 'k', 'value' => '1'];
        $parent = ['relation' => 'OR', ['key' => 's', 'value' => '2', 'compare' => '=', 'alias' => 'mt9']];
        $reused = $mq->get_sql_for_clause($clause, $parent, 'z');
        // A clause with no part never interpolates its column, nor a level without a condition its relation.
        $empty = (new Speedyspec_Odd_Column_Date_Query([['dayofweek' => 'abc']]))->get_sql();
        $word = new Speedyspec_Word_Column_Date_Query([['hour' => 9]]);
        $time = $word->get_sql();
        $out = [$reused, $empty, $time, $word->seen];
        $expected = [
            ['where' => ["( mt9.meta_key = 'k' AND mt9.meta_value = '1' )"], 'join' => []],
            '',
            " AND ( \n  HOUR( custom.when ) = 9\n)",
            ['Speedyspec_Late_Word'],
        ];
        return $expected === $out ?: var_export($out, true);
        "#,
    );

    // M3: the sanitize_key filter's answer is stored as it is, and interpolated only where the SQL names it.
    yes(
        "sanitize_key_answer_is_kept_as_given",
        r#"
        add_filter('sanitize_key', fn ($key, $raw) => 'post_id' === $key ? 42 : $key, 10, 2);
        $mq = new WP_Meta_Query([['key' => 'a']]);
        $join = $mq->get_sql('post', 'wp_posts', 'ID')['join'];
        return (42 === $mq->meta_id_column && str_contains($join, 'wp_postmeta.42 )'))
            ?: var_export([$mq->meta_id_column, $join], true);
        "#,
    );

    // The contract round: the time zone and the notices are bytes, and the option and the meta table property
    // reach PHP as WordPress hands them on.
    yes(
        "time_zone_option_reaches_date_time_zone_as_it_is",
        r#"
        $query = [['before' => ['month' => 3]]];
        $out = [];
        foreach (["caf\xE9", ['UTC'], 5] as $zone) {
            $answer = fn () => $zone;
            add_filter('pre_option_timezone_string', $answer);
            try { (new WP_Date_Query($query))->get_sql(); $out[] = 'none'; }
            catch (Throwable $e) { $out[] = get_class($e) . ': ' . $e->getMessage(); }
            remove_filter('pre_option_timezone_string', $answer);
        }
        $expected = [
            "DateInvalidTimeZoneException: DateTimeZone::__construct(): Unknown or bad timezone (caf\xE9)",
            'TypeError: DateTimeZone::__construct(): Argument #1 ($timezone) must be of type string, array given',
            'DateInvalidTimeZoneException: DateTimeZone::__construct(): Unknown or bad timezone (5)',
        ];
        return $expected === $out ?: bin2hex(var_export($out, true));
        "#,
    );

    yes(
        "notices_keep_their_bytes",
        r#"
        add_filter('pre_option_blog_charset', fn () => 'ISO-8859-1');
        $GLOBALS['notices'] = [];
        add_action('doing_it_wrong_run', function ($function, $message) { $GLOBALS['notices'][] = $message; }, 10, 2);
        new WP_Date_Query([['month' => "\xE9"]]);
        $expected = ["Invalid value <code>\xE9</code> for <code>month</code>. Expected value should be between <code>1</code> and <code>12</code>."];
        return $expected === $GLOBALS['notices'] ?: bin2hex(var_export($GLOBALS['notices'], true));
        "#,
    );

    yes(
        "meta_table_property_is_used_as_it_is",
        r#"
        global $wpdb;
        $wpdb->widgetmeta = 42;
        $mq = new WP_Meta_Query([['key' => 'a']]);
        $join = $mq->get_sql('widget', 'wp_widgets', 'ID')['join'];
        unset($wpdb->widgetmeta);
        return (42 === $mq->meta_table && ' INNER JOIN 42 ON ( wp_widgets.ID = 42.widget_id )' === $join)
            ?: var_export([$mq->meta_table, $join], true);
        "#,
    );

    yes(
        "date_values_cast_live_objects_as_php_does",
        r#"
        // `(array) $value` of an object in build_value() and validate_date_values() is PHP's own cast.
        $dq = new WP_Date_Query(array());
        $in = $dq->build_value('IN', new ArrayObject(array('3', 'x', '5')));
        $GLOBALS['notices'] = array();
        add_action('doing_it_wrong_run', function ($function, $message) { $GLOBALS['notices'][] = $message; }, 10, 2);
        new WP_Date_Query(array(array('month' => new ArrayObject(array(13)))));
        $expected = array('Invalid value <code>13</code> for <code>month</code>. Expected value should be between <code>1</code> and <code>12</code>.');
        return ('(3,5)' === $in && $expected === $GLOBALS['notices']) ?: var_export(array($in, $GLOBALS['notices']), true);
        "#,
    );

    yes(
        "parse_query_vars_reparses",
        r#"
        // WP_Query itself is not native yet: stock WordPress's class, which the date-query setup does not load.
        require_once ABSPATH . WPINC . '/class-wp-query.php';
        class Speedyspec_Reparsed_Query extends WP_Query {
            public $parsed = array();
            public function parse_query($query = '') { $this->parsed[] = $query; }
        }
        $q = new Speedyspec_Reparsed_Query();
        $q->query_vars = array('p' => '1');
        SpeedySpec\WpQuery\Native\query_parse_query_vars($q);
        return (array('') === $q->parsed && array('p' => '1') === $q->query_vars) ?: var_export($q->parsed, true);
        "#,
    );

    support::finish(failures);
}

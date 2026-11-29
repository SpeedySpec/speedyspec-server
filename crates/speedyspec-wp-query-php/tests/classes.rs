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
    let booted = support::boot(&url);
    let root = support::prepared();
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

    support::finish(failures);
}

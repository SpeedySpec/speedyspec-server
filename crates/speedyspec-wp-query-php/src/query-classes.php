declare(strict_types=1);

namespace
{
    use SpeedySpec\WpQuery\Native as N;

    /**
     * Generates the `JOIN` and `WHERE` clauses that filter a primary query by object metadata.
     *
     *  WordPress 7.2-RC2's class, with its properties, their visibility and defaults. Each method runs natively over
     *  the Rust meta query, which reads these properties as they stand and writes back what it changes, so a value a
     *  plugin assigns between construction and get_sql() is the one used. A subclass's override of any method
     *  WordPress calls as `$this->method()` runs where WordPress runs it.
     *
     * @since 3.2.0
     */
    #[AllowDynamicProperties]
    class WP_Meta_Query
    {
        /**
         * The sanitized meta query clauses.
         *
         * @var array
         */
        public $queries = array();

        /**
         * How the top-level clauses are joined: `AND` or `OR`.
         *
         * @var string
         */
        public $relation;

        /**
         * The metadata table the clauses join.
         *
         * @var string
         */
        public $meta_table;

        /**
         * The metadata table's object id column.
         *
         * @var string
         */
        public $meta_id_column;

        /**
         * The primary table.
         *
         * @var string
         */
        public $primary_table;

        /**
         * The primary table's id column.
         *
         * @var string
         */
        public $primary_id_column;

        /**
         * The aliases of the metadata tables already joined.
         *
         * @var array<int, string>
         */
        protected $table_aliases = array();

        /**
         * The first-order clauses by key, each with the `alias` and `cast` it was given.
         *
         * @var array
         */
        protected $clauses = array();

        /**
         * Whether an `OR` relation appears anywhere in the query.
         *
         * @var bool
         */
        protected $has_or_relation = false;

        public function __construct($meta_query = array())
        {
            N\meta_construct($this, $meta_query);
        }

        public function sanitize_query($queries)
        {
            return N\meta_sanitize_query($this, $queries);
        }

        public function sanitize_relation($relation)
        {
            return N\meta_sanitize_relation($this, $relation);
        }

        protected function is_first_order_clause($query)
        {
            return N\meta_is_first_order_clause($this, $query);
        }

        public function parse_query_vars($qv)
        {
            N\meta_parse_query_vars($this, $qv);
        }

        public function get_cast_for_type($type = '')
        {
            return N\meta_get_cast_for_type($this, $type);
        }

        public function get_sql($type, $primary_table, $primary_id_column, $context = null)
        {
            return N\meta_get_sql($this, $type, $primary_table, $primary_id_column, $context);
        }

        protected function get_sql_clauses()
        {
            return N\meta_get_sql_clauses($this);
        }

        /**
         * Generates the SQL for one level of the query, changing the clauses in `$query` by reference.
         *
         *  The native function cannot take a reference, so it hands the changed query back to be stored.
         */
        protected function get_sql_for_query(&$query, $depth = 0)
        {
            [$sql, $query] = N\meta_get_sql_for_query($this, $query, $depth);
            return $sql;
        }

        /**
         * Generates the SQL for a first-order clause, changing `$clause` by reference.
         *
         *  The native function cannot take a reference, so it hands the changed clause back with the key it was stored
         *  under, and the clause is stored by reference here, as WordPress stores it: changing `$clause` afterwards
         *  changes get_clauses() too.
         */
        public function get_sql_for_clause(&$clause, $parent_query, $clause_key = '')
        {
            [$sql, $clause, $stored] = N\meta_get_sql_for_clause($this, $clause, $parent_query, $clause_key);
            $this->clauses[$stored] =& $clause;
            return $sql;
        }

        /**
         * Retrieves the first-order clauses as WordPress keeps them, references included.
         *
         * @return array
         */
        public function get_clauses()
        {
            return $this->clauses;
        }

        protected function find_compatible_table_alias($clause, $parent_query)
        {
            return N\meta_find_compatible_table_alias($this, $clause, $parent_query);
        }

        /**
         * Checks whether an `OR` relation appears anywhere in the query.
         *
         * @return bool
         */
        public function has_or_relation()
        {
            return $this->has_or_relation;
        }
    }

    /**
     * Generates the `WHERE` clause that filters a primary query by date columns.
     *
     *  WordPress 7.2-RC2's class, with its properties, their visibility and defaults. Each method runs natively over
     *  the Rust date query, which reads these properties as they stand and writes back what it changes, so a value a
     *  plugin assigns between construction and get_sql() is the one used. A subclass's override of any method
     *  WordPress calls as `$this->method()` runs where WordPress runs it.
     *
     * @since 3.7.0
     */
    #[AllowDynamicProperties]
    class WP_Date_Query
    {
        /**
         * The sanitized date queries.
         *
         * @var array
         */
        public $queries = array();

        /**
         * How the top-level queries are joined: `AND` or `OR`.
         *
         * @var string
         */
        public $relation = 'AND';

        /**
         * The column the queries compare by default.
         *
         * @var string
         */
        public $column = 'post_date';

        /**
         * The default comparison operator.
         *
         * @var string
         */
        public $compare = '=';

        /**
         * The keys that make a clause a first-order clause.
         *
         * @var array<int, string>
         */
        public $time_keys = array(
            'after',
            'before',
            'year',
            'month',
            'monthnum',
            'week',
            'w',
            'dayofyear',
            'day',
            'dayofweek',
            'dayofweek_iso',
            'hour',
            'minute',
            'second',
        );

        public function __construct($date_query, $default_column = 'post_date')
        {
            N\date_construct($this, $date_query, $default_column);
        }

        public function sanitize_query($queries, $parent_query = null)
        {
            return N\date_sanitize_query($this, $queries, $parent_query);
        }

        protected function is_first_order_clause($query)
        {
            return N\date_is_first_order_clause($this, $query);
        }

        public function get_compare($query)
        {
            return N\date_get_compare($this, $query);
        }

        public function validate_date_values($date_query = array())
        {
            return N\date_validate_date_values($this, $date_query);
        }

        public function validate_column($column)
        {
            return N\date_validate_column($this, $column);
        }

        public function get_sql()
        {
            return N\date_get_sql($this);
        }

        protected function get_sql_clauses()
        {
            return N\date_get_sql_clauses($this);
        }

        protected function get_sql_for_query($query, $depth = 0)
        {
            return N\date_get_sql_for_query($this, $query, $depth);
        }

        protected function get_sql_for_subquery($query)
        {
            return N\date_get_sql_for_subquery($this, $query);
        }

        protected function get_sql_for_clause($query, $parent_query)
        {
            return N\date_get_sql_for_clause($this, $query, $parent_query);
        }

        public function build_value($compare, $value)
        {
            return N\date_build_value($this, $compare, $value);
        }

        public function build_mysql_datetime($datetime, $default_to_max = false)
        {
            return N\date_build_mysql_datetime($this, $datetime, $default_to_max);
        }

        public function build_time_query($column, $compare, $hour = null, $minute = null, $second = null)
        {
            return N\date_build_time_query($this, $column, $compare, $hour, $minute, $second);
        }

        public function sanitize_relation($relation)
        {
            return N\date_sanitize_relation($this, $relation);
        }
    }
}

/**
 * What the native query classes leave to PHP: reading and writing an object's protected properties, calling its
 * protected methods (a subclass's override among them), and the PHP functions the query ports answer from.
 */
namespace SpeedySpec\WpQuery\Php
{
    /**
     * Reads a query object's class and its properties as its declaring class sees them, protected ones included.
     *
     * @return array{0: string, 1: array<string, mixed>}
     */
    function read(object $query, string $scope): array
    {
        $vars = \Closure::bind(static fn (object $q): array => \get_object_vars($q), null, $scope);
        return array(\get_class($query), $vars($query));
    }

    /**
     * Writes properties, and single entries of array properties, as the declaring class would.
     *
     *  An array property is written entry by entry so the entries left alone keep the references WordPress stored in
     *  them (`get_sql_for_clause()` keeps each clause by reference).
     *
     * @param array<string, mixed> $properties
     *   The properties to assign whole.
     * @param array<int, array{0: string, 1: int|string, 2: mixed}> $entries
     *   The array entries to assign: the property, the key and the value.
     */
    function write(object $query, string $scope, array $properties, array $entries): void
    {
        $assign = \Closure::bind(
            static function (object $q) use ($properties, $entries): void
            {
                foreach ($properties as $name => $value)
                {
                    $q->$name = $value;
                }
                foreach ($entries as [$name, $key, $value])
                {
                    $q->{$name}[$key] = $value;
                }
            },
            null,
            $scope
        );
        $assign($query);
    }

    /**
     * Calls a query object's method from its declaring class, so a protected one (or a subclass's override of it)
     * can be called.
     *
     * @param array<int, mixed> $args
     *   The method's arguments.
     * @return mixed
     */
    function call(object $query, string $scope, string $method, array $args)
    {
        $call = \Closure::bind(static fn (object $q) => $q->$method(...$args), null, $scope);
        return $call($query);
    }

    /**
     * Calls a query object's method that takes its first argument by reference, as {@link call()} does.
     *
     * @param array<int, mixed> $rest
     *   The arguments after the first.
     * @return array{0: mixed, 1: mixed}
     *   The method's answer and the first argument as the method left it.
     */
    function call_by_reference(object $query, string $scope, string $method, $first, array $rest): array
    {
        $call = \Closure::bind(
            static function (object $q) use ($method, &$first, $rest)
            {
                return $q->$method($first, ...$rest);
            },
            null,
            $scope
        );
        $answer = $call($query);
        return array($answer, $first);
    }

    /**
     * Answers {@link _get_meta_table()}'s question from `$wpdb`, where plugins register their own meta tables.
     *
     * @return string|false
     */
    function meta_table(string $type)
    {
        global $wpdb;
        $table_name = $type . 'meta';
        if (empty($wpdb->$table_name))
        {
            return false;
        }
        return $wpdb->$table_name;
    }

    /**
     * Converts a `Stringable` object to a string as PHP's interpolation and its `string` parameters do, through
     * `__toString()`; null for any other value, with nothing thrown, so the caller raises the error PHP raises at
     * its own call site (the internal function's `TypeError`, or interpolation's `Error`).
     */
    function to_string($value): ?string
    {
        if (!$value instanceof \Stringable)
        {
            return null;
        }
        return (string) $value;
    }

    /**
     * Parses a date as `WP_Date_Query::build_mysql_datetime()` does, in the given time zone.
     *
     * @return string|false
     *   The date as `Y-m-d H:i:s` in that zone, or false when PHP cannot parse it.
     */
    function date_in_zone(string $text, string $timezone)
    {
        $zone = new \DateTimeZone($timezone);
        $date = \date_create($text, $zone);
        if (false === $date)
        {
            return false;
        }
        return $date->setTimezone($zone)->format('Y-m-d H:i:s');
    }
    /**
     * The class whose scope reads and writes `WP_Query`'s properties, and walks the objects its methods walk; null
     * (the outside) where `WP_Query` is not declared.
     */
    function query_scope(): ?string
    {
        return \class_exists('WP_Query', false) ? 'WP_Query' : null;
    }

    /**
     * A `WP_Query`'s class and the properties named (the keys of `$names`) that it holds, read in `WP_Query`'s
     * scope: a masked native's read, so only those cross to Rust.
     *
     * @param array<string, true> $names
     * @return array{0: string, 1: array<string, mixed>}
     */
    function query_read_fields(object $query, array $names): array
    {
        $vars = \Closure::bind(static fn (object $q): array => \get_object_vars($q), null, 'WP_Query');
        return array(\get_class($query), \array_intersect_key($vars($query), $names));
    }

    /**
     * Writes a `WP_Query`'s properties in `WP_Query`'s scope (its private ones too, on a subclass's object as well):
     * the ones named in `$unset` are `unset()`, the ones given are assigned, then single entries of array properties
     * are assigned or unset in order, in place, so the references inside them stay as WordPress's own writes leave
     * them.
     *
     * @param array<string, mixed> $properties
     *   The properties to assign.
     * @param list<string> $unset
     *   The properties to unset.
     * @param list<array{0: string, 1: list<int|string>, 2: bool, 3: mixed}> $entries
     *   The entry changes: the property, the keys down to the entry, whether it is assigned (else unset), the value.
     */
    function query_write(object $query, array $properties, array $unset, array $entries): void
    {
        $write = \Closure::bind(
            static function (object $q) use ($properties, $unset, $entries): void
            {
                foreach ($unset as $name)
                {
                    unset($q->$name);
                }
                foreach ($properties as $name => $value)
                {
                    $q->$name = $value;
                }
                foreach ($entries as [$name, $path, $assign, $value])
                {
                    $last = \array_pop($path);
                    $slot = &$q->$name;
                    foreach ($path as $key)
                    {
                        $slot = &$slot[$key];
                    }
                    if ($assign)
                    {
                        $slot[$last] = $value;
                    }
                    else
                    {
                        unset($slot[$last]);
                    }
                    unset($slot);
                }
            },
            null,
            'WP_Query'
        );
        $write($query);
    }

    /**
     * Whether a by-reference native's accessor returns the caller's variable by reference.
     */
    function query_returns_reference(callable $accessor): bool
    {
        return (new \ReflectionFunction(\Closure::fromCallable($accessor)))->returnsReference();
    }

    /**
     * Writes entry changes into the variable an accessor returns by reference, in place, so the references inside it
     * stay as WordPress's own in-place writes leave them.
     *
     * @param list<array{0: string, 1: list<int|string>, 2: bool, 3: mixed}> $entries
     *   The changes: an unused name, the keys down to the entry, whether it is assigned (else unset), the value.
     */
    function query_write_through(callable $accessor, array $entries): void
    {
        $root = &$accessor();
        foreach ($entries as [, $path, $assign, $value])
        {
            $last = \array_pop($path);
            $slot = &$root;
            foreach ($path as $key)
            {
                $slot = &$slot[$key];
            }
            if ($assign)
            {
                $slot[$last] = $value;
            }
            else
            {
                unset($slot[$last]);
            }
            unset($slot);
        }
    }

    /**
     * `$query->$to = $query->$from` in `WP_Query`'s scope, as parse_query() copies the vars into `$this->query`: PHP's
     * copy shares the references `$from` holds.
     */
    function query_copy_property(object $query, string $to, string $from): void
    {
        $copy = \Closure::bind(
            static function (object $q) use ($to, $from): void
            {
                $q->$to = $q->$from;
            },
            null,
            'WP_Query'
        );
        $copy($query);
    }

    /**
     * What `wp_parse_args()` answers for an array or an object without defaults: the array as it is, or the object's
     * public properties. Either way PHP's copy shares the references inside.
     *
     * @return mixed
     */
    function query_argument_array($argument)
    {
        return \is_object($argument) ? \get_object_vars($argument) : $argument;
    }

    /**
     * `$query->query = wp_parse_args( $argument() ); $query->query_vars = $query->query;` in `WP_Query`'s scope, as
     * parse_query() assigns an array or object argument: the copies share the references inside the caller's value,
     * which `$argument` is, or returns when it is the caller's accessor.
     */
    function query_keep_argument(object $query, $argument, bool $accessor): void
    {
        $assign = \Closure::bind(
            static function (object $q) use ($argument, $accessor): void
            {
                $q->query = query_argument_array($accessor ? $argument() : $argument);
                $q->query_vars = $q->query;
            },
            null,
            'WP_Query'
        );
        $assign($query);
    }

    /**
     * `$query->query_vars[ $query_var ] = $value` in `WP_Query`'s scope, as set() assigns: the copy shares the
     * references inside the caller's array, which `$value` is, or returns when it is the caller's accessor.
     */
    function query_keep_value(object $query, $query_var, $value, bool $accessor): void
    {
        $assign = \Closure::bind(
            static function (object $q) use ($query_var, $value, $accessor): void
            {
                $q->query_vars[$query_var] = $accessor ? $value() : $value;
            },
            null,
            'WP_Query'
        );
        $assign($query);
    }

    /**
     * Whether the object's class overrides `WP_Query::fill_query_vars()`.
     */
    function query_overrides_fill(object $query): bool
    {
        return 'WP_Query' !== (new \ReflectionMethod($query, 'fill_query_vars'))->getDeclaringClass()->getName();
    }

    /**
     * `$query->query_vars[ $query_var ]` read in `WP_Query`'s scope, as get() returns it: PHP's copy of an array
     * shares the references inside it.
     *
     * @return mixed
     */
    function query_var_of(object $query, $query_var)
    {
        $read = \Closure::bind(static fn (object $q) => $q->query_vars[$query_var], null, 'WP_Query');
        return $read($query);
    }

    /**
     * An array with entry changes written into it in place, as fill_query_vars() fills its own copy of its
     * argument: the references inside the caller's array stay.
     *
     * @param list<array{0: string, 1: list<int|string>, 2: bool, 3: mixed}> $entries
     *   The changes ({@see query_write_through()}).
     * @return array<int|string, mixed>
     */
    function query_filled(array $query_vars, array $entries): array
    {
        query_write_through(
            static function &() use (&$query_vars)
            {
                return $query_vars;
            },
            $entries
        );
        return $query_vars;
    }

    /**
     * `$query->query_vars = $query->fill_query_vars( $query->query_vars )` in `WP_Query`'s scope, as parse_query()
     * fills the vars, for an object whose class overrides fill_query_vars(): the property then keeps exactly the
     * references the override's answer holds.
     */
    function query_refill(object $query): void
    {
        $fill = \Closure::bind(
            static function (object $q): void
            {
                $q->query_vars = $q->fill_query_vars($q->query_vars);
            },
            null,
            'WP_Query'
        );
        $fill($query);
    }

    /**
     * Calls `$query->parse_tax_query( $query->query_vars )` from `WP_Query`'s scope, passing the property itself by
     * reference, as parse_query() does.
     */
    function query_parse_tax_query_of_property(object $query): void
    {
        $call = \Closure::bind(
            static function (object $q): void
            {
                $q->parse_tax_query($q->query_vars);
            },
            null,
            'WP_Query'
        );
        $call($query);
    }

    /**
     * `$meta_query->get_clauses()`, as parse_orderby() calls it on `$this->meta_query` (PHP's own `Error` for a value
     * that is not an object).
     *
     * @return mixed
     */
    function query_meta_clauses($meta_query)
    {
        return $meta_query->get_clauses();
    }

    /**
     * `$object->$name` read in `WP_Query`'s scope, as `WP_Query`'s methods read `$this->tax_query->queries`.
     *
     * @return mixed
     */
    function query_property_of(object $object, string $name)
    {
        $read = \Closure::bind(static fn (object $o) => $o->$name, null, query_scope());
        return $read($object);
    }

    /**
     * `isset( $object->$name ) ? $object->$name : …` in `WP_Query`'s scope.
     *
     * @return array{0: bool, 1: mixed}
     *   Whether `isset()` holds, and the property when it does.
     */
    function query_isset_property(object $object, string $name): array
    {
        $read = \Closure::bind(
            static fn (object $o): array => isset($o->$name) ? array(true, $o->$name) : array(false, null),
            null,
            query_scope()
        );
        return $read($object);
    }

    /**
     * The `( $key, $item )` pairs `foreach ( $value as $key => $item )` visits, walked in `WP_Query`'s scope as its
     * methods walk them.
     *
     * @return list<array{0: mixed, 1: mixed}>
     */
    function query_foreach(object $value): array
    {
        $walk = \Closure::bind(
            static function (object $o): array
            {
                $pairs = array();
                foreach ($o as $key => $item)
                {
                    $pairs[] = array($key, $item);
                }
                return $pairs;
            },
            null,
            query_scope()
        );
        return $walk($value);
    }

    /**
     * `reset( $value )` of an object: its first property, whatever its visibility, or false.
     *
     * @return mixed
     */
    function query_reset(object $value)
    {
        return \reset($value);
    }

    /**
     * `(array) $value` of an object, PHP's own cast: every property, private and protected names mangled, numeric
     * names as int keys, an `ArrayObject`'s storage.
     *
     * @return array<int|string, mixed>
     */
    function query_array_cast($value): array
    {
        return (array) $value;
    }

    /**
     * `$value instanceof $class`.
     */
    function query_instance_of($value, string $class): bool
    {
        return $value instanceof $class;
    }

    /**
     * `$GLOBALS['wp_the_query'] === $query`, as `WP_Query::is_main_query()` reads it (`global` declares it).
     */
    function query_is_main_query($query): bool
    {
        global $wp_the_query;
        return $wp_the_query === $query;
    }

    /**
     * `empty( $_GET[ $name ] )`.
     */
    function query_get_param_is_empty(string $name): bool
    {
        return empty($_GET[$name]);
    }

    /**
     * `wp_parse_args( $args )`, or where functions.php is not loaded, what it does: an array as it is, an object's
     * `get_object_vars()`, anything else through `wp_parse_str()` (native in every worker). This is the `Formatting`
     * port's neutral answer.
     *
     * @return mixed
     */
    function query_parse_args($args)
    {
        if (\function_exists('wp_parse_args'))
        {
            return \wp_parse_args($args);
        }
        if (\is_object($args))
        {
            return \get_object_vars($args);
        }
        if (\is_array($args))
        {
            return $args;
        }
        \wp_parse_str($args, $parsed);
        return $parsed;
    }

    /**
     * `call_user_func( function_exists( 'mb_strtolower' ) ? 'mb_strtolower' : 'strtolower', $term )`, as
     * `WP_Query::parse_search_terms()` lowercases a term.
     */
    function query_search_lowercase(string $term): string
    {
        return \function_exists('mb_strtolower') ? \mb_strtolower($term) : \strtolower($term);
    }

    /**
     * The registered taxonomies as parse_tax_query() reads them: the registry key, `$t->query_var` and
     * `! empty( $t->rewrite['hierarchical'] )`, in registration order.
     *
     * @param iterable<int|string, object> $taxonomies
     *   `get_taxonomies( array(), 'objects' )`'s answer, or a bound port's.
     * @return list<array{0: int|string, 1: mixed, 2: bool}>
     */
    function query_var_taxonomies($taxonomies): array
    {
        $out = array();
        foreach ($taxonomies as $name => $t)
        {
            $out[] = array($name, $t->query_var, !empty($t->rewrite['hierarchical']));
        }
        return $out;
    }

    /**
     * `new WP_Tax_Query( $tax_query )` and what its constructor left in it, or null where the class is not declared.
     *
     * @return array{0: object, 1: mixed, 2: mixed, 3: mixed}|null
     */
    function query_new_tax_query($tax_query): ?array
    {
        if (!\class_exists('WP_Tax_Query'))
        {
            return null;
        }
        return query_tax_query_parts(new \WP_Tax_Query($tax_query));
    }

    /**
     * A tax query object and its `queries`, `relation` and `queried_terms`.
     *
     * @return array{0: object, 1: mixed, 2: mixed, 3: mixed}
     */
    function query_tax_query_parts(object $tax_query): array
    {
        return array($tax_query, $tax_query->queries, $tax_query->relation, $tax_query->queried_terms);
    }

    /**
     * `_make_cat_compat( $term )`, which changes the term by reference: the term after the call.
     *
     * @return mixed
     */
    function query_make_cat_compat($term)
    {
        \_make_cat_compat($term);
        return $term;
    }
    /**
     * `count( $value )` of a `Countable` object; null for any other object.
     */
    function query_count(object $value): ?int
    {
        return $value instanceof \Countable ? \count($value) : null;
    }

    /**
     * `'' . $value`, as `get_posts()`'s concatenation makes a value a string.
     */
    function query_text($value): string
    {
        return '' . $value;
    }

    /**
     * `array_map( 'get_post', $posts )` (class-wp-query.php L3335, L3476, L3673), of a list.
     *
     * @return list<mixed>
     */
    function query_posts_from(array $posts): array
    {
        return \array_map('get_post', $posts);
    }

    /**
     * `update_post_caches( $this->posts, $post_type, … )` (class-wp-query.php L3677), which takes `$posts` by
     *  reference: given a variable, as WordPress gives it one, so PHP does not warn that a value was passed.
     */
    function query_update_post_caches($posts, $post_type, bool $update_term_cache, bool $update_meta_cache): void
    {
        \update_post_caches($posts, $post_type, $update_term_cache, $update_meta_cache);
    }

    /**
     * `$object->$name = $value`, in `WP_Query`'s scope for a `WP_Query` and from outside for any other object, as
     *  `get_posts()` writes `$this->posts[ $key ]->ID` (PHP's own `Error` where the property may not be written).
     */
    function query_set_property(object $object, string $name, $value): void
    {
        if ($object instanceof \WP_Query)
        {
            $write = \Closure::bind(static function (object $o) use ($name, $value): void
            {
                $o->$name = $value;
            }, null, 'WP_Query');
            $write($object);
            return;
        }
        $object->$name = $value;
    }

    /**
     * `$query->$method( $query->query_vars )` from `WP_Query`'s scope, the property itself passed by reference, as
     *  `get_posts()` passes its `$query_vars = &$this->query_vars` to `parse_search()` and `parse_search_order()`.
     *
     * @return mixed
     */
    function query_call_with_property(object $query, string $method)
    {
        $call = \Closure::bind(static fn (object $q) => $q->$method($q->query_vars), null, 'WP_Query');
        return $call($query);
    }

    /**
     * `$this->meta_query = new WP_Meta_Query(); $this->meta_query->parse_query_vars( $query_vars );`
     *  (class-wp-query.php L1963-L1964): the new object, and what `parse_query_vars()` threw (null if nothing).
     *
     * @return array{0: mixed, 1: ?\Throwable}
     */
    function query_new_meta_query(object $query, $query_vars): array
    {
        $query->meta_query = new \WP_Meta_Query();
        try
        {
            $query->meta_query->parse_query_vars($query_vars);
        }
        catch (\Throwable $e)
        {
            return array($query->meta_query, $e);
        }
        return array($query->meta_query, null);
    }

    /**
     * `$this->meta_query->get_sql( 'post', $wpdb->posts, 'ID', $this )` (L2503), on the object held (PHP's own
     *  `Error` where it holds none).
     *
     * @return mixed
     */
    function query_meta_sql($meta_query, string $table, object $query)
    {
        return $meta_query->get_sql('post', $table, 'ID', $query);
    }

    /**
     * `new WP_Date_Query( $args )` (L2155, L2162).
     */
    function query_new_date_query($args): object
    {
        return new \WP_Date_Query($args);
    }

    /**
     * `$date_query->get_sql()`, as `$where .=` makes it a string (L2156, L2163).
     */
    function query_date_sql($date_query): string
    {
        return '' . $date_query->get_sql();
    }

    /**
     * `_prime_comment_caches( $comment_ids ); array_map( 'get_comment', $comment_ids )` (L2925-L2928, L3595-L3599).
     *
     * @return list<mixed>
     */
    function query_feed_comments(array $comment_ids): array
    {
        \_prime_comment_caches($comment_ids);
        return \array_map('get_comment', $comment_ids);
    }

    /**
     * `$wpdb->placeholder_escape()`; `''` where `$wpdb` has none.
     */
    function query_placeholder_escape(): string
    {
        $wpdb = $GLOBALS['wpdb'] ?? null;
        if (!\is_object($wpdb) || !\method_exists($wpdb, 'placeholder_escape'))
        {
            return '';
        }
        return $wpdb->placeholder_escape();
    }

    /**
     * `$wpdb->remove_placeholder_escape( $text )`; the text where `$wpdb` has none.
     */
    function query_remove_placeholder_escape(string $text): string
    {
        $wpdb = $GLOBALS['wpdb'] ?? null;
        if (!\is_object($wpdb) || !\method_exists($wpdb, 'remove_placeholder_escape'))
        {
            return $text;
        }
        return $wpdb->remove_placeholder_escape($text);
    }

    /**
     * A registry's objects (`$wp_post_types`, `$wp_post_statuses`), read live: `[ key, get_object_vars( $object ) ]`
     *  for each object, or for the one under `$name`; none while the registry is unset.
     *
     * @return list<array{0: int|string, 1: array<string, mixed>}>
     */
    function query_registry(string $global, ?string $name = null): array
    {
        $registry = $GLOBALS[$global] ?? null;
        if (!\is_array($registry))
        {
            return array();
        }
        if (null !== $name)
        {
            $registry = isset($registry[$name]) && $registry[$name] ? array($name => $registry[$name]) : array();
        }
        $rows = array();
        foreach ($registry as $key => $object)
        {
            if (\is_object($object))
            {
                $rows[] = array($key, \get_object_vars($object));
            }
        }
        return $rows;
    }

    /**
     * `update_post_cache( $posts )`, which takes `$posts` by reference.
     *
     * @param mixed $posts
     */
    function query_update_post_cache($posts): void
    {
        \update_post_cache($posts);
    }

    /**
     * `$_SERVER['REQUEST_METHOD']`, null where it is not a string.
     */
    function query_request_method(): ?string
    {
        return isset($_SERVER['REQUEST_METHOD']) && \is_string($_SERVER['REQUEST_METHOD'])
            ? $_SERVER['REQUEST_METHOD']
            : null;
    }

    /**
     * `array_keys( $wp_taxonomies )`, as `is_tax()` reads the registered taxonomies.
     *
     * @return list<int|string>
     */
    function query_taxonomy_names(): array
    {
        global $wp_taxonomies;
        return \is_array($wp_taxonomies) ? \array_keys($wp_taxonomies) : array();
    }

    /**
     * `$object[ $key ]`, PHP's own (an `ArrayAccess`'s `offsetGet()`, PHP's `Error` for another object).
     *
     * @return mixed
     */
    function query_offset_get(object $object, $key)
    {
        return $object[$key];
    }

    /**
     * `isset( $object[ $key ] )`, PHP's own (an `ArrayAccess`'s `offsetExists()`).
     */
    function query_offset_exists(object $object, $key): bool
    {
        return isset($object[$key]);
    }

    /**
     * `$object[ $key ] = $value`, PHP's own (an `ArrayAccess`'s `offsetSet()`).
     *
     * @param mixed $value
     */
    function query_offset_set(object $object, $key, $value): void
    {
        $object[$key] = $value;
    }

    /**
     * `$value->$method( ...$args )` from outside any class, as query.php's functions call a method on `$wp_query`:
     * PHP's own dispatch, so a subclass's override runs, `__call()` answers, and anything else throws PHP's own
     * `Error`.
     *
     * @param mixed $value
     * @param array<int, mixed> $args
     * @return mixed
     */
    function query_method_on($value, string $method, array $args)
    {
        return $value->$method(...$args);
    }

    /**
     * `$value->$name` from outside any class, as query.php's `in_the_loop()` reads it.
     *
     * @param mixed $value
     * @return mixed
     */
    function query_public_property($value, string $name)
    {
        return $value->$name;
    }

    /**
     * `global $name;` as a function's statement binds it: the global, created null where it is not set.
     *
     * @return mixed
     */
    function query_declare_global(string $name)
    {
        if (!\array_key_exists($name, $GLOBALS))
        {
            $GLOBALS[$name] = null;
        }
        return $GLOBALS[$name];
    }

    /**
     * `$GLOBALS['wp_query'] = new WP_Query();` (query.php L96), the new query.
     */
    function query_new_global_query(): object
    {
        $GLOBALS['wp_query'] = new \WP_Query();
        return $GLOBALS['wp_query'];
    }

    /**
     * `$GLOBALS['wp_query'] = $GLOBALS['wp_the_query'];` (query.php L110).
     */
    function query_reset_global(): void
    {
        $GLOBALS['wp_query'] = $GLOBALS['wp_the_query'];
    }

    /**
     * `new WP_Query()`, as the native `PostQuery` (`NativePostQuery`, the `get_posts()` family's and posts-php's
     * `POST_QUERY`) makes one.
     */
    function new_query(): object
    {
        return new \WP_Query();
    }

    /**
     * Whether `$GLOBALS[ $name ]` is set (a `global` statement's null counts), and its value.
     *
     * @return array{0: bool, 1: mixed}
     */
    function query_global(string $name): array
    {
        return \array_key_exists($name, $GLOBALS) ? array(true, $GLOBALS[$name]) : array(false, null);
    }

    /**
     * `$GLOBALS[ $name ] = $value`.
     *
     * @param mixed $value
     */
    function query_set_global(string $name, $value): void
    {
        $GLOBALS[$name] = $value;
    }

    /**
     * `unset( $GLOBALS[ $name ] )`.
     */
    function query_unset_global(string $name): void
    {
        unset($GLOBALS[$name]);
    }

    /**
     * `$wp_rewrite->$method()`, where `$wp_rewrite` holds an object.
     *
     * @return array{0: bool, 1: mixed}
     */
    function query_rewrite(string $method): array
    {
        global $wp_rewrite;
        if (!\is_object($wp_rewrite))
        {
            return array(false, null);
        }
        return array(true, $wp_rewrite->$method());
    }

    /**
     * PHP's own `shuffle()` of a list, over the Mersenne Twister state `mt_srand()` seeds.
     *
     * @param list<mixed> $values
     * @return list<mixed>
     */
    function query_shuffle(array $values): array
    {
        \shuffle($values);
        return $values;
    }

    /**
     * `( new WP_Query() )->query( $args )`; `array()` where `WP_Query` is not declared.
     *
     * @return mixed
     */
    function query_new_query($args)
    {
        if (!\class_exists('WP_Query'))
        {
            return array();
        }
        return (new \WP_Query())->query($args);
    }

    /**
     * `wp_cache_get( $key, $group, $force, $found )`: whether it was found, and the value.
     *
     * @return array{0: bool, 1: mixed}
     */
    function query_cache_get($key, $group, bool $force): array
    {
        $found = false;
        $value = \wp_cache_get($key, $group, $force, $found);
        return array((bool) $found, $value);
    }
}

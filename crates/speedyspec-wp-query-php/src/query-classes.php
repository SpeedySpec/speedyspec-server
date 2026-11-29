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
}

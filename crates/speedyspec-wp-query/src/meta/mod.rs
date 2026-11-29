//! `WP_Meta_Query` (class-wp-meta-query.php, WordPress 7.2-RC2) over [`MetaQueryState`]: [`MetaQueryApi`] and
//! `_get_meta_table()` ([`meta_table`]).

mod alias;
mod cast;
mod sanitize;
mod sql;
mod tables;
mod this;

use std::rc::Rc;

use speedyspec_php_serialize::semantics::{bytes_truthy, get, set, to_array_key, to_php_string};
use speedyspec_php_serialize::{PhpKey, PhpValue, from_hook_value, to_hook_value};
use speedyspec_wp_db_contracts::Wpdb;
use speedyspec_wp_hooks_contracts::{HookApi, HookValue};
use speedyspec_wp_query_contracts::{
    ClauseSql, MetaQueries, MetaQueryState, MetaTables, ObjectStrings, QueryError,
};

use crate::php::{key, string, strtoupper};
use alias::Slot;
use sql::{NEGATIVE_KEY_OPERATORS, NON_NUMERIC_OPERATORS, NUMERIC_OPERATORS, Negative, Tables};

pub(crate) use crate::hooks::hook_error;

pub use tables::WpdbMetaTables;
pub use this::{Exposure, MetaQueryThis, NativeMeta};

/// `$i ? 'mt' . $i : $this->meta_table` (L594, L658): the alias of the `i`th table joined.
fn nth_alias(i: usize, meta_table: &str) -> String {
    if i > 0 {
        format!("mt{i}")
    } else {
        meta_table.to_owned()
    }
}

/// `WP_Meta_Query`'s operations (Query Object): the clause tree is the sanitized `queries` array itself, walked
/// recursively (Composite), and each first-order clause is compiled to SQL by its compare family (Interpreter).
///
/// Calls out through the hooks contract (`get_meta_sql`, `meta_query_find_compatible_table_alias`,
/// `sanitize_key`), the wpdb contract (`prepare()`, `$wpdb->postmeta`) and the [`MetaTables`] port
/// (`_get_meta_table()`).
///
/// A direct [`get_sql_for_clause`](MetaQueries::get_sql_for_clause) keeps a copy of the clause in
/// `state.clauses`, where WordPress keeps a reference (L640); a PHP binding keeps the reference itself.
pub struct MetaQueryApi {
    hooks: Rc<dyn HookApi>,
    wpdb: Rc<dyn Wpdb>,
    tables: Rc<dyn MetaTables>,
    strings: Rc<dyn ObjectStrings>,
}

impl MetaQueryApi {
    /// The operations over `hooks`, `wpdb` and the meta `tables` (the Rust default is [`WpdbMetaTables`]).
    pub fn new(hooks: Rc<dyn HookApi>, wpdb: Rc<dyn Wpdb>, tables: Rc<dyn MetaTables>) -> Self {
        MetaQueryApi {
            hooks,
            wpdb,
            tables,
            strings: Rc::new(crate::walk::NoObjectStrings),
        }
    }

    /// The same operations with `strings` converting an object WordPress would interpolate into the SQL (by
    /// default none can be: [`NoObjectStrings`](crate::NoObjectStrings)).
    pub fn with_strings(mut self, strings: Rc<dyn ObjectStrings>) -> Self {
        self.strings = strings;
        self
    }

    /// `"$value"`, as WordPress's interpolation makes it (an object's `__toString()`, or PHP's `Error`).
    fn text(&self, value: &PhpValue) -> Result<String, QueryError> {
        crate::walk::text(&*self.strings, value)
    }

    /// `apply_filters( $hook, $value, ...$args )`, skipped when nothing is hooked.
    fn filter(
        &self,
        hook: &str,
        value: HookValue,
        args: Vec<HookValue>,
    ) -> Result<HookValue, QueryError> {
        crate::hooks::apply_filters(&*self.hooks, hook, value, args)
    }

    /// `sanitize_key( $key )` (formatting.php): lower-cased, all but `[a-z0-9_\-]` removed, then the
    /// `sanitize_key` filter. A local copy until a formatting port exists; it moves there then.
    fn sanitize_key(&self, raw: &str) -> Result<String, QueryError> {
        let sanitized: String = raw
            .to_ascii_lowercase()
            .chars()
            .filter(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '_' | '-'))
            .collect();
        let filtered = self.filter(
            "sanitize_key",
            HookValue::Str(sanitized),
            vec![HookValue::Str(raw.to_owned())],
        )?;
        let value = from_hook_value(&filtered).unwrap_or(PhpValue::Null);
        Ok(String::from_utf8_lossy(&to_php_string(&value)).into_owned())
    }

    /// The `$this` that runs every step here, in Rust, with `owner` as `$this` for the filters.
    pub fn native(&self, owner: HookValue) -> NativeMeta<'_> {
        NativeMeta::new(self, owner)
    }

    /// `get_sql_clauses()` (L444-L459) with `this` for `$this->get_sql_for_query()`: the walk over a copy of
    /// `queries` (WordPress walks it by reference, so the property stays as it is), with ` AND ` before a
    /// non-empty `where`. The answer is `array( 'join' => …, 'where' => … )`, or what an override answered.
    pub fn get_sql_clauses_with(
        &self,
        this: &dyn MetaQueryThis,
        state: &mut MetaQueryState,
    ) -> Result<PhpValue, QueryError> {
        let mut queries = state.queries.clone();
        let sql = this.get_sql_for_query(state, &mut queries, 0)?;
        crate::walk::and_where(&*self.strings, sql)
    }

    /// `get_sql_for_query( &$query, $depth )` (L477-L547) with `this` for its `$this->` calls: each first-order
    /// clause compiled, each nested query recursed with one more level of indentation, empty and duplicate joins
    /// dropped, and the conditions joined by the level's relation (sanitized: a query that bypassed
    /// `sanitize_query()` may carry any). `query` is changed as WordPress changes it by reference: each clause gains
    /// its `compare`, `compare_key`, `alias` and `cast`, which later siblings see. The steps' answers are used as
    /// WordPress uses them, PHP's errors included.
    pub fn get_sql_for_query_with(
        &self,
        this: &dyn MetaQueryThis,
        state: &mut MetaQueryState,
        query: &mut PhpValue,
        depth: usize,
    ) -> Result<PhpValue, QueryError> {
        let mut chunks = crate::walk::Chunks::default();
        let mut relation: Option<PhpValue> = None;
        if let PhpValue::Array(query) = query {
            for i in 0..query.len() {
                if query[i].0 == key("relation") {
                    // Clauses that bypassed sanitize_query() may carry an unvalidated relation.
                    let raw = query[i].1.clone();
                    relation = Some(this.sanitize_relation(state, &raw)?);
                } else if matches!(query[i].1, PhpValue::Array(_)) {
                    let first_order = this.is_first_order_clause(state, &query[i].1)?;
                    if first_order {
                        let mut clause = query[i].1.clone();
                        let clause_key = match &query[i].0 {
                            PhpKey::Int(n) => PhpValue::Int(*n),
                            PhpKey::Str(s) => PhpValue::Str(s.clone()),
                        };
                        let answer = this.get_sql_for_clause(
                            state,
                            &mut clause,
                            query,
                            Some(i),
                            &clause_key,
                        )?;
                        query[i].1 = clause;
                        chunks.clause(&*self.strings, &answer)?;
                    } else {
                        // This is a subquery, so we recurse.
                        let answer = this.get_sql_for_query(state, &mut query[i].1, depth + 1)?;
                        chunks.subquery(&answer)?;
                    }
                }
            }
        }
        // `if ( empty( $relation ) ) $relation = 'AND';`, then the relation as it is interpolated.
        let relation = match relation {
            Some(r) if crate::php::truthy(&r) => self.text(&r)?,
            _ => "AND".to_owned(),
        };
        chunks.finish(&*self.strings, &relation, depth)
    }

    /// `find_compatible_table_alias( $clause, $parent_query )` (L862) with `this` for
    /// `$this->is_first_order_clause()`; `own` as for [`MetaQueryThis::get_sql_for_clause`].
    pub fn find_compatible_table_alias_with(
        &self,
        this: &dyn MetaQueryThis,
        state: &mut MetaQueryState,
        clause: &PhpValue,
        parent: &[(PhpKey, PhpValue)],
        own: Option<usize>,
    ) -> Result<Option<PhpValue>, QueryError> {
        let slot = own.map_or(Slot::Apart, Slot::Own);
        alias::find_compatible_table_alias(&*self.hooks, this, state, clause, parent, slot)
    }

    /// `get_cast_for_type( $type )` (L350).
    pub fn get_cast_for_type_value(&self, ty: &PhpValue) -> Result<String, QueryError> {
        cast::cast_for_type(ty)
    }

    /// `sanitize_relation( $relation )` (L272).
    pub fn sanitize_relation_value(&self, relation: &PhpValue) -> String {
        sanitize::sanitize_relation(relation).to_owned()
    }

    /// `is_first_order_clause( $query )` (L291): a clause with a `key` or a `value` that is not null.
    pub fn is_first_order_clause_value(&self, query: &PhpValue) -> bool {
        sanitize::is_first_order_clause(query)
    }

    /// `get_sql( $type, $primary_table, $primary_id_column, $context )` (L388-L428) with `this` for
    /// `$this->get_sql_clauses()`: `false` when the type has no meta table; otherwise the clauses' SQL (all joins
    /// `LEFT JOIN` once one is: `str_contains()` of the `join`, with its `TypeError` for one that is not a string),
    /// through the `get_meta_sql` filter, whose answer is returned exactly as the filter answered it.
    pub fn get_sql_with(
        &self,
        this: &dyn MetaQueryThis,
        state: &mut MetaQueryState,
        ty: &str,
        primary_table: &str,
        primary_id_column: &str,
        context: &HookValue,
    ) -> Result<PhpValue, QueryError> {
        let Some(table) = self.tables.meta_table(ty) else {
            return Ok(PhpValue::Bool(false));
        };
        state.table_aliases = PhpValue::Array(Vec::new());
        state.meta_table = string(&table);
        state.meta_id_column = string(self.sanitize_key(&format!("{ty}_id"))?);
        state.primary_table = string(primary_table);
        state.primary_id_column = string(primary_id_column);

        let mut sql = this.get_sql_clauses(state)?;

        // If any JOINs are LEFT JOINs (as in the case of NOT EXISTS), then all JOINs should be LEFT. Otherwise
        // posts with no metadata will be excluded from results.
        let join = crate::walk::offset(&sql, &key("join"))?;
        let join = crate::walk::string_param(&*self.strings, "str_contains", 1, "haystack", &join)?;
        if join.windows(b"LEFT JOIN".len()).any(|w| w == b"LEFT JOIN") {
            let replaced = String::from_utf8_lossy(&join).replace("INNER JOIN", "LEFT JOIN");
            crate::walk::set_offset(&mut sql, "join", string(&replaced));
        }

        let filtered = self.filter(
            "get_meta_sql",
            to_hook_value(&sql),
            vec![
                to_hook_value(&state.queries),
                HookValue::Str(ty.to_owned()),
                HookValue::Str(primary_table.to_owned()),
                HookValue::Str(primary_id_column.to_owned()),
                context.clone(),
            ],
        )?;
        from_hook_value(&filtered).map_err(|_| {
            QueryError::Hook("the get_meta_sql filter answered a value that is not PHP's".into())
        })
    }

    /// `get_sql_for_clause( &$clause, $parent_query, $clause_key )` (L565-L826) with `this` for
    /// `$this->find_compatible_table_alias()` and `$this->get_cast_for_type()`. `own` says which slot of `parent`
    /// holds the clause itself (the walk), if any (a direct call: none).
    ///
    /// `clause` gains `compare`, `compare_key`, `alias` and `cast`, and is kept in `state.clauses` under its key
    /// (the alias when the key is an int or empty), made unique with `-1`, `-2`…. That entry is a copy, where
    /// WordPress keeps a reference (L672); a PHP binding keeps the reference itself.
    pub fn get_sql_for_clause_with(
        &self,
        this: &dyn MetaQueryThis,
        state: &mut MetaQueryState,
        clause: &mut PhpValue,
        parent: &[(PhpKey, PhpValue)],
        own: Option<usize>,
        clause_key: &PhpValue,
    ) -> Result<PhpValue, QueryError> {
        let slot = own.map_or(Slot::Apart, Slot::Own);
        let mut sql_chunks = ClauseSql::default();
        if matches!(clause, PhpValue::Null) {
            *clause = PhpValue::Array(Vec::new());
        }
        let PhpValue::Array(items) = clause else {
            return Err(QueryError::Type(
                "Cannot use a scalar value as an array".into(),
            ));
        };

        let compare = normalized_operator(items, "compare", "value", true)?;
        let compare_key = normalized_operator(items, "compare_key", "key", false)?;
        set(items, "compare", string(&compare));
        set(items, "compare_key", string(&compare_key));

        // First build the JOIN clause, if one is required.
        // We prefer to avoid joins if possible. Look for an existing join compatible with this clause.
        let found = match slot {
            Slot::Own(i) => this.find_compatible_table_alias(state, clause, parent, Some(i))?,
            Slot::Apart => this.find_compatible_table_alias(state, clause, parent, None)?,
        };
        let PhpValue::Array(items) = clause else {
            unreachable!("an array above");
        };
        // The properties as their interpolation in WordPress's strings reads them (null is "").
        let tables_owned = (
            self.text(&state.meta_table)?,
            self.text(&state.meta_id_column)?,
            self.text(&state.primary_table)?,
            self.text(&state.primary_id_column)?,
        );
        let tables = Tables {
            meta_table: &tables_owned.0,
            meta_id_column: &tables_owned.1,
            primary_table: &tables_owned.2,
            primary_id_column: &tables_owned.3,
            postmeta: self.wpdb.table_name("postmeta"),
        };
        let alias = match found {
            Some(alias) => alias,
            None => {
                let i = crate::php::count(&state.table_aliases)?;
                let alias = nth_alias(i, tables.meta_table);
                let key_value = get(items, "key").cloned().unwrap_or(PhpValue::Null);
                let join = sql::join(
                    &*self.wpdb,
                    &tables,
                    &alias,
                    i > 0,
                    &compare,
                    &compare_key,
                    &key_value,
                )?;
                crate::php::append(&mut state.table_aliases, string(&alias))?;
                sql_chunks.join.push(join);
                string(&alias)
            }
        };

        // Save the alias to this clause, for future siblings to find (as the step answered it).
        set(items, "alias", alias.clone());
        let alias = self.text(&alias)?;

        // Determine the data type.
        let ty = match get(items, "type") {
            Some(ty) if !matches!(ty, PhpValue::Null) => ty.clone(),
            _ => string(""),
        };
        let cast = this.get_cast_for_type(state, &ty)?;
        let PhpValue::Array(items) = clause else {
            unreachable!("an array above");
        };
        set(items, "cast", cast.clone());
        let meta_type = self.text(&cast)?;

        // Fallback for clause keys is the table alias. Key must be a string.
        let base: Vec<u8> = match clause_key {
            PhpValue::Int(_) => alias.clone().into_bytes(),
            other if crate::php::truthy(other) => to_php_string(other),
            _ => alias.clone().into_bytes(),
        };
        // Ensure unique clause keys, so none are overwritten.
        if !matches!(state.clauses, PhpValue::Array(_)) {
            state.clauses = PhpValue::Array(Vec::new());
        }
        let PhpValue::Array(clauses) = &mut state.clauses else {
            unreachable!("an array above");
        };
        let as_key =
            |bytes: &[u8]| to_array_key(&PhpValue::Str(bytes.to_vec())).expect("a string is a key");
        let taken = |clauses: &[(PhpKey, PhpValue)], k: &PhpKey| {
            clauses
                .iter()
                .any(|(existing, v)| existing == k && !matches!(v, PhpValue::Null))
        };
        let mut stored = as_key(&base);
        let mut iterator = 1;
        while taken(clauses, &stored) {
            let mut next = base.clone();
            next.extend_from_slice(format!("-{iterator}").as_bytes());
            stored = as_key(&next);
            iterator += 1;
        }
        // Store the clause in our flat array.
        match clauses.iter_mut().find(|(k, _)| *k == stored) {
            Some(slot) => slot.1 = PhpValue::Array(items.clone()),
            None => clauses.push((stored, PhpValue::Array(items.clone()))),
        }

        // Next, build the WHERE clause.

        // meta_key.
        if get(items, "key").is_some() {
            if compare == "NOT EXISTS" {
                sql_chunks
                    .where_
                    .push(format!("{alias}.{} IS NULL", tables.meta_id_column));
            } else {
                // In joined clauses negative operators have to be nested into a NOT EXISTS clause and flipped, to
                // avoid returning records with matching post IDs but different meta keys.
                let negative = if NEGATIVE_KEY_OPERATORS.contains(&compare_key.as_str()) {
                    // Negative clauses may be reused.
                    let subquery_alias =
                        nth_alias(crate::php::count(&state.table_aliases)?, tables.meta_table);
                    crate::php::append(&mut state.table_aliases, string(&subquery_alias))?;
                    Some(Negative::new(&tables.postmeta, subquery_alias, &alias))
                } else {
                    None
                };
                let where_ =
                    sql::key_where(&*self.wpdb, items, &alias, &compare_key, negative.as_ref())?;
                sql_chunks.where_.push(where_.unwrap_or_default());
            }
        }

        // meta_value.
        if let Some(value) = get(items, "value") {
            let value = sql::meta_value(&compare, value)?;
            let (operator, operand) = sql::value_where(&*self.wpdb, &compare, &value)?;
            if let Some(operand) = operand.filter(|w| bytes_truthy(w.as_bytes())) {
                sql_chunks
                    .where_
                    .push(sql::value_condition(&alias, &meta_type, operator, &operand));
            }
        }

        // Multiple WHERE clauses (for meta_key and meta_value) should be joined in parentheses.
        if sql_chunks.where_.len() > 1 {
            sql_chunks.where_ = vec![format!("( {} )", sql_chunks.where_.join(" AND "))];
        }
        Ok(clause_value(sql_chunks))
    }
}

/// `array( 'where' => array( … ), 'join' => array( … ) )`, as `get_sql_for_clause()` returns it (L568, L820).
pub(crate) fn clause_value(sql: ClauseSql) -> PhpValue {
    let list = |items: Vec<String>| crate::php::list(items.iter().map(string).collect());
    PhpValue::Array(vec![
        (key("where"), list(sql.where_)),
        (key("join"), list(sql.join)),
    ])
}

/// A native `get_sql_for_clause()` answer as the contract's [`ClauseSql`]: its two lists of strings.
pub(crate) fn clause_sql(answer: &PhpValue) -> ClauseSql {
    let list = |name: &str| match answer {
        PhpValue::Array(items) => match get(items, name) {
            Some(PhpValue::Array(list)) => list
                .iter()
                .map(|(_, v)| String::from_utf8_lossy(&to_php_string(v)).into_owned())
                .collect(),
            _ => Vec::new(),
        },
        _ => Vec::new(),
    };
    ClauseSql {
        where_: list("where"),
        join: list("join"),
    }
}

/// `compare` (L541-L572) or `compare_key` (L574-L582) normalized: upper-cased when set, else `IN` when the
/// clause's `value` (or `key`) is an array and `=` otherwise; `=` when it is no operator the field accepts
/// (`compare_key` takes no numeric one).
fn normalized_operator(
    clause: &[(PhpKey, PhpValue)],
    name: &str,
    subject: &str,
    numeric: bool,
) -> Result<String, QueryError> {
    let operator = match get(clause, name) {
        Some(op) if !matches!(op, PhpValue::Null) => {
            String::from_utf8_lossy(&strtoupper(op)?).into_owned()
        }
        _ => match get(clause, subject) {
            Some(PhpValue::Array(_)) => "IN".to_owned(),
            _ => "=".to_owned(),
        },
    };
    let known = NON_NUMERIC_OPERATORS.contains(&operator.as_str())
        || (numeric && NUMERIC_OPERATORS.contains(&operator.as_str()));
    Ok(if known { operator } else { "=".to_owned() })
}

impl MetaQueries for MetaQueryApi {
    /// `WP_Meta_Query::__construct( $meta_query )` (L169), every step in Rust.
    fn construct(&self, meta_query: &PhpValue) -> Result<MetaQueryState, QueryError> {
        let mut state = MetaQueryState::default();
        self.construct_with(&self.native(HookValue::Null), &mut state, meta_query)?;
        Ok(state)
    }

    /// `sanitize_query( $queries )` (L193), every step in Rust.
    fn sanitize_query(
        &self,
        state: &mut MetaQueryState,
        queries: &PhpValue,
    ) -> Result<PhpValue, QueryError> {
        self.sanitize_query_with(&self.native(HookValue::Null), state, queries)
    }

    /// `sanitize_relation( $relation )` (L272).
    fn sanitize_relation(&self, relation: &PhpValue) -> String {
        self.sanitize_relation_value(relation)
    }

    /// `parse_query_vars( $qv )` (L302): builds the query and calls the constructor again on `state`, which, as in
    /// WordPress, leaves `state` as it is when the built query is empty.
    fn parse_query_vars(
        &self,
        state: &mut MetaQueryState,
        qv: &PhpValue,
    ) -> Result<(), QueryError> {
        self.parse_query_vars_with(&self.native(HookValue::Null), state, qv)
    }

    /// `get_cast_for_type( $type )` (L350); a non-empty array type is `strtoupper()`'s `TypeError`, as in
    /// `get_sql()`.
    fn get_cast_for_type(&self, ty: &PhpValue) -> Result<String, QueryError> {
        cast::cast_for_type(ty)
    }

    /// `get_sql( $type, $primary_table, $primary_id_column, $context )`, every step in Rust.
    fn get_sql(
        &self,
        state: &mut MetaQueryState,
        owner: &HookValue,
        ty: &str,
        primary_table: &str,
        primary_id_column: &str,
        context: &HookValue,
    ) -> Result<PhpValue, QueryError> {
        let this = self.native(owner.clone());
        self.get_sql_with(&this, state, ty, primary_table, primary_id_column, context)
    }

    /// `get_sql_for_clause( &$clause, $parent_query, $clause_key )`, every step in Rust: the clause's entry in
    /// `state.clauses` is a copy, where WordPress keeps a reference (L672).
    fn get_sql_for_clause(
        &self,
        state: &mut MetaQueryState,
        owner: &HookValue,
        clause: &mut PhpValue,
        parent_query: &PhpValue,
        clause_key: &str,
    ) -> Result<ClauseSql, QueryError> {
        let parent: &[(PhpKey, PhpValue)] = match parent_query {
            PhpValue::Array(items) => items,
            _ => &[],
        };
        let this = self.native(owner.clone());
        let clause_key = string(clause_key);
        let answer =
            self.get_sql_for_clause_with(&this, state, clause, parent, None, &clause_key)?;
        Ok(clause_sql(&answer))
    }

    /// `find_compatible_table_alias( $clause, $parent_query )` (L862), with its filter.
    fn find_compatible_table_alias(
        &self,
        state: &MetaQueryState,
        owner: &HookValue,
        clause: &PhpValue,
        parent_query: &PhpValue,
    ) -> Result<Option<String>, QueryError> {
        let parent: &[(PhpKey, PhpValue)] = match parent_query {
            PhpValue::Array(items) => items,
            _ => &[],
        };
        let this = self.native(owner.clone());
        let mut state = state.clone();
        self.find_compatible_table_alias_with(&this, &mut state, clause, parent, None)?
            .map(|alias| self.text(&alias))
            .transpose()
    }
}

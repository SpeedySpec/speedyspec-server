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
use speedyspec_wp_hooks_contracts::{Count, HookApi, HookName, HookValue};
use speedyspec_wp_query_contracts::{
    ClauseSql, MetaQueries, MetaQueryState, MetaTables, ObjectStrings, QueryError,
};

use crate::php::{key, string, strtoupper};
use alias::Slot;
use sql::{NEGATIVE_KEY_OPERATORS, NON_NUMERIC_OPERATORS, NUMERIC_OPERATORS, Negative, Tables};

pub(crate) use crate::hooks::hook_error;

pub use tables::WpdbMetaTables;
pub use this::{Exposure, MetaQueryThis, NativeMeta};

/// `$i ? 'mt' . $i : $this->meta_table` (L626, L690): the alias of the `i`th table joined, the property itself
/// (as it is) for the first.
fn nth_alias(i: usize, meta_table: &PhpValue) -> PhpValue {
    if i > 0 {
        string(format!("mt{i}"))
    } else {
        meta_table.clone()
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
    fn text(&self, value: &PhpValue) -> Result<Vec<u8>, QueryError> {
        crate::walk::interpolate(&*self.strings, value)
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

    /// `sanitize_key( $key )` (formatting.php L2194): lower-cased, all but `[a-z0-9_\-]` removed, then the
    /// `sanitize_key` filter, whose answer is kept as it is: WordPress stores it in `$this->meta_id_column` and
    /// interpolates it only where the SQL names the column. A local copy until a formatting port exists; it moves
    /// there then.
    fn sanitize_key(&self, raw: &[u8]) -> Result<PhpValue, QueryError> {
        let sanitized: Vec<u8> = raw
            .to_ascii_lowercase()
            .into_iter()
            .filter(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'_' | b'-'))
            .collect();
        let filtered = self.filter(
            "sanitize_key",
            to_hook_value(&PhpValue::Str(sanitized)),
            vec![to_hook_value(&PhpValue::Str(raw.to_vec()))],
        )?;
        from_hook_value(&filtered).map_err(|_| {
            QueryError::Hook("the sanitize_key filter answered a value that is not PHP's".into())
        })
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
        // `if ( empty( $relation ) ) $relation = 'AND';`; it is interpolated only if there is a condition to join.
        let relation = match relation {
            Some(r) if crate::php::truthy(&r) => r,
            _ => string("AND"),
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
        alias::find_compatible_table_alias(
            &*self.hooks,
            &*self.strings,
            this,
            state,
            clause,
            parent,
            slot,
        )
    }

    /// `get_cast_for_type( $type )` (L350).
    pub fn get_cast_for_type_value(&self, ty: &PhpValue) -> Result<String, QueryError> {
        cast::cast_for_type(&*self.strings, ty)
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
    ///
    /// The three arguments are kept as given, as WordPress keeps them: `$type . 'meta'` and `$type . '_id'`
    /// interpolate `ty` (bytes, unchanged), the tables are stored in the properties as they are, and the filter
    /// receives all three as given. The filter runs with the state written to the object (`this.expose()`), since a
    /// callback reaches the object through `$context` (`$wp_query->meta_query`), and what it writes is kept.
    pub fn get_sql_with(
        &self,
        this: &dyn MetaQueryThis,
        state: &mut MetaQueryState,
        ty: &PhpValue,
        primary_table: &PhpValue,
        primary_id_column: &PhpValue,
        context: &HookValue,
    ) -> Result<PhpValue, QueryError> {
        let Some(table) = self.tables.meta_table(&self.text(ty)?) else {
            return Ok(PhpValue::Bool(false));
        };
        state.table_aliases = PhpValue::Array(Vec::new());
        state.meta_table = PhpValue::Str(table);
        let id = crate::walk::concat(&[&self.text(ty)?, b"_id"]);
        state.meta_id_column = self.sanitize_key(&id)?;
        state.primary_table = primary_table.clone();
        state.primary_id_column = primary_id_column.clone();

        let mut sql = this.get_sql_clauses(state)?;

        // If any JOINs are LEFT JOINs (as in the case of NOT EXISTS), then all JOINs should be LEFT. Otherwise
        // posts with no metadata will be excluded from results.
        let join = crate::walk::offset(&sql, &key("join"))?;
        let join = crate::php::string_arg(&*self.strings, "str_contains", 1, "haystack", &join)?;
        if join.windows(b"LEFT JOIN".len()).any(|w| w == b"LEFT JOIN") {
            crate::walk::set_offset(&mut sql, "join", PhpValue::Str(replace(&join)));
        }

        let hook = HookName::from("get_meta_sql");
        if self
            .hooks
            .skip_if_empty(&hook, Count::Filters)
            .map_err(hook_error)?
        {
            return Ok(sql);
        }
        let args = vec![
            to_hook_value(&state.queries),
            to_hook_value(ty),
            to_hook_value(primary_table),
            to_hook_value(primary_id_column),
            context.clone(),
        ];
        let mut value = Some((to_hook_value(&sql), args));
        let filtered = this.expose(state, &mut || {
            let (value, args) = value.take().unwrap_or((HookValue::Null, Vec::new()));
            self.hooks
                .apply_filters(&hook, value, args)
                .map_err(hook_error)
        })?;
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
    ///
    /// The properties, the alias and the cast are read when WordPress reads them and interpolated where it
    /// interpolates them, as they are then (an override's or a filter's answer, an object included).
    pub fn get_sql_for_clause_with(
        &self,
        this: &dyn MetaQueryThis,
        state: &mut MetaQueryState,
        clause: &mut PhpValue,
        parent: &[(PhpKey, PhpValue)],
        own: Option<usize>,
        clause_key: &PhpValue,
    ) -> Result<PhpValue, QueryError> {
        let strings = &*self.strings;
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

        let compare = normalized_operator(strings, items, "compare", "value", true)?;
        set(items, "compare", string(&compare));
        let compare_key = normalized_operator(strings, items, "compare_key", "key", false)?;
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
        let alias = match found {
            Some(alias) => alias,
            None => {
                let i = crate::php::count(&state.table_aliases)?;
                let alias = nth_alias(i, &state.meta_table);
                let key_value = get(items, "key").cloned().unwrap_or(PhpValue::Null);
                let join = sql::join(
                    &*self.wpdb,
                    &self.tables_of(state),
                    &alias,
                    i,
                    &compare,
                    &compare_key,
                    &key_value,
                )?;
                crate::php::append(&mut state.table_aliases, alias.clone())?;
                sql_chunks.join.push(join);
                alias
            }
        };

        // Save the alias to this clause, for future siblings to find (as the step answered it).
        set(items, "alias", alias.clone());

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

        // Fallback for clause keys is the table alias. Key must be a string.
        let base = match clause_key {
            PhpValue::Int(_) => alias.clone(),
            other if crate::php::truthy(other) => other.clone(),
            _ => alias.clone(),
        };
        // Ensure unique clause keys, so none are overwritten.
        if !matches!(state.clauses, PhpValue::Array(_)) {
            state.clauses = PhpValue::Array(Vec::new());
        }
        let PhpValue::Array(clauses) = &mut state.clauses else {
            unreachable!("an array above");
        };
        let as_key = |value: &PhpValue, context: &str| {
            to_array_key(value).ok_or_else(|| {
                QueryError::Type(format!(
                    "Cannot access offset of type {} {context}",
                    crate::php::value_name(value)
                ))
            })
        };
        let taken = |clauses: &[(PhpKey, PhpValue)], k: &PhpKey| {
            clauses
                .iter()
                .any(|(existing, v)| existing == k && !matches!(v, PhpValue::Null))
        };
        let mut stored = as_key(&base, "in isset or empty")?;
        let mut iterator = 1;
        while taken(clauses, &stored) {
            let next = crate::walk::concat(&[
                &crate::walk::interpolate(strings, &base)?,
                format!("-{iterator}").as_bytes(),
            ]);
            stored = as_key(&PhpValue::Str(next), "in isset or empty")?;
            iterator += 1;
        }
        // Store the clause in our flat array.
        match clauses.iter_mut().find(|(k, _)| *k == stored) {
            Some(slot) => slot.1 = PhpValue::Array(items.clone()),
            None => clauses.push((stored, PhpValue::Array(items.clone()))),
        }

        // Next, build the WHERE clause, with the properties as they stand now.
        let tables = self.tables_of(state);

        // meta_key.
        if get(items, "key").is_some() {
            if compare == "NOT EXISTS" {
                sql_chunks.where_.push(crate::walk::concat(&[
                    &tables.s(&alias)?,
                    b".",
                    &tables.s(&tables.meta_id_column)?,
                    b" IS NULL",
                ]));
            } else {
                // In joined clauses negative operators have to be nested into a NOT EXISTS clause and flipped, to
                // avoid returning records with matching post IDs but different meta keys.
                let negative = if NEGATIVE_KEY_OPERATORS.contains(&compare_key.as_str()) {
                    // Negative clauses may be reused.
                    let subquery_alias =
                        nth_alias(crate::php::count(&state.table_aliases)?, &state.meta_table);
                    crate::php::append(&mut state.table_aliases, subquery_alias.clone())?;
                    Some(Negative::new(&tables, subquery_alias, &alias)?)
                } else {
                    None
                };
                let where_ = sql::key_where(
                    &*self.wpdb,
                    &tables,
                    items,
                    &alias,
                    &compare_key,
                    negative.as_ref(),
                )?;
                sql_chunks.where_.push(where_.unwrap_or_default());
            }
        }

        // meta_value.
        if let Some(value) = get(items, "value") {
            let value = sql::meta_value(strings, &compare, value)?;
            let (operator, operand) = sql::value_where(&*self.wpdb, strings, &compare, &value)?;
            if let Some(operand) = operand.filter(|w| bytes_truthy(w)) {
                sql_chunks.where_.push(sql::value_condition(
                    &tables, &alias, &cast, operator, &operand,
                )?);
            }
        }

        // Multiple WHERE clauses (for meta_key and meta_value) should be joined in parentheses.
        if sql_chunks.where_.len() > 1 {
            sql_chunks.where_ = vec![crate::walk::concat(&[
                b"( ",
                &sql_chunks.where_.join(b" AND ".as_slice()),
                b" )",
            ])];
        }
        Ok(clause_value(sql_chunks))
    }

    /// The tables as the properties hold them now (L625-L643, L689-L694).
    fn tables_of(&self, state: &MetaQueryState) -> Tables<'_> {
        Tables {
            strings: &*self.strings,
            meta_table: state.meta_table.clone(),
            meta_id_column: state.meta_id_column.clone(),
            primary_table: state.primary_table.clone(),
            primary_id_column: state.primary_id_column.clone(),
            postmeta: self.wpdb.table_name("postmeta").into_bytes(),
        }
    }
}

/// `str_replace( 'INNER JOIN', 'LEFT JOIN', $join )` over bytes.
fn replace(join: &[u8]) -> Vec<u8> {
    let (from, to): (&[u8], &[u8]) = (b"INNER JOIN", b"LEFT JOIN");
    let mut out = Vec::with_capacity(join.len());
    let mut i = 0;
    while i < join.len() {
        if join[i..].starts_with(from) {
            out.extend_from_slice(to);
            i += from.len();
        } else {
            out.push(join[i]);
            i += 1;
        }
    }
    out
}

/// `array( 'where' => array( … ), 'join' => array( … ) )`, as `get_sql_for_clause()` returns it (L568, L825).
pub(crate) fn clause_value(sql: ClauseSql) -> PhpValue {
    let list =
        |items: Vec<Vec<u8>>| crate::php::list(items.into_iter().map(PhpValue::Str).collect());
    PhpValue::Array(vec![
        (key("where"), list(sql.where_)),
        (key("join"), list(sql.join)),
    ])
}

/// A native `get_sql_for_clause()` answer as the contract's [`ClauseSql`]: its two lists of byte strings.
pub(crate) fn clause_sql(answer: &PhpValue) -> ClauseSql {
    let list = |name: &str| match answer {
        PhpValue::Array(items) => match get(items, name) {
            Some(PhpValue::Array(list)) => list.iter().map(|(_, v)| to_php_string(v)).collect(),
            _ => Vec::new(),
        },
        _ => Vec::new(),
    };
    ClauseSql {
        where_: list("where"),
        join: list("join"),
    }
}

/// `compare` (L573-L604) or `compare_key` (L606-L614) normalized: upper-cased when set, else `IN` when the
/// clause's `value` (or `key`) is an array and `=` otherwise; `=` when it is no operator the field accepts
/// (`compare_key` takes no numeric one).
fn normalized_operator(
    strings: &dyn ObjectStrings,
    clause: &[(PhpKey, PhpValue)],
    name: &str,
    subject: &str,
    numeric: bool,
) -> Result<String, QueryError> {
    let operator = match get(clause, name) {
        Some(op) if !matches!(op, PhpValue::Null) => strtoupper(strings, op)?,
        _ => match get(clause, subject) {
            Some(PhpValue::Array(_)) => b"IN".to_vec(),
            _ => b"=".to_vec(),
        },
    };
    let known = |list: &[&'static str]| -> Option<&'static str> {
        list.iter()
            .copied()
            .find(|op| op.as_bytes() == operator.as_slice())
    };
    let numeric_known = || {
        if numeric {
            known(&NUMERIC_OPERATORS)
        } else {
            None
        }
    };
    Ok(known(&NON_NUMERIC_OPERATORS)
        .or_else(numeric_known)
        .unwrap_or("=")
        .to_owned())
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
        cast::cast_for_type(&*self.strings, ty)
    }

    /// `get_sql( $type, $primary_table, $primary_id_column, $context )`, every step in Rust.
    fn get_sql(
        &self,
        state: &mut MetaQueryState,
        owner: &HookValue,
        ty: &[u8],
        primary_table: &[u8],
        primary_id_column: &[u8],
        context: &HookValue,
    ) -> Result<PhpValue, QueryError> {
        let this = self.native(owner.clone());
        self.get_sql_with(
            &this,
            state,
            &string(ty),
            &string(primary_table),
            &string(primary_id_column),
            context,
        )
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
    ) -> Result<Option<Vec<u8>>, QueryError> {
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

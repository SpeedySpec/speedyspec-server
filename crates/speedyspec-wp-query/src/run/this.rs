//! The run side's `$this->meta_query`, `$this->date_query` and `$this->tax_query` steps in Rust: the bodies
//! [`NativeQuery`](crate::NativeQuery) answers [`QueryThis`]'s `new_meta_query`, `meta_sql`, `meta_queries`,
//! `new_date_query`, `date_sql` and `tax_sql` with.
//!
//! In Rust a `WP_Meta_Query` or `WP_Date_Query` the query holds is a plain [`PhpValue::Object`] whose properties are
//! the state's fields in the class's declaration order (Data Mapper: [`meta_object`]/[`meta_state`] and
//! [`date_object`]/[`date_state`]); the operations run over the state through [`MetaQueryApi`](crate::MetaQueryApi)
//! and [`DateQueryApi`](crate::DateQueryApi). A live object (the PHP binding's marker) is PHP's to call, so the Rust
//! body answers a `TypeError` for one, and PHP's `Error` for a call on anything that is not an object, as PHP does.

use speedyspec_php_serialize::{PhpKey, PhpValue, to_hook_value};
use speedyspec_wp_hooks_contracts::{Count, HookName};
use speedyspec_wp_query_contracts::{
    DateQueries, DateQueryState, MetaQueries, MetaQueryState, QueryError, QueryState,
};

use super::QueryRunnerApi;
use crate::hooks::hook_error;
use crate::parse::QueryThis;
use crate::php::value_name;
use crate::walk::interpolate;

/// `WP_Meta_Query`'s declared properties, in order.
const META_PROPERTIES: [&str; 9] = [
    "queries",
    "relation",
    "meta_table",
    "meta_id_column",
    "primary_table",
    "primary_id_column",
    "table_aliases",
    "clauses",
    "has_or_relation",
];

/// `WP_Date_Query`'s declared properties, in order.
const DATE_PROPERTIES: [&str; 5] = ["queries", "relation", "column", "compare", "time_keys"];

/// A plain object of `class` with these properties, in order.
fn object(class: &str, names: &[&str], values: Vec<PhpValue>) -> PhpValue {
    PhpValue::Object {
        class: class.into(),
        properties: names
            .iter()
            .zip(values)
            .map(|(name, value)| (PhpKey::Str(name.as_bytes().to_vec()), value))
            .collect(),
    }
}

/// The properties of a plain object a method is called on: PHP's `Error` for a call on anything but an object,
/// and a `TypeError` for a live object, whose methods only PHP can run.
fn properties_of<'v>(
    value: &'v PhpValue,
    method: &str,
) -> Result<&'v [(PhpKey, PhpValue)], QueryError> {
    match value {
        PhpValue::Object { properties, .. } => Ok(properties),
        PhpValue::Custom { class, .. } | PhpValue::Enum { class, .. } => Err(QueryError::Type(
            format!("{class}::{method}() of a live object can only be called by PHP"),
        )),
        other => Err(QueryError::Thrown {
            class: "Error".into(),
            message: format!(
                "Call to a member function {method}() on {}",
                value_name(other)
            ),
        }),
    }
}

/// A property by name, `default` where the object lacks it.
fn read(properties: &[(PhpKey, PhpValue)], name: &str, default: PhpValue) -> PhpValue {
    properties
        .iter()
        .find(|(k, _)| matches!(k, PhpKey::Str(s) if s.as_slice() == name.as_bytes()))
        .map_or(default, |(_, v)| v.clone())
}

/// A meta query's state as the `WP_Meta_Query` object `get_posts()` holds.
pub(crate) fn meta_object(state: MetaQueryState) -> PhpValue {
    object(
        "WP_Meta_Query",
        &META_PROPERTIES,
        vec![
            state.queries,
            state.relation,
            state.meta_table,
            state.meta_id_column,
            state.primary_table,
            state.primary_id_column,
            state.table_aliases,
            state.clauses,
            state.has_or_relation,
        ],
    )
}

/// The state of a `WP_Meta_Query` object `method` is called on.
pub(crate) fn meta_state(value: &PhpValue, method: &str) -> Result<MetaQueryState, QueryError> {
    let p = properties_of(value, method)?;
    let d = MetaQueryState::default();
    Ok(MetaQueryState {
        queries: read(p, "queries", d.queries),
        relation: read(p, "relation", d.relation),
        meta_table: read(p, "meta_table", d.meta_table),
        meta_id_column: read(p, "meta_id_column", d.meta_id_column),
        primary_table: read(p, "primary_table", d.primary_table),
        primary_id_column: read(p, "primary_id_column", d.primary_id_column),
        table_aliases: read(p, "table_aliases", d.table_aliases),
        clauses: read(p, "clauses", d.clauses),
        has_or_relation: read(p, "has_or_relation", d.has_or_relation),
    })
}

/// A date query's state as the `WP_Date_Query` object `get_posts()` holds.
pub(crate) fn date_object(state: DateQueryState) -> PhpValue {
    object(
        "WP_Date_Query",
        &DATE_PROPERTIES,
        vec![
            state.queries,
            state.relation,
            state.column,
            state.compare,
            state.time_keys,
        ],
    )
}

/// The state of a `WP_Date_Query` object `method` is called on.
pub(crate) fn date_state(value: &PhpValue, method: &str) -> Result<DateQueryState, QueryError> {
    let p = properties_of(value, method)?;
    let d = DateQueryState::default();
    Ok(DateQueryState {
        queries: read(p, "queries", d.queries),
        relation: read(p, "relation", d.relation),
        column: read(p, "column", d.column),
        compare: read(p, "compare", d.compare),
        time_keys: read(p, "time_keys", d.time_keys),
    })
}

impl QueryRunnerApi {
    /// `$this->meta_query = new WP_Meta_Query(); $this->meta_query->parse_query_vars( $query_vars );`
    /// (L1963-L1964): the new object is stored before `parse_query_vars()` runs, so an error leaves it there, as
    /// PHP's assignment does.
    pub(crate) fn new_meta_query_of(
        &self,
        state: &mut QueryState,
        vars: &PhpValue,
    ) -> Result<(), QueryError> {
        let meta = &*self.ports.meta;
        let mut query = meta.construct(&PhpValue::Bool(false))?;
        state.meta_query = Some(meta_object(query.clone()));
        meta.parse_query_vars(&mut query, vars)?;
        state.meta_query = Some(meta_object(query));
        Ok(())
    }

    /// `$this->meta_query->get_sql( 'post', $wpdb->posts, 'ID', $this )` (L2503): the clauses, the object's
    /// changed state written back. `get_meta_sql` is given `$this` as its context: where it is hooked, `this`
    /// writes the state to the object before and reads it back after, and the object's changes are kept unless a
    /// callback replaced `$q->meta_query`.
    pub(crate) fn meta_sql_of(
        &self,
        this: &dyn QueryThis,
        state: &mut QueryState,
        table: &[u8],
    ) -> Result<PhpValue, QueryError> {
        let held = state.meta_query.clone().unwrap_or(PhpValue::Null);
        let mut query = meta_state(&held, "get_sql")?;
        let hooked = !self
            .ports
            .parser
            .hooks
            .skip_if_empty(&HookName::from("get_meta_sql"), Count::Filters)
            .map_err(hook_error)?;
        if hooked {
            this.before_hook(state, None)?;
        }
        let sql = self.ports.meta.get_sql(
            &mut query,
            &to_hook_value(&held),
            b"post",
            table,
            b"ID",
            &this.owner(),
        );
        if hooked {
            this.after_hook(state, None)?;
        }
        if state.meta_query.as_ref() == Some(&held) {
            state.meta_query = Some(meta_object(query));
        }
        sql
    }

    /// `$this->meta_query->queries` (L2406, L2502): null where the property holds no object with it set.
    pub(crate) fn meta_queries_of(&self, state: &QueryState) -> Result<PhpValue, QueryError> {
        self.parser.object_property(&state.meta_query, b"queries")
    }

    /// `new WP_Date_Query( $args )` (L2155, L2162), its default column `post_date`.
    pub(crate) fn new_date_query_of(&self, args: &PhpValue) -> Result<PhpValue, QueryError> {
        let date = (self.ports.date)();
        Ok(date_object(date.construct(args, b"post_date")?))
    }

    /// `$this->date_query->get_sql()` (L2156, L2163) of the object held: its `WHERE` clause as concatenation makes
    /// it a string.
    pub(crate) fn date_sql_of(
        &self,
        _this: &dyn QueryThis,
        date_query: &PhpValue,
    ) -> Result<Vec<u8>, QueryError> {
        let query = date_state(date_query, "get_sql")?;
        let date = (self.ports.date)();
        let sql = date.get_sql(&query, &to_hook_value(date_query))?;
        interpolate(&*self.ports.parser.strings, &sql)
    }

    /// `$this->tax_query->get_sql( $wpdb->posts, 'ID' )` (L2318), through the [`TaxQuery`] port, which also answers
    /// for a `tax_query` that holds no object: that is the contracts' neutral world, where `WP_Tax_Query` is not
    /// declared, `new WP_Tax_Query()` built nothing and `get_sql()` answers the empty pieces (the PHP adapter answers
    /// the same for a non-object).
    ///
    /// [`TaxQuery`]: speedyspec_wp_query_contracts::TaxQuery
    pub(crate) fn tax_sql_of(&self, state: &QueryState) -> Result<PhpValue, QueryError> {
        self.tax_sql_over(state.tax_query.as_ref().unwrap_or(&PhpValue::Null))
    }

    /// The same, of `tax_query` as the query holds it.
    pub(crate) fn tax_sql_over(&self, tax_query: &PhpValue) -> Result<PhpValue, QueryError> {
        let posts = self.ports.parser.wpdb.table_name("posts").into_bytes();
        self.ports
            .parser
            .tax_query
            .get_sql(tax_query, &posts, b"ID")
    }
}

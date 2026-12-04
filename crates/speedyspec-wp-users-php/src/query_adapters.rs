//! The PHP adapters of the user query's and counts' ports (Adapter): the query area's `WP_Meta_Query` and
//! `WP_Date_Query`, post.php, wpdb's text helpers, `did_action()`, cron.php, and `$wp_roles`. Each checks that its
//! target is declared and gives the port's neutral answer otherwise.

use speedyspec_php_ext::{Key, Value};
use speedyspec_php_serialize::PhpValue;
use speedyspec_php_serialize::semantics::{to_php_int, to_php_string};
use speedyspec_wp_hooks_contracts::HookValue;
use speedyspec_wp_users::UserQueryRoles;
use speedyspec_wp_users_contracts::{
    ActionCounts, CountSchedule, SqlText, UserError, UserQueryClauses, UserQueryPosts,
};

use crate::adapters::{
    call_helper, call_method, call_php, not_parked, php_value, rust_value, truthy,
};
use crate::codec::string;

fn word(text: &str) -> Value {
    Value::Str(text.to_owned())
}

fn list(values: Vec<Value>) -> Value {
    Value::Array(
        values
            .into_iter()
            .enumerate()
            .map(|(i, v)| (Key::Int(i as i64), v))
            .collect(),
    )
}

/// `function_exists( $name ) ? $name( ...$args ) : $default`, through PHP.
fn call_or(name: &str, args: Vec<Value>, default: Value) -> Result<Value, UserError> {
    call_helper("call_or", &[word(name), list(args), default])
}

fn is_object(value: &HookValue) -> bool {
    speedyspec_php::object_id(value).is_some()
}

/// `WP_Meta_Query` and `WP_Date_Query`, PHP's own objects.
pub struct PhpUserQueryClauses;

impl UserQueryClauses for PhpUserQueryClauses {
    fn new_meta_query(&self) -> Result<HookValue, UserError> {
        not_parked()?;
        call_helper("new_meta_query", &[])
    }

    fn meta_parse_query_vars(&self, meta: &HookValue, qv: &PhpValue) -> Result<(), UserError> {
        if is_object(meta) {
            call_method(meta, "parse_query_vars", &[php_value(qv)?])?;
        }
        Ok(())
    }

    fn meta_queries(&self, meta: &HookValue) -> Result<PhpValue, UserError> {
        if !is_object(meta) {
            return Ok(PhpValue::Array(Vec::new()));
        }
        rust_value(&call_helper("prop", &[meta.clone(), word("queries")])?)
    }

    fn set_meta_queries(&self, meta: &HookValue, queries: &PhpValue) -> Result<(), UserError> {
        if is_object(meta) {
            call_helper(
                "set_public",
                &[meta.clone(), word("queries"), php_value(queries)?],
            )?;
        }
        Ok(())
    }

    fn meta_get_sql(
        &self,
        meta: &HookValue,
        primary_table: &[u8],
        context: &HookValue,
    ) -> Result<PhpValue, UserError> {
        if !is_object(meta) {
            return Ok(PhpValue::Bool(false));
        }
        rust_value(&call_method(
            meta,
            "get_sql",
            &[
                word("user"),
                string(primary_table),
                word("ID"),
                context.clone(),
            ],
        )?)
    }

    fn meta_has_or_relation(&self, meta: &HookValue) -> Result<bool, UserError> {
        Ok(is_object(meta) && truthy(&call_method(meta, "has_or_relation", &[])?))
    }

    fn meta_clauses(&self, meta: &HookValue) -> Result<PhpValue, UserError> {
        if !is_object(meta) {
            return Ok(PhpValue::Array(Vec::new()));
        }
        rust_value(&call_method(meta, "get_clauses", &[])?)
    }

    fn date_query_sql(&self, date_query: &PhpValue) -> Result<PhpValue, UserError> {
        rust_value(&call_helper("date_query_sql", &[php_value(date_query)?])?)
    }
}

/// post.php's `get_posts_by_author_sql()` and `get_post_types()`.
pub struct PhpUserQueryPosts;

impl UserQueryPosts for PhpUserQueryPosts {
    fn posts_by_author_sql(
        &self,
        post_type: &PhpValue,
        full: bool,
        author: &PhpValue,
        public_only: &PhpValue,
    ) -> Result<Vec<u8>, UserError> {
        not_parked()?;
        let answer = call_or(
            "get_posts_by_author_sql",
            vec![
                php_value(post_type)?,
                Value::Bool(full),
                php_value(author)?,
                php_value(public_only)?,
            ],
            word("WHERE 1 = 0"),
        )?;
        Ok(to_php_string(&rust_value(&answer)?))
    }

    fn public_post_types(&self) -> Result<PhpValue, UserError> {
        let args = Value::Array(vec![(Key::Str("public".into()), Value::Bool(true))]);
        rust_value(&call_or(
            "get_post_types",
            vec![args],
            Value::Array(Vec::new()),
        )?)
    }
}

/// `$wpdb`'s placeholder escape and `esc_sql()`.
pub struct PhpSqlText;

impl SqlText for PhpSqlText {
    fn placeholder_escape(&self) -> Vec<u8> {
        call_helper("wpdb_call", &[word("placeholder_escape"), list(Vec::new())])
            .ok()
            .and_then(|v| rust_value(&v).ok())
            .map_or_else(Vec::new, |v| to_php_string(&v))
    }

    fn remove_placeholder_escape(&self, text: &[u8]) -> Result<Vec<u8>, UserError> {
        let answer = call_helper(
            "wpdb_call",
            &[word("remove_placeholder_escape"), list(vec![string(text)])],
        )?;
        Ok(to_php_string(&rust_value(&answer)?))
    }

    fn esc_sql(&self, data: &PhpValue) -> Result<PhpValue, UserError> {
        rust_value(&call_php("esc_sql", &[php_value(data)?])?)
    }
}

/// `did_action()`.
pub struct PhpActionCounts;

impl ActionCounts for PhpActionCounts {
    fn did_action(&self, name: &str) -> Result<i64, UserError> {
        not_parked()?;
        Ok(to_php_int(&rust_value(&call_or(
            "did_action",
            vec![word(name)],
            Value::Int(0),
        )?)?))
    }
}

/// cron.php's `wp_next_scheduled()` and `wp_schedule_event()`, load.php's `wp_installing()`, and `time()`.
pub struct PhpCountSchedule;

impl CountSchedule for PhpCountSchedule {
    fn next_scheduled(&self, hook: &str) -> Result<HookValue, UserError> {
        call_or("wp_next_scheduled", vec![word(hook)], Value::Bool(false))
    }

    fn schedule_event(
        &self,
        timestamp: i64,
        recurrence: &str,
        hook: &str,
    ) -> Result<HookValue, UserError> {
        call_or(
            "wp_schedule_event",
            vec![Value::Int(timestamp), word(recurrence), word(hook)],
            Value::Bool(false),
        )
    }

    fn installing(&self) -> Result<bool, UserError> {
        Ok(truthy(&call_or(
            "wp_installing",
            Vec::new(),
            Value::Bool(false),
        )?))
    }

    fn time(&self) -> i64 {
        call_php("time", &[])
            .ok()
            .and_then(|v| rust_value(&v).ok())
            .map_or(0, |v| to_php_int(&v))
    }
}

/// `$wp_roles`, made by `wp_roles()` first when it isn't an object.
pub struct PhpUserQueryRoles;

impl UserQueryRoles for PhpUserQueryRoles {
    fn names(&self, _site: &PhpValue) -> Result<PhpValue, UserError> {
        rust_value(&call_helper("role_names", &[])?)
    }

    fn roles_for_site(&self, blog_id: u64) -> Result<PhpValue, UserError> {
        rust_value(&call_helper(
            "roles_for_site",
            &[Value::Int(blog_id as i64)],
        )?)
    }
}

impl UserQueryClauses for crate::Resolved<dyn UserQueryClauses> {
    fn new_meta_query(&self) -> Result<HookValue, UserError> {
        self.port().new_meta_query()
    }
    fn meta_parse_query_vars(&self, meta: &HookValue, qv: &PhpValue) -> Result<(), UserError> {
        self.port().meta_parse_query_vars(meta, qv)
    }
    fn meta_queries(&self, meta: &HookValue) -> Result<PhpValue, UserError> {
        self.port().meta_queries(meta)
    }
    fn set_meta_queries(&self, meta: &HookValue, queries: &PhpValue) -> Result<(), UserError> {
        self.port().set_meta_queries(meta, queries)
    }
    fn meta_get_sql(
        &self,
        meta: &HookValue,
        table: &[u8],
        context: &HookValue,
    ) -> Result<PhpValue, UserError> {
        self.port().meta_get_sql(meta, table, context)
    }
    fn meta_has_or_relation(&self, meta: &HookValue) -> Result<bool, UserError> {
        self.port().meta_has_or_relation(meta)
    }
    fn meta_clauses(&self, meta: &HookValue) -> Result<PhpValue, UserError> {
        self.port().meta_clauses(meta)
    }
    fn date_query_sql(&self, date_query: &PhpValue) -> Result<PhpValue, UserError> {
        self.port().date_query_sql(date_query)
    }
}

impl UserQueryPosts for crate::Resolved<dyn UserQueryPosts> {
    fn posts_by_author_sql(
        &self,
        t: &PhpValue,
        full: bool,
        a: &PhpValue,
        p: &PhpValue,
    ) -> Result<Vec<u8>, UserError> {
        self.port().posts_by_author_sql(t, full, a, p)
    }
    fn public_post_types(&self) -> Result<PhpValue, UserError> {
        self.port().public_post_types()
    }
}

impl SqlText for crate::Resolved<dyn SqlText> {
    fn placeholder_escape(&self) -> Vec<u8> {
        self.port().placeholder_escape()
    }
    fn remove_placeholder_escape(&self, text: &[u8]) -> Result<Vec<u8>, UserError> {
        self.port().remove_placeholder_escape(text)
    }
    fn esc_sql(&self, data: &PhpValue) -> Result<PhpValue, UserError> {
        self.port().esc_sql(data)
    }
}

impl ActionCounts for crate::Resolved<dyn ActionCounts> {
    fn did_action(&self, name: &str) -> Result<i64, UserError> {
        self.port().did_action(name)
    }
}

impl CountSchedule for crate::Resolved<dyn CountSchedule> {
    fn next_scheduled(&self, hook: &str) -> Result<HookValue, UserError> {
        self.port().next_scheduled(hook)
    }
    fn schedule_event(
        &self,
        at: i64,
        recurrence: &str,
        hook: &str,
    ) -> Result<HookValue, UserError> {
        self.port().schedule_event(at, recurrence, hook)
    }
    fn installing(&self) -> Result<bool, UserError> {
        self.port().installing()
    }
    fn time(&self) -> i64 {
        self.port().time()
    }
}

impl speedyspec_wp_users_contracts::UserQueries
    for crate::Resolved<dyn speedyspec_wp_users_contracts::UserQueries>
{
    fn fill_query_vars(&self, args: &PhpValue) -> Result<PhpValue, UserError> {
        self.port().fill_query_vars(args)
    }
    fn prepare_query(
        &self,
        state: &mut speedyspec_wp_users_contracts::UserQueryState,
        owner: &HookValue,
        query: &PhpValue,
    ) -> Result<(), UserError> {
        self.port().prepare_query(state, owner, query)
    }
    fn query(
        &self,
        state: &mut speedyspec_wp_users_contracts::UserQueryState,
        owner: &HookValue,
    ) -> Result<(), UserError> {
        self.port().query(state, owner)
    }
    fn get_search_sql(
        &self,
        s: &PhpValue,
        c: &PhpValue,
        w: &PhpValue,
    ) -> Result<Vec<u8>, UserError> {
        self.port().get_search_sql(s, c, w)
    }
    fn parse_orderby(
        &self,
        state: &mut speedyspec_wp_users_contracts::UserQueryState,
        orderby: &PhpValue,
    ) -> Result<PhpValue, UserError> {
        self.port().parse_orderby(state, orderby)
    }
    fn get_users(&self, args: &PhpValue) -> Result<HookValue, UserError> {
        self.port().get_users(args)
    }
}

impl speedyspec_wp_users_contracts::UserCounts
    for crate::Resolved<dyn speedyspec_wp_users_contracts::UserCounts>
{
    fn count_users(&self, strategy: &PhpValue, site_id: &PhpValue) -> Result<PhpValue, UserError> {
        self.port().count_users(strategy, site_id)
    }
    fn get_user_count(&self, n: &PhpValue) -> Result<i64, UserError> {
        self.port().get_user_count(n)
    }
    fn is_large_user_count(&self, n: &PhpValue) -> Result<HookValue, UserError> {
        self.port().is_large_user_count(n)
    }
    fn maybe_update_user_counts(&self, n: &PhpValue) -> Result<HookValue, UserError> {
        self.port().maybe_update_user_counts(n)
    }
    fn update_user_counts(&self, n: &PhpValue) -> Result<bool, UserError> {
        self.port().update_user_counts(n)
    }
    fn schedule_update_user_counts(&self) -> Result<(), UserError> {
        self.port().schedule_update_user_counts()
    }
    fn users_with_no_role(&self, s: &PhpValue) -> Result<PhpValue, UserError> {
        self.port().users_with_no_role(s)
    }
    fn count_user_posts(
        &self,
        u: &PhpValue,
        t: &PhpValue,
        p: &PhpValue,
    ) -> Result<HookValue, UserError> {
        self.port().count_user_posts(u, t, p)
    }
    fn count_many_users_posts(
        &self,
        u: &PhpValue,
        t: &PhpValue,
        p: &PhpValue,
    ) -> Result<HookValue, UserError> {
        self.port().count_many_users_posts(u, t, p)
    }
}

//! The native functions `user-query.php` calls for `WP_User_Query` and `get_users()`, and the Rust surfaces of the
//! query and the counts bound at their keys.
//!
//! Each method's native reads the object's properties (in `WP_User_Query`'s scope) into a `UserQueryState`, runs the
//! surface bound at `USER_QUERIES` with the object as `$this`, and writes back what changed, also when it fails, so
//! the object holds what WordPress had set at that point.

use speedyspec_php::native::NativeError;
use speedyspec_php_ext::{Key, Value};
use speedyspec_php_serialize::PhpValue;
use speedyspec_php_serialize::semantics::is_empty;
use speedyspec_wp_hooks_contracts::{
    Callback, CallbackId, Count, HasFilterResult, HookApi, HookError, HookName, HookValue,
};
use speedyspec_wp_users::{
    NativeUserCounts as RuleCounts, UserQueryPorts, UserQuerySteps, parse_order, prepare_query,
    query,
};
use speedyspec_wp_users_contracts::{UserCounts, UserError, UserQueries, UserQueryState};

use crate::native::{Native, R, a, back, call_helper, port_error, rust, word};
use crate::query_adapters::PhpUserQueryRoles;
use crate::query_steps::{ObjectSteps, read_state, write_state};
use crate::{Shared, shared};

/// The Hook API as the user query's and the writes' rules use it, converted both ways (Adapter): each argument going
/// in has every value the rules carry made the PHP value again (a live marker the very object, so a callback gets
/// `$userdata`'s objects as RC2 passes them), and a filter's answer comes out as plain values (PHP's references
/// read, an object kept as itself), so the rules can look inside an array a callback returned.
pub(crate) struct QueryHooks<'a>(pub(crate) &'a crate::adapters::ParkingHooks);

/// A value that could not cross into PHP: its exception is the payload a bridge rethrows.
fn crossed(thrown: crate::codec::Thrown) -> HookError {
    HookError {
        message: "a users value could not cross into PHP".into(),
        payload: thrown
            .0
            .map(|exception| std::rc::Rc::new(exception) as std::rc::Rc<dyn std::any::Any>),
    }
}

/// Each argument as a PHP callback takes it ([`crate::codec::hook_in`]).
fn into_php(args: Vec<HookValue>) -> Result<Vec<HookValue>, HookError> {
    args.into_iter()
        .map(|v| crate::codec::hook_in(v).map_err(crossed))
        .collect()
}

impl HookApi for QueryHooks<'_> {
    fn skip_if_empty(&self, hook: &HookName, count: Count) -> Result<bool, HookError> {
        self.0.skip_if_empty(hook, count)
    }
    fn add_filter(
        &self,
        hook: &HookName,
        callback: Callback,
        priority: &HookValue,
        accepted: i64,
    ) -> Result<bool, HookError> {
        self.0.add_filter(hook, callback, priority, accepted)
    }
    fn has_filter(
        &self,
        hook: &HookName,
        callback: Option<&CallbackId>,
        priority: Option<i64>,
    ) -> Result<HasFilterResult, HookError> {
        self.0.has_filter(hook, callback, priority)
    }
    fn remove_filter(
        &self,
        hook: &HookName,
        callback: CallbackId,
        priority: &HookValue,
    ) -> Result<bool, HookError> {
        self.0.remove_filter(hook, callback, priority)
    }
    fn apply_filters(
        &self,
        hook: &HookName,
        value: HookValue,
        args: Vec<HookValue>,
    ) -> Result<HookValue, HookError> {
        let value = crate::codec::hook_in(value).map_err(crossed)?;
        let answer = self.0.apply_filters(hook, value, into_php(args)?)?;
        let plain = crate::codec::from_php(&answer)
            .map_err(|_| HookError::message("the filter's answer can't be read"))?;
        Ok(speedyspec_php_serialize::to_hook_value(&plain))
    }
    fn do_action(&self, hook: &HookName, args: Vec<HookValue>) -> Result<(), HookError> {
        self.0.do_action(hook, into_php(args)?)
    }
    fn do_action_ref_array(&self, hook: &HookName, args: Vec<HookValue>) -> Result<(), HookError> {
        self.0.do_action_ref_array(hook, into_php(args)?)
    }
    fn do_action_deprecated(
        &self,
        hook: &HookName,
        args: Vec<HookValue>,
        version: &HookValue,
        replacement: &HookValue,
        message: &HookValue,
    ) -> Result<(), HookError> {
        self.0
            .do_action_deprecated(hook, into_php(args)?, version, replacement, message)
    }
}

impl Shared {
    /// What the user query and the counts reach, for one call.
    pub(crate) fn query_ports<'a>(&'a self, hooks: &'a QueryHooks<'a>) -> UserQueryPorts<'a> {
        UserQueryPorts {
            hooks,
            wpdb: self.wpdb.as_ref(),
            cache: self.cache.as_ref(),
            network: &self.network,
            sites: self.sites.as_ref(),
            notices: self.notices.as_ref(),
            translator: self.translator.as_ref(),
            formatting: self.formatting.as_ref(),
            clauses: self.clauses.as_ref(),
            posts: self.query_posts.as_ref(),
            sql: self.sql.as_ref(),
            actions: self.actions.as_ref(),
            schedule: self.schedule.as_ref(),
            warmer: self.warmer.as_ref(),
            clock: self.clock.as_ref(),
            roles: &PhpUserQueryRoles,
        }
    }
}

fn shared_user() -> Result<std::rc::Rc<Shared>, UserError> {
    shared().map_err(|_| UserError::Thrown {
        class: "Error".into(),
        message: "the users area is not available".into(),
    })
}

/// `WP_User_Query` and `get_users()` from Rust, resolving the ports on every call; `owner` picks the steps.
pub struct NativeUserQueries;

impl UserQueries for NativeUserQueries {
    fn fill_query_vars(&self, args: &PhpValue) -> Result<PhpValue, UserError> {
        let shared = shared_user()?;
        let hooks = QueryHooks(&shared.hooks);
        let ports = shared.query_ports(&hooks);
        ObjectSteps::new(&ports, HookValue::Null)?.fill_query_vars(args)
    }

    fn prepare_query(
        &self,
        state: &mut UserQueryState,
        owner: &HookValue,
        q: &PhpValue,
    ) -> Result<(), UserError> {
        let shared = shared_user()?;
        let hooks = QueryHooks(&shared.hooks);
        let ports = shared.query_ports(&hooks);
        let steps = ObjectSteps::new(&ports, owner.clone())?;
        prepare_query(state, q, &steps, &ports)
    }

    fn query(&self, state: &mut UserQueryState, owner: &HookValue) -> Result<(), UserError> {
        let shared = shared_user()?;
        let hooks = QueryHooks(&shared.hooks);
        let ports = shared.query_ports(&hooks);
        let steps = ObjectSteps::new(&ports, owner.clone())?;
        steps.adopt_meta(state)?;
        query(state, &steps, &ports)
    }

    fn get_search_sql(
        &self,
        search: &PhpValue,
        columns: &PhpValue,
        wild: &PhpValue,
    ) -> Result<Vec<u8>, UserError> {
        let shared = shared_user()?;
        let hooks = QueryHooks(&shared.hooks);
        speedyspec_wp_users::get_search_sql(search, columns, wild, &shared.query_ports(&hooks))
    }

    fn parse_orderby(
        &self,
        state: &mut UserQueryState,
        orderby: &PhpValue,
    ) -> Result<PhpValue, UserError> {
        let shared = shared_user()?;
        let hooks = QueryHooks(&shared.hooks);
        let ports = shared.query_ports(&hooks);
        let steps = ObjectSteps::new(&ports, HookValue::Null)?;
        steps.adopt_meta(state)?;
        steps.parse_orderby(state, orderby)
    }

    fn get_users(&self, args: &PhpValue) -> Result<HookValue, UserError> {
        let shared = shared_user()?;
        let mut args = shared.formatting.parse_args(args)?;
        if let PhpValue::Array(items) = &mut args {
            speedyspec_php_serialize::semantics::set(items, "count_total", PhpValue::Bool(false));
        }
        let args = crate::adapters::php_value(&args)?;
        let query = crate::adapters::call_helper("make_user_query", &[args])?;
        let results =
            crate::adapters::call_helper("query_get", &[query, Value::Str("results".into())])?;
        Ok(match results {
            Value::Array(items) => Value::Array(items),
            Value::Null => Value::Array(Vec::new()),
            other => Value::Array(vec![(Key::Int(0), other)]),
        })
    }
}

/// user.php's counting functions from Rust, resolving the ports on every call.
pub struct NativeUserCounts;

fn counts<T>(body: impl FnOnce(&RuleCounts) -> Result<T, UserError>) -> Result<T, UserError> {
    let shared = shared_user()?;
    let hooks = QueryHooks(&shared.hooks);
    let ports = shared.query_ports(&hooks);
    body(&RuleCounts::new(&ports))
}

impl UserCounts for NativeUserCounts {
    fn count_users(&self, strategy: &PhpValue, site_id: &PhpValue) -> Result<PhpValue, UserError> {
        counts(|c| c.count_users(strategy, site_id))
    }
    fn get_user_count(&self, network_id: &PhpValue) -> Result<i64, UserError> {
        counts(|c| c.get_user_count(network_id))
    }
    fn is_large_user_count(&self, network_id: &PhpValue) -> Result<HookValue, UserError> {
        counts(|c| c.is_large_user_count(network_id))
    }
    fn maybe_update_user_counts(&self, network_id: &PhpValue) -> Result<HookValue, UserError> {
        counts(|c| c.maybe_update_user_counts(network_id))
    }
    fn update_user_counts(&self, network_id: &PhpValue) -> Result<bool, UserError> {
        counts(|c| c.update_user_counts(network_id))
    }
    fn schedule_update_user_counts(&self) -> Result<(), UserError> {
        counts(|c| c.schedule_update_user_counts())
    }
    fn users_with_no_role(&self, site_id: &PhpValue) -> Result<PhpValue, UserError> {
        counts(|c| c.users_with_no_role(site_id))
    }
    fn count_user_posts(
        &self,
        u: &PhpValue,
        t: &PhpValue,
        p: &PhpValue,
    ) -> Result<HookValue, UserError> {
        counts(|c| c.count_user_posts(u, t, p))
    }
    fn count_many_users_posts(
        &self,
        u: &PhpValue,
        t: &PhpValue,
        p: &PhpValue,
    ) -> Result<HookValue, UserError> {
        counts(|c| c.count_many_users_posts(u, t, p))
    }
}

/// Runs `body` over the object's state and writes back what changed, also when it fails.
fn with_state(
    this: &Value,
    body: impl FnOnce(&mut UserQueryState) -> Result<Value, UserError>,
) -> R {
    let mut state = read_state(this).map_err(port_error)?;
    let answer = body(&mut state);
    let written = write_state(this, &state);
    let answer = answer.map_err(port_error)?;
    written.map_err(port_error)?;
    Ok(answer)
}

/// `WP_User_Query::__construct( $query )` (L77-L82): `prepare_query()` and `query()` on the object, through PHP.
fn construct(args: &[Value]) -> R {
    let (this, q) = (a(args, 0), a(args, 1));
    if !is_empty(&rust(&q)?) {
        call_helper(
            "query_call",
            &[this.clone(), word("prepare_query"), list(vec![q])],
        )?;
        call_helper("query_call", &[this, word("query"), list(Vec::new())])?;
    }
    Ok(Value::Null)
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

/// `WP_User_Query::fill_query_vars( $args )` (L92-L127).
fn fill_query_vars(args: &[Value]) -> R {
    let filled = shared()?
        .queries
        .fill_query_vars(&rust(&a(args, 0))?)
        .map_err(port_error)?;
    back(&filled)
}

/// `WP_User_Query::prepare_query( $query )` (L265-L773).
fn prepare(args: &[Value]) -> R {
    let (this, q) = (a(args, 0), rust(&a(args, 1))?);
    let queries = shared()?.queries.clone();
    with_state(&this, |state| {
        queries
            .prepare_query(state, &this, &q)
            .map(|()| Value::Null)
    })
}

/// `WP_User_Query::query()` (L782-L902).
fn run(args: &[Value]) -> R {
    let this = a(args, 0);
    let queries = shared()?.queries.clone();
    with_state(&this, |state| {
        queries.query(state, &this).map(|()| Value::Null)
    })
}

/// `WP_User_Query::get( $query_var )` (L912-L914).
fn get(args: &[Value]) -> R {
    let state = read_state(&a(args, 0)).map_err(port_error)?;
    let shared = shared()?;
    let hooks = QueryHooks(&shared.hooks);
    let ports = shared.query_ports(&hooks);
    let steps = speedyspec_wp_users::RustSteps::new(&ports, HookValue::Null);
    back(&steps.get(&state, &rust(&a(args, 1))?).map_err(port_error)?)
}

/// `WP_User_Query::set( $query_var, $value )` (L924-L926).
fn set(args: &[Value]) -> R {
    let key = match rust(&a(args, 1))? {
        PhpValue::Int(i) => Key::Int(i),
        other => Key::Str(
            String::from_utf8_lossy(&speedyspec_php_serialize::semantics::to_php_string(&other))
                .into_owned(),
        ),
    };
    call_helper(
        "query_vars_assign",
        &[
            a(args, 0),
            Value::Array(vec![(key, a(args, 2))]),
            Value::Array(Vec::new()),
        ],
    )?;
    Ok(Value::Null)
}

/// `WP_User_Query::get_search_sql( $search, $columns, $wild )` (L941-L958).
fn search_sql(args: &[Value]) -> R {
    let sql = shared()?
        .queries
        .get_search_sql(
            &rust(&a(args, 1))?,
            &rust(&a(args, 2))?,
            &rust(&a(args, 3))?,
        )
        .map_err(port_error)?;
    Ok(crate::codec::string(&sql))
}

/// `WP_User_Query::get_results()` and `get_total()` (L968-L981).
fn results(args: &[Value]) -> R {
    call_helper("query_get", &[a(args, 0), word("results")])
}

fn total(args: &[Value]) -> R {
    call_helper("query_get", &[a(args, 0), word("total_users")])
}

/// `WP_User_Query::parse_orderby( $orderby )` (L993-L1039).
fn orderby(args: &[Value]) -> R {
    let (this, name) = (a(args, 0), rust(&a(args, 1))?);
    let queries = shared()?.queries.clone();
    with_state(&this, |state| {
        let term = queries.parse_orderby(state, &name)?;
        crate::adapters::php_value(&term)
    })
}

/// `WP_User_Query::generate_cache_key( $deprecated, $sql )` (L1053-L1062).
fn cache_key(args: &[Value]) -> R {
    let shared = shared()?;
    let hooks = QueryHooks(&shared.hooks);
    let ports = shared.query_ports(&hooks);
    let steps = speedyspec_wp_users::RustSteps::new(&ports, HookValue::Null);
    let sql = speedyspec_php_serialize::semantics::to_php_string(&rust(&a(args, 2))?);
    back(
        &steps
            .generate_cache_key(&rust(&a(args, 1))?, &sql)
            .map_err(port_error)?,
    )
}

/// `WP_User_Query::get_cache_last_changed( $args )` (L1072-L1104).
fn last_changed(args: &[Value]) -> R {
    let shared = shared()?;
    let hooks = QueryHooks(&shared.hooks);
    let ports = shared.query_ports(&hooks);
    let steps = speedyspec_wp_users::RustSteps::new(&ports, HookValue::Null);
    back(
        &steps
            .get_cache_last_changed(&rust(&a(args, 1))?)
            .map_err(port_error)?,
    )
}

/// `WP_User_Query::parse_order( $order )` (L1114-L1124).
fn order(args: &[Value]) -> R {
    Ok(word(parse_order(&rust(&a(args, 1))?)))
}

const E_USER_DEPRECATED: i64 = 16384;

fn compat(this: &Value, name: &Value) -> Result<bool, NativeError> {
    let fields = rust(&call_helper(
        "query_get",
        &[this.clone(), word("compat_fields")],
    )?)?;
    let name = rust(name)?;
    Ok(matches!(fields, PhpValue::Array(items) if items.iter().any(|(_, v)| *v == name)))
}

fn deprecated(method: &str, message: String) -> Result<(), NativeError> {
    shared()?
        .notices
        .trigger_error(
            &format!("WP_User_Query::{method}"),
            &message,
            E_USER_DEPRECATED,
        )
        .map_err(port_error)
}

fn name_of(value: &Value) -> Result<String, NativeError> {
    Ok(
        String::from_utf8_lossy(&speedyspec_php_serialize::semantics::to_php_string(&rust(
            value,
        )?))
        .into_owned(),
    )
}

/// `WP_User_Query::__get( $name )` (L1135-L1148).
fn magic_get(args: &[Value]) -> R {
    let (this, name) = (a(args, 0), a(args, 1));
    if compat(&this, &name)? {
        return call_helper("query_get", &[this, Value::Str(name_of(&name)?)]);
    }
    deprecated(
        "__get",
        format!(
            "The property `{}` is not declared. Getting a dynamic property is deprecated since version 6.4.0! Instead, declare the property on the class.",
            name_of(&name)?
        ),
    )?;
    Ok(Value::Null)
}

/// `WP_User_Query::__set( $name, $value )` (L1157-L1170).
fn magic_set(args: &[Value]) -> R {
    let (this, name) = (a(args, 0), a(args, 1));
    if compat(&this, &name)? {
        call_helper(
            "query_assign",
            &[
                this,
                Value::Array(vec![(Key::Str(name_of(&name)?), a(args, 2))]),
            ],
        )?;
        return Ok(Value::Null);
    }
    deprecated(
        "__set",
        format!(
            "The property `{}` is not declared. Setting a dynamic property is deprecated since version 6.4.0! Instead, declare the property on the class.",
            name_of(&name)?
        ),
    )?;
    Ok(Value::Null)
}

/// `WP_User_Query::__isset( $name )` (L1179-L1192).
fn magic_isset(args: &[Value]) -> R {
    let (this, name) = (a(args, 0), a(args, 1));
    if compat(&this, &name)? {
        return call_helper("query_isset", &[this, Value::Str(name_of(&name)?)]);
    }
    deprecated(
        "__isset",
        format!(
            "The property `{}` is not declared. Checking `isset()` on a dynamic property is deprecated since version 6.4.0! Instead, declare the property on the class.",
            name_of(&name)?
        ),
    )?;
    Ok(Value::Bool(false))
}

/// `WP_User_Query::__unset( $name )` (L1200-L1215).
fn magic_unset(args: &[Value]) -> R {
    let (this, name) = (a(args, 0), a(args, 1));
    if compat(&this, &name)? {
        call_helper("query_unset", &[this, Value::Str(name_of(&name)?)])?;
        return Ok(Value::Null);
    }
    deprecated(
        "__unset",
        format!(
            "A property `{}` is not declared. Unsetting a dynamic property is deprecated since version 6.4.0! Instead, declare the property on the class.",
            name_of(&name)?
        ),
    )?;
    Ok(Value::Null)
}

/// `WP_User_Query::__call( $name, $arguments )` (L1226-L1231): only `get_search_sql`, which is protected.
fn magic_call(args: &[Value]) -> R {
    if !matches!(a(args, 1), Value::Str(ref name) if name == "get_search_sql") {
        return Ok(Value::Bool(false));
    }
    call_helper(
        "query_call",
        &[a(args, 0), word("get_search_sql"), a(args, 2)],
    )
}

/// `get_users( $args )` (user.php L885-L893).
fn get_users(args: &[Value]) -> R {
    shared()?
        .queries
        .get_users(&rust(&a(args, 0))?)
        .map_err(port_error)
}

pub(crate) const ENTRIES: &[(&str, Native)] = &[
    ("user_query___construct", construct),
    ("user_query_fill_query_vars", fill_query_vars),
    ("user_query_prepare_query", prepare),
    ("user_query_query", run),
    ("user_query_get", get),
    ("user_query_set", set),
    ("user_query_get_search_sql", search_sql),
    ("user_query_get_results", results),
    ("user_query_get_total", total),
    ("user_query_parse_orderby", orderby),
    ("user_query_generate_cache_key", cache_key),
    ("user_query_get_cache_last_changed", last_changed),
    ("user_query_parse_order", order),
    ("user_query___get", magic_get),
    ("user_query___set", magic_set),
    ("user_query___isset", magic_isset),
    ("user_query___unset", magic_unset),
    ("user_query___call", magic_call),
    ("get_users", get_users),
];

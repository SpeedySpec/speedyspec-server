//! [`RustSteps`]: RC2's own body of each step `WP_User_Query` calls on `$this`.

use std::cell::RefCell;

use speedyspec_php_serialize::PhpValue;
use speedyspec_wp_hooks_contracts::{HookName, HookValue};
use speedyspec_wp_users_contracts::{UserError, UserQueryState};

use super::cache::{cache_key, last_changed_salt};
use super::search::get_search_sql;
use super::vars::{fill_query_vars, parse_order};
use super::{UserQueryPorts, UserQuerySteps, orderby};
use crate::php::hook_error;

/// RC2's body of every step, over the ports. `owner` is the object hooks receive as `$this` (null for a Rust-only
/// caller); `new_user` answers the id.
pub struct RustSteps<'a> {
    ports: &'a UserQueryPorts<'a>,
    owner: HookValue,
    meta: RefCell<HookValue>,
    results: RefCell<HookValue>,
}

impl<'a> RustSteps<'a> {
    /// The steps for one query object.
    pub fn new(ports: &'a UserQueryPorts<'a>, owner: HookValue) -> Self {
        Self {
            ports,
            owner,
            meta: RefCell::new(HookValue::Bool(false)),
            results: RefCell::new(HookValue::Null),
        }
    }

    /// The `WP_Meta_Query` the query built, or `false` before `prepare_query()` makes one.
    pub fn meta(&self) -> HookValue {
        self.meta.borrow().clone()
    }

    /// The results as last set, live values included.
    pub fn results(&self) -> HookValue {
        self.results.borrow().clone()
    }

    /// `parse_orderby()`'s body with `outer` as `$this`, so a step that wraps these one sees its own `get()`.
    pub fn parse_orderby_for(
        &self,
        outer: &dyn UserQuerySteps,
        state: &mut UserQueryState,
        orderby: &PhpValue,
    ) -> Result<PhpValue, UserError> {
        let meta = self.meta();
        orderby::parse_orderby(state, orderby, &meta, outer, self.ports)
    }

    fn fire(&self, hook: &str) -> Result<(), UserError> {
        self.ports
            .hooks
            .do_action_ref_array(&HookName::from(hook), vec![self.owner.clone()])
            .map_err(hook_error)
    }
}

impl UserQuerySteps for RustSteps<'_> {
    fn owner(&self) -> &HookValue {
        &self.owner
    }

    fn fill_query_vars(&self, args: &PhpValue) -> Result<PhpValue, UserError> {
        let parsed = match args {
            PhpValue::Array(_) => args.clone(),
            other => self.ports.formatting.parse_args(other)?,
        };
        Ok(fill_query_vars(parsed, self.ports.sites.current_blog_id()?))
    }

    fn parse_order(&self, order: &PhpValue) -> Result<PhpValue, UserError> {
        Ok(PhpValue::Str(parse_order(order).as_bytes().to_vec()))
    }

    fn parse_orderby(
        &self,
        state: &mut UserQueryState,
        orderby: &PhpValue,
    ) -> Result<PhpValue, UserError> {
        let meta = self.meta();
        orderby::parse_orderby(state, orderby, &meta, self, self.ports)
    }

    fn get_search_sql(
        &self,
        search: &PhpValue,
        columns: &PhpValue,
        wild: &PhpValue,
    ) -> Result<PhpValue, UserError> {
        Ok(PhpValue::Str(get_search_sql(
            search, columns, wild, self.ports,
        )?))
    }

    fn get(&self, state: &UserQueryState, query_var: &PhpValue) -> Result<PhpValue, UserError> {
        Ok(
            crate::values::entry(&state.query_vars, &crate::values::key_of(query_var))
                .cloned()
                .unwrap_or(PhpValue::Null),
        )
    }

    fn generate_cache_key(&self, _qv: &PhpValue, sql: &[u8]) -> Result<PhpValue, UserError> {
        Ok(PhpValue::Str(cache_key(sql, self.ports)?))
    }

    fn get_cache_last_changed(&self, qv: &PhpValue) -> Result<PhpValue, UserError> {
        last_changed_salt(qv, self.ports)
    }

    fn new_user(&self, id: &HookValue, _blog_id: &PhpValue) -> Result<HookValue, UserError> {
        Ok(id.clone())
    }

    fn copy_ids(&self, results: &HookValue) -> Result<Option<HookValue>, UserError> {
        Ok(super::run::copy_ids(results))
    }

    fn set_meta_query(
        &self,
        state: &mut UserQueryState,
        meta: &HookValue,
    ) -> Result<(), UserError> {
        *self.meta.borrow_mut() = meta.clone();
        // A live PHP object has no serialized form; its caller keeps the object's own value.
        if let Some(value) = crate::php::pv(meta) {
            state.meta_query = value;
        }
        Ok(())
    }

    fn users_pre_query(&self, _state: &mut UserQueryState) -> Result<HookValue, UserError> {
        self.ports
            .hooks
            .apply_filters(
                &HookName::from("users_pre_query"),
                HookValue::Null,
                vec![self.owner.clone()],
            )
            .map_err(hook_error)
    }

    fn set_results(&self, state: &mut UserQueryState, results: HookValue) -> Result<(), UserError> {
        state.results = crate::php::pv(&results).unwrap_or(PhpValue::Null);
        *self.results.borrow_mut() = results;
        Ok(())
    }

    fn before_hook(&self, _state: &UserQueryState) -> Result<(), UserError> {
        Ok(())
    }

    fn after_hook(&self, _state: &mut UserQueryState) -> Result<(), UserError> {
        Ok(())
    }

    fn pre_get_users(&self, _state: &mut UserQueryState) -> Result<(), UserError> {
        self.fire("pre_get_users")
    }

    fn pre_user_query(&self, _state: &mut UserQueryState) -> Result<(), UserError> {
        self.fire("pre_user_query")
    }
}

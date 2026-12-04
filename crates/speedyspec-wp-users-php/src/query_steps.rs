//! The user query's steps over a live `WP_User_Query` (Template Method's PHP side, Decorator over [`RustSteps`]).
//!
//! The object is authoritative. [`ObjectSteps`] writes the state to the object before each hook that receives
//! `$this` (`pre_get_users`, `users_pre_query`, `pre_user_query`) and reads it back after, so a callback's change is
//! the one used. For exactly `WP_User_Query` the logic steps are RC2's own in Rust; for a subclass each one calls the
//! object's method through PHP (written first, read back after), so an override runs.

use speedyspec_php_ext::{Key, Value};
use speedyspec_php_serialize::{PhpKey, PhpValue};
use speedyspec_wp_hooks_contracts::{HookName, HookValue};
use speedyspec_wp_users::{RustSteps, UserQueryPorts, UserQuerySteps};
use speedyspec_wp_users_contracts::{USER_QUERY_PROPERTIES, UserError, UserQueryState};

use crate::adapters::{call_helper, failed, php_value, truthy};
use crate::codec::{from_php, string};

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

fn kept(value: &Value) -> Result<PhpValue, UserError> {
    from_php(value).map_err(failed)
}

/// The object's eleven properties as the rules' state; an unset one is null.
pub(crate) fn read_state(object: &Value) -> Result<UserQueryState, UserError> {
    let props = kept(&call_helper("query_props", std::slice::from_ref(object))?)?;
    let get = |name: &str| match &props {
        PhpValue::Array(items) => items
            .iter()
            .find(|(k, _)| matches!(k, PhpKey::Str(s) if s == name.as_bytes()))
            .map(|(_, v)| v.clone()),
        _ => None,
    };
    let mut state = UserQueryState::default();
    for name in USER_QUERY_PROPERTIES {
        let value = get(name).unwrap_or(PhpValue::Null);
        match name {
            "query_vars" => state.query_vars = value,
            "results" => state.results = value,
            "total_users" => state.total_users = value,
            "meta_query" => state.meta_query = value,
            "request" => state.request = value,
            "compat_fields" => state.compat_fields = value,
            "query_fields" => state.query_fields = value,
            "query_from" => state.query_from = value,
            "query_where" => state.query_where = value,
            "query_orderby" => state.query_orderby = value,
            _ => state.query_limit = value,
        }
    }
    Ok(state)
}

fn field<'a>(state: &'a UserQueryState, name: &str) -> &'a PhpValue {
    match name {
        "query_vars" => &state.query_vars,
        "results" => &state.results,
        "total_users" => &state.total_users,
        "meta_query" => &state.meta_query,
        "request" => &state.request,
        "compat_fields" => &state.compat_fields,
        "query_fields" => &state.query_fields,
        "query_from" => &state.query_from,
        "query_where" => &state.query_where,
        "query_orderby" => &state.query_orderby,
        _ => &state.query_limit,
    }
}

fn keys(value: &PhpValue) -> Option<Vec<PhpKey>> {
    match value {
        PhpValue::Array(items) => Some(items.iter().map(|(k, _)| k.clone()).collect()),
        _ => None,
    }
}

fn key_value(key: &PhpKey) -> Key {
    match key {
        PhpKey::Int(i) => Key::Int(*i),
        PhpKey::Str(s) => Key::Str(String::from_utf8_lossy(s).into_owned()),
    }
}

/// Writes what changed in `state` to the object: each property that differs from the object's, and `query_vars`
/// entry by entry while its keys keep their order (as `$qv =& $this->query_vars` writes them), else whole.
pub(crate) fn write_state(object: &Value, state: &UserQueryState) -> Result<(), UserError> {
    let now = read_state(object)?;
    let mut props: Vec<(Key, Value)> = Vec::new();
    for name in USER_QUERY_PROPERTIES {
        let (old, new) = (field(&now, name), field(state, name));
        if old == new {
            continue;
        }
        if name == "query_vars"
            && let (
                Some(old_keys),
                Some(new_keys),
                PhpValue::Array(old_items),
                PhpValue::Array(new_items),
            ) = (keys(old), keys(new), old, new)
        {
            let common: Vec<&PhpKey> = old_keys.iter().filter(|k| new_keys.contains(k)).collect();
            let order_kept = new_keys
                .iter()
                .filter(|k| old_keys.contains(k))
                .collect::<Vec<_>>()
                == common;
            if order_kept
                && new_keys.starts_with(
                    &old_keys
                        .iter()
                        .filter(|k| new_keys.contains(k))
                        .cloned()
                        .collect::<Vec<_>>(),
                )
            {
                let gone: Vec<(Key, Value)> = old_keys
                    .iter()
                    .filter(|k| !new_keys.contains(k))
                    .enumerate()
                    .map(|(i, k)| {
                        (
                            Key::Int(i as i64),
                            match k {
                                PhpKey::Int(n) => Value::Int(*n),
                                PhpKey::Str(s) => string(s),
                            },
                        )
                    })
                    .collect();
                let mut changed: Vec<(Key, Value)> = Vec::new();
                for (k, v) in new_items {
                    if old_items.iter().find(|(ok, _)| ok == k).map(|(_, ov)| ov) != Some(v) {
                        changed.push((key_value(k), php_value(v)?));
                    }
                }
                call_helper(
                    "query_vars_assign",
                    &[object.clone(), Value::Array(changed), Value::Array(gone)],
                )?;
                continue;
            }
        }
        props.push((Key::Str(name.to_owned()), php_value(new)?));
    }
    if !props.is_empty() {
        call_helper("query_assign", &[object.clone(), Value::Array(props)])?;
    }
    Ok(())
}

/// The steps of one live `WP_User_Query` (or of none, for a Rust caller).
pub(crate) struct ObjectSteps<'a> {
    owner: Value,
    inner: RustSteps<'a>,
    ports: &'a UserQueryPorts<'a>,
    exact: bool,
}

impl<'a> ObjectSteps<'a> {
    /// The steps for `owner`: RC2's own when it is exactly `WP_User_Query` (or null), the object's methods for a
    /// subclass.
    pub(crate) fn new(ports: &'a UserQueryPorts<'a>, owner: Value) -> Result<Self, UserError> {
        let live = speedyspec_php::object_id(&owner).is_some();
        let exact = !live
            || truthy(&call_helper(
                "query_is_exact",
                std::slice::from_ref(&owner),
            )?);
        Ok(Self {
            inner: RustSteps::new(ports, owner.clone()),
            owner,
            ports,
            exact,
        })
    }

    fn live(&self) -> bool {
        speedyspec_php::object_id(&self.owner).is_some()
    }

    /// `$this->$method( ...$args )` through PHP, the state written before and read back after.
    fn call(
        &self,
        state: Option<&mut UserQueryState>,
        method: &str,
        args: Vec<Value>,
    ) -> Result<Value, UserError> {
        match state {
            Some(state) => {
                write_state(&self.owner, state)?;
                let answer = call_helper(
                    "query_call",
                    &[self.owner.clone(), word(method), list(args)],
                );
                *state = read_state(&self.owner)?;
                answer
            }
            None => call_helper(
                "query_call",
                &[self.owner.clone(), word(method), list(args)],
            ),
        }
    }

    /// Fires `hook` with the object, the state written before and read back after.
    fn around(
        &self,
        state: &mut UserQueryState,
        fire: impl FnOnce() -> Result<HookValue, UserError>,
    ) -> Result<HookValue, UserError> {
        if !self.live() {
            return fire();
        }
        write_state(&self.owner, state)?;
        let answer = fire();
        *state = read_state(&self.owner)?;
        answer
    }

    /// `$this->meta_query` as the steps read it, from the state's object.
    pub(crate) fn adopt_meta(&self, state: &mut UserQueryState) -> Result<(), UserError> {
        let meta = php_value(&state.meta_query)?;
        self.inner.set_meta_query(state, &meta)
    }
}

impl UserQuerySteps for ObjectSteps<'_> {
    fn owner(&self) -> &HookValue {
        &self.owner
    }

    fn fill_query_vars(&self, args: &PhpValue) -> Result<PhpValue, UserError> {
        if self.exact {
            return self.inner.fill_query_vars(args);
        }
        kept(&self.call(None, "fill_query_vars", vec![php_value(args)?])?)
    }

    fn parse_order(&self, order: &PhpValue) -> Result<PhpValue, UserError> {
        if self.exact {
            return self.inner.parse_order(order);
        }
        kept(&self.call(None, "parse_order", vec![php_value(order)?])?)
    }

    fn parse_orderby(
        &self,
        state: &mut UserQueryState,
        orderby: &PhpValue,
    ) -> Result<PhpValue, UserError> {
        if self.exact {
            return self.inner.parse_orderby_for(self, state, orderby);
        }
        kept(&self.call(Some(state), "parse_orderby", vec![php_value(orderby)?])?)
    }

    fn get_search_sql(
        &self,
        search: &PhpValue,
        columns: &PhpValue,
        wild: &PhpValue,
    ) -> Result<PhpValue, UserError> {
        if self.exact {
            return self.inner.get_search_sql(search, columns, wild);
        }
        kept(&self.call(
            None,
            "get_search_sql",
            vec![php_value(search)?, php_value(columns)?, php_value(wild)?],
        )?)
    }

    fn get(&self, state: &UserQueryState, var: &PhpValue) -> Result<PhpValue, UserError> {
        if self.exact {
            return self.inner.get(state, var);
        }
        let mut copy = state.clone();
        kept(&self.call(Some(&mut copy), "get", vec![php_value(var)?])?)
    }

    fn generate_cache_key(&self, qv: &PhpValue, sql: &[u8]) -> Result<PhpValue, UserError> {
        if self.exact {
            return self.inner.generate_cache_key(qv, sql);
        }
        kept(&self.call(
            None,
            "generate_cache_key",
            vec![php_value(qv)?, string(sql)],
        )?)
    }

    fn get_cache_last_changed(&self, qv: &PhpValue) -> Result<PhpValue, UserError> {
        if self.exact {
            return self.inner.get_cache_last_changed(qv);
        }
        kept(&self.call(None, "get_cache_last_changed", vec![php_value(qv)?])?)
    }

    fn new_user(&self, id: &HookValue, blog_id: &PhpValue) -> Result<HookValue, UserError> {
        if !self.live() {
            return self.inner.new_user(id, blog_id);
        }
        call_helper(
            "make_user",
            &[php_value(&kept(id)?)?, word(""), php_value(blog_id)?],
        )
    }

    fn copy_ids(&self, results: &HookValue) -> Result<Option<HookValue>, UserError> {
        let rows = kept(results)?;
        let live_row = matches!(&rows, PhpValue::Array(items)
            if items.iter().any(|(_, row)| matches!(row, PhpValue::Custom { .. })));
        if !live_row {
            return self.inner.copy_ids(results);
        }
        call_helper("copy_ids", &[php_value(&rows)?]).map(Some)
    }

    fn set_meta_query(
        &self,
        state: &mut UserQueryState,
        meta: &HookValue,
    ) -> Result<(), UserError> {
        self.inner.set_meta_query(state, meta)?;
        if self.live() {
            call_helper(
                "query_assign",
                &[
                    self.owner.clone(),
                    Value::Array(vec![(Key::Str("meta_query".into()), meta.clone())]),
                ],
            )?;
            state.meta_query = kept(meta)?;
        }
        Ok(())
    }

    fn users_pre_query(&self, state: &mut UserQueryState) -> Result<HookValue, UserError> {
        let (hooks, owner) = (self.ports.hooks, self.owner.clone());
        self.around(state, || {
            hooks
                .apply_filters(
                    &HookName::from("users_pre_query"),
                    HookValue::Null,
                    vec![owner],
                )
                .map_err(|e| UserError::Hook(e.to_string()))
        })
    }

    fn set_results(&self, state: &mut UserQueryState, results: HookValue) -> Result<(), UserError> {
        self.inner.set_results(state, results.clone())?;
        state.results = kept(&results)?;
        Ok(())
    }

    fn before_hook(&self, state: &UserQueryState) -> Result<(), UserError> {
        if self.live() {
            write_state(&self.owner, state)?;
        }
        Ok(())
    }

    fn after_hook(&self, state: &mut UserQueryState) -> Result<(), UserError> {
        if self.live() {
            *state = read_state(&self.owner)?;
        }
        Ok(())
    }

    fn pre_get_users(&self, state: &mut UserQueryState) -> Result<(), UserError> {
        let inner = &self.inner;
        self.around(state, || {
            let mut scratch = UserQueryState::default();
            inner.pre_get_users(&mut scratch).map(|()| HookValue::Null)
        })
        .map(|_| ())
    }

    fn pre_user_query(&self, state: &mut UserQueryState) -> Result<(), UserError> {
        let inner = &self.inner;
        self.around(state, || {
            let mut scratch = UserQueryState::default();
            inner.pre_user_query(&mut scratch).map(|()| HookValue::Null)
        })
        .map(|_| ())
    }
}

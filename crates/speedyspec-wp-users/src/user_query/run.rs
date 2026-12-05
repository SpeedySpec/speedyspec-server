//! `WP_User_Query::query()` (class-wp-user-query.php L782-L902) and `get_users()` (user.php L885-L893).

use speedyspec_php_serialize::semantics::{is_empty, to_php_int, to_php_string};
use speedyspec_php_serialize::{PhpKey, PhpValue};
use speedyspec_wp_db_contracts::{QueryOutcome, WpDbError};
use speedyspec_wp_hooks_contracts::{HookName, HookValue, Key};
use speedyspec_wp_users_contracts::{UserError, UserQueries, UserQueryState};

use super::cache::{get_salted, set_salted};
use super::vars::{set_var, var};
use super::{RustSteps, UserQueryPorts, UserQuerySteps, prepare_query};
use crate::php::{hook_error, hs, hv, pv, sprintf_str, truthy};

/// A database failure as the user query sees it: a hook's failure is the caller's; any other is wpdb's printed
/// error and an empty answer.
fn failed(e: WpDbError) -> Result<(), UserError> {
    match e {
        WpDbError::Hook(hook) => {
            let message = hook.message.clone();
            // The `From` conversion keeps the failure in `wpdb`'s side channel for the PHP bridge.
            let _: WpDbError = hook.into();
            Err(UserError::Hook(message))
        }
        _ => Ok(()),
    }
}

fn rows(
    ports: &UserQueryPorts,
    sql: &[u8],
) -> Result<Vec<speedyspec_wp_db_contracts::WpRow>, UserError> {
    match ports.wpdb.query_bytes(sql) {
        Ok(QueryOutcome::Rows(rows)) => Ok(rows.as_ref().clone()),
        Ok(_) => Ok(Vec::new()),
        Err(e) => failed(e).map(|()| Vec::new()),
    }
}

fn cell(value: &Option<Vec<u8>>) -> PhpValue {
    value
        .as_ref()
        .map_or(PhpValue::Null, |b| PhpValue::Str(b.clone()))
}

/// `$wpdb->get_col( $sql )`: the first column of each row.
pub(crate) fn get_col(ports: &UserQueryPorts, sql: &[u8]) -> Result<PhpValue, UserError> {
    Ok(PhpValue::Array(
        rows(ports, sql)?
            .iter()
            .enumerate()
            .map(|(i, row)| {
                (
                    PhpKey::Int(i as i64),
                    row.fields.first().map_or(PhpValue::Null, |(_, v)| cell(v)),
                )
            })
            .collect(),
    ))
}

/// `$wpdb->get_results( $sql )`: each row a `stdClass`.
pub(crate) fn get_results(ports: &UserQueryPorts, sql: &[u8]) -> Result<PhpValue, UserError> {
    Ok(PhpValue::Array(
        rows(ports, sql)?
            .iter()
            .enumerate()
            .map(|(i, row)| {
                (
                    PhpKey::Int(i as i64),
                    PhpValue::Object {
                        class: "stdClass".into(),
                        properties: row
                            .fields
                            .iter()
                            .map(|(name, v)| (PhpKey::Str(name.as_bytes().to_vec()), cell(v)))
                            .collect(),
                    },
                )
            })
            .collect(),
    ))
}

/// `$wpdb->get_results( $sql, ARRAY_N )`: each row a list.
pub(crate) fn get_results_n(
    ports: &UserQueryPorts,
    sql: &[u8],
) -> Result<Vec<Vec<PhpValue>>, UserError> {
    Ok(rows(ports, sql)?
        .iter()
        .map(|row| row.fields.iter().map(|(_, v)| cell(v)).collect())
        .collect())
}

/// `$wpdb->get_var( $sql )`: the first row's first column, or null.
pub(crate) fn get_var(ports: &UserQueryPorts, sql: &[u8]) -> Result<PhpValue, UserError> {
    Ok(rows(ports, sql)?
        .first()
        .and_then(|row| row.fields.first())
        .map_or(PhpValue::Null, |(_, v)| cell(v)))
}

/// `$row->id = $row->ID` for each row, when the first row has an `ID` (L888-L892).
fn with_id(rows: PhpValue) -> PhpValue {
    let PhpValue::Array(items) = rows else {
        return rows;
    };
    let id_key = PhpKey::Str(b"ID".to_vec());
    let first_has_id = items
        .iter()
        .find(|(k, _)| *k == PhpKey::Int(0))
        .is_some_and(|(_, row)| {
            matches!(row, PhpValue::Object { properties, .. }
            if properties.iter().any(|(k, v)| *k == id_key && !matches!(v, PhpValue::Null)))
        });
    if !first_has_id {
        return PhpValue::Array(items);
    }
    PhpValue::Array(
        items
            .into_iter()
            .map(|(k, row)| match row {
                PhpValue::Object {
                    class,
                    mut properties,
                } => {
                    let id = properties
                        .iter()
                        .find(|(p, _)| *p == id_key)
                        .map_or(PhpValue::Null, |(_, v)| v.clone());
                    let slot = PhpKey::Str(b"id".to_vec());
                    match properties.iter_mut().find(|(p, _)| *p == slot) {
                        Some(existing) => existing.1 = id,
                        None => properties.push((slot, id)),
                    }
                    (k, PhpValue::Object { class, properties })
                }
                other => (k, other),
            })
            .collect(),
    )
}

/// `WP_User_Query::query()` (L782-L902): the `plugins_loaded` notice, `cache_results` false for more than three
/// array fields, `users_pre_query`, the request with RC2's whitespace, the salted `user-queries` cache, the rows or
/// ids, `found_users_query`, the salted write, then the `id` copy or `cache_users()` and `new WP_User` per id.
pub fn query(
    state: &mut UserQueryState,
    steps: &dyn UserQuerySteps,
    ports: &UserQueryPorts,
) -> Result<(), UserError> {
    if ports.actions.did_action("plugins_loaded")? == 0 {
        let format = ports
            .translator
            .translate("User queries should not be run before the %s hook.", None)?;
        ports.notices.doing_it_wrong(
            "WP_User_Query::query",
            &sprintf_str(&format, &["<code>plugins_loaded</code>"])?,
            "6.1.1",
        )?;
    }
    if let PhpValue::Array(fields) = var(&state.query_vars, "fields")
        && fields.len() > 3
    {
        set_var(
            &mut state.query_vars,
            "cache_results",
            PhpValue::Bool(false),
        );
    }
    let pre = steps.users_pre_query(state)?;
    let results = if matches!(pre, HookValue::Null) {
        let request = [
            b"SELECT ".as_slice(),
            &to_php_string(&state.query_fields),
            b"\n\t\t\t\t ",
            &to_php_string(&state.query_from),
            b"\n\t\t\t\t ",
            &to_php_string(&state.query_where),
            b"\n\t\t\t\t ",
            &to_php_string(&state.query_orderby),
            b"\n\t\t\t\t ",
            &to_php_string(&state.query_limit),
        ]
        .concat();
        state.request = PhpValue::Str(request.clone());
        let qv = state.query_vars.clone();
        let key = steps.generate_cache_key(&qv, &request)?;
        let salt = steps.get_cache_last_changed(&qv)?;
        let cached = if truthy(&hv(var(&qv, "cache_results"))) {
            get_salted(ports.cache, &key, "user-queries", &salt)?
        } else {
            None
        };
        let found = |entry: &HookValue, name: &str| match entry {
            HookValue::Array(items) => items
                .iter()
                .find(|(k, _)| matches!(k, Key::Str(s) if s == name))
                .map_or(HookValue::Null, |(_, v)| v.clone()),
            _ => HookValue::Null,
        };
        if let Some(entry) = cached {
            state.total_users = pv(&found(&entry, "total_users")).unwrap_or(PhpValue::Null);
            found(&entry, "user_data")
        } else {
            let fields = var(&qv, "fields");
            let results = if matches!(fields, PhpValue::Array(_)) {
                // The rows are objects in PHP, so the cached entry shares them and sees the `id` copy below
                // (L888-L892); a Rust cache holds a copy, so the copy is made first.
                with_id(get_results(ports, &request)?)
            } else {
                get_col(ports, &request)?
            };
            if !is_empty(var(&qv, "count_total")) {
                steps.before_hook(state)?;
                let found_query = ports
                    .hooks
                    .apply_filters(
                        &HookName::from("found_users_query"),
                        hs(b"SELECT FOUND_ROWS()"),
                        vec![steps.owner().clone()],
                    )
                    .map_err(hook_error);
                steps.after_hook(state)?;
                let found_query = found_query?;
                let sql = pv(&found_query).map_or_else(Vec::new, |v| to_php_string(&v));
                state.total_users = PhpValue::Int(to_php_int(&get_var(ports, &sql)?));
            }
            if truthy(&hv(var(&qv, "cache_results"))) {
                let data = HookValue::Array(vec![
                    (Key::Str("user_data".into()), hv(&results)),
                    (Key::Str("total_users".into()), hv(&state.total_users)),
                ]);
                set_salted(ports.cache, &key, data, "user-queries", &salt, 0)?;
            }
            hv(&results)
        }
    } else {
        pre
    };
    steps.set_results(state, results.clone())?;
    if !truthy(&results) {
        return Ok(());
    }
    let fields = var(&state.query_vars, "fields").clone();
    if matches!(fields, PhpValue::Array(_)) {
        if let Some(copied) = steps.copy_ids(&results)? {
            steps.set_results(state, copied)?;
        }
    } else if matches!(&fields, PhpValue::Str(f) if f == b"all_with_meta" || f == b"all") {
        ports.warmer.cache_users(&results)?;
        let keyed = matches!(&fields, PhpValue::Str(f) if f == b"all_with_meta");
        let blog_id = var(&state.query_vars, "blog_id").clone();
        let mut built: Vec<(Key, HookValue)> = Vec::new();
        if let HookValue::Array(ids) = &results {
            for (_, id) in ids {
                let user = steps.new_user(id, &blog_id)?;
                if keyed {
                    let id_value = match pv(id) {
                        Some(PhpValue::Object { class, .. } | PhpValue::Custom { class, .. }) => {
                            return Err(offset_type(&class));
                        }
                        Some(value) => value,
                        None => return Err(offset_type("object")),
                    };
                    let key = match crate::values::key_of(&id_value) {
                        PhpKey::Int(i) => Key::Int(i),
                        PhpKey::Str(s) => Key::Str(String::from_utf8_lossy(&s).into_owned()),
                    };
                    match built.iter_mut().find(|(k, _)| *k == key) {
                        Some(slot) => slot.1 = user,
                        None => built.push((key, user)),
                    }
                } else {
                    let next = built.len() as i64;
                    built.push((Key::Int(next), user));
                }
            }
        }
        steps.set_results(state, HookValue::Array(built))?;
    }
    Ok(())
}

/// `WP_User_Query` and `get_users()` from Rust, RC2's steps over the ports: a Rust caller gets ids or rows.
pub struct NativeUserQueries<'a> {
    ports: &'a UserQueryPorts<'a>,
}

impl<'a> NativeUserQueries<'a> {
    /// The surface over one call's ports.
    pub fn new(ports: &'a UserQueryPorts<'a>) -> Self {
        Self { ports }
    }
}

impl UserQueries for NativeUserQueries<'_> {
    fn fill_query_vars(&self, args: &PhpValue) -> Result<PhpValue, UserError> {
        RustSteps::new(self.ports, HookValue::Null).fill_query_vars(args)
    }

    fn prepare_query(
        &self,
        state: &mut UserQueryState,
        owner: &HookValue,
        query: &PhpValue,
    ) -> Result<(), UserError> {
        prepare_query(
            state,
            query,
            &RustSteps::new(self.ports, owner.clone()),
            self.ports,
        )
    }

    fn query(&self, state: &mut UserQueryState, owner: &HookValue) -> Result<(), UserError> {
        query(
            state,
            &RustSteps::new(self.ports, owner.clone()),
            self.ports,
        )
    }

    fn get_search_sql(
        &self,
        search: &PhpValue,
        columns: &PhpValue,
        wild: &PhpValue,
    ) -> Result<Vec<u8>, UserError> {
        super::get_search_sql(search, columns, wild, self.ports)
    }

    fn parse_orderby(
        &self,
        state: &mut UserQueryState,
        orderby: &PhpValue,
    ) -> Result<PhpValue, UserError> {
        RustSteps::new(self.ports, HookValue::Null).parse_orderby(state, orderby)
    }

    fn get_users(&self, args: &PhpValue) -> Result<HookValue, UserError> {
        let mut args = match args {
            PhpValue::Array(_) => args.clone(),
            other => self.ports.formatting.parse_args(other)?,
        };
        set_var(&mut args, "count_total", PhpValue::Bool(false));
        let mut state = UserQueryState::default();
        let steps = RustSteps::new(self.ports, HookValue::Null);
        if !is_empty(&args) {
            prepare_query(&mut state, &args, &steps, self.ports)?;
            query(&mut state, &steps, self.ports)?;
        }
        Ok(match steps.results() {
            HookValue::Array(items) => HookValue::Array(items),
            HookValue::Null => HookValue::Array(Vec::new()),
            other => HookValue::Array(vec![(Key::Int(0), other)]),
        })
    }
}

/// `$r[ $userid ]` with an object: PHP 8's `TypeError`.
fn offset_type(class: &str) -> UserError {
    UserError::Type(format!("Cannot access offset of type {class} on array"))
}

/// RC2's `id` copy (L880-L884) on rows the rules hold as values: `None` when the first row has no `ID` or a row is
/// a live object (the PHP side copies onto those).
pub(crate) fn copy_ids(results: &HookValue) -> Option<HookValue> {
    let Some(PhpValue::Array(items)) = pv(results) else {
        return None;
    };
    let first_has_id = items
        .iter()
        .find(|(k, _)| *k == PhpKey::Int(0))
        .is_some_and(|(_, row)| {
            matches!(row, PhpValue::Object { properties, .. }
                if properties.iter().any(|(k, v)| *k == PhpKey::Str(b"ID".to_vec()) && !matches!(v, PhpValue::Null)))
        });
    if !first_has_id {
        return None;
    }
    let copied: Vec<(PhpKey, PhpValue)> = items
        .into_iter()
        .map(|(k, row)| match row {
            PhpValue::Object {
                class,
                mut properties,
            } => {
                let id = properties
                    .iter()
                    .find(|(p, _)| *p == PhpKey::Str(b"ID".to_vec()))
                    .map_or(PhpValue::Null, |(_, v)| v.clone());
                let slot = PhpKey::Str(b"id".to_vec());
                match properties.iter_mut().find(|(p, _)| *p == slot) {
                    Some(existing) => existing.1 = id,
                    None => properties.push((slot, id)),
                }
                (k, PhpValue::Object { class, properties })
            }
            other => (k, other),
        })
        .collect();
    Some(hv(&PhpValue::Array(copied)))
}

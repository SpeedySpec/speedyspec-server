//! The user caches (Identity Map over the object cache): `update_user_caches()`, `clean_user_cache()`,
//! `cache_users()` with `_get_non_cached_ids()`, and `wp_cache_set_last_changed( 'users' )` (user.php L2039-L2094,
//! pluggable.php L121-L148, functions.php L7566-L7612 and L8429-L8450).

use speedyspec_php_serialize::PhpValue;
use speedyspec_php_serialize::semantics::{is_empty, to_php_int, to_php_string};
use speedyspec_wp_hooks_contracts::{HookName, HookValue};
use speedyspec_wp_meta_contracts::{MetaType, ObjectId};
use speedyspec_wp_object_cache_contracts::ObjectCacheError;
use speedyspec_wp_users_contracts::{UserError, UserId};

use crate::get_data_by::UserReadPorts;
use crate::php::{gettype, hook_error, hv, prop, sprintf_str};
use crate::user_data::UserDataMapper;

/// An object cache failure as the users API reports it.
pub(crate) fn cache_error(e: ObjectCacheError) -> UserError {
    UserError::Cache(e.to_string())
}

fn group(name: &str) -> HookValue {
    HookValue::Str(name.into())
}

fn key_of(value: Option<&PhpValue>) -> HookValue {
    hv(value.unwrap_or(&PhpValue::Null))
}

/// `update_user_caches( $user )` for a user's data object (a `WP_User`'s `data`, or a row): `wp_cache_add()` only,
/// so an entry already held is kept. `userslugs` is written even for an empty nicename; `useremail` only for a
/// non-empty email.
pub fn update_user_caches(data: &PhpValue, ports: &UserReadPorts) -> Result<(), UserError> {
    let id = key_of(prop(data, "ID"));
    let add = |key: HookValue, value: HookValue, name: &str| {
        ports
            .cache
            .add(&key, value, &group(name), 0)
            .map(|_| ())
            .map_err(cache_error)
    };
    add(id.clone(), hv(data), "users")?;
    add(key_of(prop(data, "user_login")), id.clone(), "userlogins")?;
    add(key_of(prop(data, "user_nicename")), id.clone(), "userslugs")?;
    if prop(data, "user_email").is_some_and(|e| !is_empty(e)) {
        add(key_of(prop(data, "user_email")), id, "useremail")?;
    }
    Ok(())
}

/// The keys `clean_user_cache()` deletes, as the caller read them through the `WP_User`'s magic properties.
#[derive(Debug, Clone, PartialEq)]
pub struct UserCacheKeys {
    /// `$user->ID`.
    pub id: PhpValue,
    /// `$user->user_login`.
    pub login: PhpValue,
    /// `$user->user_nicename`.
    pub nicename: PhpValue,
    /// `$user->user_email`.
    pub email: PhpValue,
}

/// `clean_user_cache( $user )` after the caller built the `WP_User` and checked it `exists()` (user.php L2083-L2094):
/// the four groups, `user_meta`, the `users` group's `last_changed`, then the `clean_user_cache` action with
/// `$user->ID` and `user`.
pub fn clean_user_cache(
    keys: &UserCacheKeys,
    user: &HookValue,
    ports: &UserReadPorts,
) -> Result<(), UserError> {
    let delete = |key: &PhpValue, name: &str| {
        ports
            .cache
            .delete(&hv(key), &group(name))
            .map(|_| ())
            .map_err(cache_error)
    };
    delete(&keys.id, "users")?;
    delete(&keys.login, "userlogins")?;
    delete(&keys.nicename, "userslugs")?;
    if !is_empty(&keys.email) {
        delete(&keys.email, "useremail")?;
    }
    delete(&keys.id, "user_meta")?;
    set_users_last_changed(ports)?;
    ports
        .hooks
        .do_action(
            &HookName::from("clean_user_cache"),
            vec![hv(&keys.id), user.clone()],
        )
        .map_err(hook_error)
}

/// `_validate_cache_id( $id )`: an int, or a string that is its own `(string) (int)`.
fn valid_cache_id(id: &PhpValue) -> bool {
    match id {
        PhpValue::Int(_) => true,
        PhpValue::Str(s) => to_php_int(id).to_string().as_bytes() == s.as_slice(),
        _ => false,
    }
}

/// `_get_non_cached_ids( $ids, $group )`: the valid ids, as ints and without duplicates, whose `group` entry is a
/// miss. Each invalid id raises `_doing_it_wrong( '_get_non_cached_ids', 'Object ID must be an integer, %s given.',
/// '6.3.0' )` with `gettype()`'s name. A value that isn't an array is `array_filter()`'s `TypeError`.
pub fn non_cached_ids(
    ids: &PhpValue,
    group_name: &str,
    ports: &UserReadPorts,
) -> Result<Vec<i64>, UserError> {
    let PhpValue::Array(items) = ids else {
        return Err(UserError::Type(format!(
            "array_filter(): Argument #1 ($array) must be of type array, {} given",
            match ids {
                PhpValue::Null => "null",
                PhpValue::Bool(_) => "bool",
                PhpValue::Int(_) => "int",
                PhpValue::Float(_) => "float",
                PhpValue::Str(_) => "string",
                _ => "object",
            }
        )));
    };
    let mut valid = Vec::new();
    for (_, id) in items {
        if valid_cache_id(id) {
            valid.push(to_php_int(id));
        } else {
            let message = sprintf_str(
                &ports
                    .translator
                    .translate("Object ID must be an integer, %s given.", None)?,
                &[gettype(id)],
            )?;
            ports
                .notices
                .doing_it_wrong("_get_non_cached_ids", &message, "6.3.0")?;
        }
    }
    let mut unique: Vec<i64> = Vec::new();
    for id in valid {
        if !unique.contains(&id) {
            unique.push(id);
        }
    }
    if unique.is_empty() {
        return Ok(Vec::new());
    }
    let keys: Vec<HookValue> = unique.iter().map(|id| HookValue::Int(*id)).collect();
    let found = ports
        .cache
        .get_multiple(&keys, &group(group_name), false)
        .map_err(cache_error)?;
    Ok(found
        .into_iter()
        .filter(|(_, value)| matches!(value, HookValue::Bool(false)))
        .map(|(key, _)| match key {
            speedyspec_wp_hooks_contracts::Key::Int(i) => i,
            speedyspec_wp_hooks_contracts::Key::Str(s) => {
                to_php_int(&PhpValue::Str(s.into_bytes()))
            }
        })
        .collect())
}

/// `cache_users( $user_ids )`: `update_meta_cache( 'user', $ids )` first, then the uncached users' rows through
/// [`UserRepository::find_many`](speedyspec_wp_users_contracts::UserRepository::find_many), each cached by
/// [`update_user_caches`].
///
/// `update_meta_cache()` reads the ids as WordPress does: an array through `intval`, anything else as a string with
/// every character but digits and commas removed, split on commas, each part through `intval`. Nothing is dropped,
/// so `null` and `''` are id `0`, which its statement names (a negative id is `0` too, as `ObjectId` holds none).
pub fn cache_users(ids: &PhpValue, ports: &UserReadPorts) -> Result<(), UserError> {
    let object = |id: i64| ObjectId(u64::try_from(id).unwrap_or(0));
    let objects: Vec<ObjectId> = match ids {
        PhpValue::Array(items) => items.iter().map(|(_, id)| object(to_php_int(id))).collect(),
        other => to_php_string(other)
            .split(|b| *b == b',')
            .map(|part| {
                let digits: Vec<u8> = part
                    .iter()
                    .filter(|b| b.is_ascii_digit())
                    .copied()
                    .collect();
                object(to_php_int(&PhpValue::Str(digits)))
            })
            .collect(),
    };
    let user = MetaType::new("user").expect("user is a meta type");
    ports
        .meta
        .update_cache(&user, &objects)
        .map_err(|e| UserError::Hook(e.to_string()))?;
    let clean = non_cached_ids(ids, "users", ports)?;
    if clean.is_empty() {
        return Ok(());
    }
    let ids: Vec<UserId> = clean.into_iter().map(UserId).collect();
    for user in ports.users.find_many(&ids)? {
        update_user_caches(&UserDataMapper::to_data(&user), ports)?;
    }
    Ok(())
}

/// `wp_cache_set_last_changed( 'users' )`: the microtime under `last_changed`, then the `wp_cache_set_last_changed`
/// action with the group, the time and the previous time (or `false`). Answers the time.
pub fn set_users_last_changed(ports: &UserReadPorts) -> Result<PhpValue, UserError> {
    let users = group("users");
    let key = HookValue::Str("last_changed".into());
    let previous = ports
        .cache
        .get(&key, &users, false)
        .map_err(cache_error)?
        .unwrap_or(HookValue::Bool(false));
    let time = PhpValue::Str(ports.clock.microtime()?);
    ports
        .cache
        .set(&key, hv(&time), &users, 0)
        .map_err(cache_error)?;
    ports
        .hooks
        .do_action(
            &HookName::from("wp_cache_set_last_changed"),
            vec![users, hv(&time), previous],
        )
        .map_err(hook_error)?;
    Ok(time)
}

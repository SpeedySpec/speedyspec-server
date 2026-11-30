//! The query cache (Gateway): `wp_cache_get_last_changed()` and `wp_cache_set_last_changed()` (functions.php
//! L8411-L8450, 7.2-RC2) and `wp_cache_get_salted()`, `wp_cache_set_salted()`, `wp_cache_get_multiple()` and
//! `wp_cache_add_multiple()` (cache-compat.php L214-L255, cache.php), over the object-cache contract.
//!
//! The contract speaks the hooks' `Key` and `Value`; a [`PhpValue`] crosses as speedyspec-php-serialize converts it
//! (an object, or an array with a key that is not UTF-8, as one opaque value that comes back whole), and a
//! [`PhpKey`] as the hooks' key (a string key that is not UTF-8 is phase 2's documented break, here a `TypeError`).
//! Reads pass `force = false` and writes `expire = 0`, the `wp_cache_*()` defaults. Only what `get_posts()` calls is
//! here: cache-compat.php's `wp_cache_get_multiple_salted()` and `wp_cache_set_multiple_salted()` are not ported.

use speedyspec_php_serialize::{PhpKey, PhpValue, from_hook_value, to_hook_value};
use speedyspec_wp_hooks_contracts::{Count, HookApi, HookName, HookValue, Key};
use speedyspec_wp_object_cache_contracts::ObjectCache;
use speedyspec_wp_query_contracts::{QueryClock, QueryError};

use super::ports::cache_error;
use crate::hooks::hook_error;
use crate::php::{identical, implode};
use crate::walk::NoObjectStrings;

/// A cached value as PHP holds it.
fn from_cache(value: &HookValue) -> Result<PhpValue, QueryError> {
    from_hook_value(value)
        .map_err(|_| QueryError::Type("the object cache holds a value that is not PHP's".into()))
}

/// A PHP array key as the hooks' key.
fn to_key(key: &PhpKey) -> Result<Key, QueryError> {
    match key {
        PhpKey::Int(i) => Ok(Key::Int(*i)),
        PhpKey::Str(s) => String::from_utf8(s.clone()).map(Key::Str).map_err(|_| {
            QueryError::Type(
                "a cache key that is not UTF-8 cannot be held by the hooks' key".into(),
            )
        }),
    }
}

/// A hooks' key as the PHP array key.
fn from_key(key: &Key) -> PhpKey {
    match key {
        Key::Int(i) => PhpKey::Int(*i),
        Key::Str(s) => PhpKey::Str(s.as_bytes().to_vec()),
    }
}

/// A string value.
fn text(bytes: &[u8]) -> PhpValue {
    PhpValue::Str(bytes.to_vec())
}

/// `$array[ $name ]` of a string key, where it is set (present and not null): `isset()`'s reading.
fn isset<'v>(items: &'v [(PhpKey, PhpValue)], name: &str) -> Option<&'v PhpValue> {
    items
        .iter()
        .find(|(k, _)| matches!(k, PhpKey::Str(s) if s.as_slice() == name.as_bytes()))
        .map(|(_, v)| v)
        .filter(|v| !matches!(v, PhpValue::Null))
}

/// The salted query cache over the object cache, firing `wp_cache_set_last_changed` through the hooks and reading
/// the time from the [`QueryClock`].
pub struct QueryCache<'a> {
    cache: &'a dyn ObjectCache,
    hooks: &'a dyn HookApi,
    microtime: &'a dyn QueryClock,
}

impl<'a> QueryCache<'a> {
    /// The cache over `cache`, `hooks` and `microtime`.
    pub fn new(
        cache: &'a dyn ObjectCache,
        hooks: &'a dyn HookApi,
        microtime: &'a dyn QueryClock,
    ) -> Self {
        QueryCache {
            cache,
            hooks,
            microtime,
        }
    }

    /// `wp_cache_get( $key, $group )`: the value, PHP's `false` on a miss.
    fn get(&self, key: &[u8], group: &str) -> Result<PhpValue, QueryError> {
        let found = self
            .cache
            .get(
                &to_hook_value(&text(key)),
                &to_hook_value(&text(group.as_bytes())),
                false,
            )
            .map_err(cache_error)?;
        match found {
            Some(value) => from_cache(&value),
            None => Ok(PhpValue::Bool(false)),
        }
    }

    /// `wp_cache_set( $key, $data, $group )`.
    fn set(&self, key: &[u8], data: &PhpValue, group: &str) -> Result<(), QueryError> {
        self.cache
            .set(
                &to_hook_value(&text(key)),
                to_hook_value(data),
                &to_hook_value(&text(group.as_bytes())),
                0,
            )
            .map(|_| ())
            .map_err(cache_error)
    }

    /// `wp_cache_get( $key, $group )`, for the callers outside the query cache: the value, PHP's `false` on a miss.
    pub(crate) fn read(&self, key: &[u8], group: &str) -> Result<PhpValue, QueryError> {
        self.get(key, group)
    }

    /// `wp_cache_set( $key, $data, $group, $expire )`.
    pub(crate) fn write(
        &self,
        key: &[u8],
        data: &PhpValue,
        group: &str,
        expire: i64,
    ) -> Result<(), QueryError> {
        self.cache
            .set(
                &to_hook_value(&text(key)),
                to_hook_value(data),
                &to_hook_value(&text(group.as_bytes())),
                expire,
            )
            .map(|_| ())
            .map_err(cache_error)
    }

    /// `wp_cache_add( $key, $data, $group, $expire )`: whether it stored the value (false where the key is held).
    pub(crate) fn add(
        &self,
        key: &[u8],
        data: &PhpValue,
        group: &str,
        expire: i64,
    ) -> Result<bool, QueryError> {
        self.cache
            .add(
                &to_hook_value(&text(key)),
                to_hook_value(data),
                &to_hook_value(&text(group.as_bytes())),
                expire,
            )
            .map_err(cache_error)
    }

    /// `wp_cache_delete( $key, $group )`.
    pub(crate) fn delete(&self, key: &[u8], group: &str) -> Result<bool, QueryError> {
        self.cache
            .delete(
                &to_hook_value(&text(key)),
                &to_hook_value(&text(group.as_bytes())),
            )
            .map_err(cache_error)
    }

    /// `wp_cache_get_last_changed( $group )`: the group's `last_changed` where it is truthy, else
    /// [`set_last_changed`](Self::set_last_changed)'s new time.
    pub fn get_last_changed(&self, group: &str) -> Result<PhpValue, QueryError> {
        let last_changed = self.get(b"last_changed", group)?;
        if crate::php::truthy(&last_changed) {
            return Ok(last_changed);
        }
        self.set_last_changed(group)
    }

    /// `wp_cache_set_last_changed( $group )`: the previous `last_changed` read, `microtime()` stored, then the
    /// `wp_cache_set_last_changed` action with `( $group, $time, $previous_time )` (skipped when nothing is hooked,
    /// `all` included); answers the time.
    pub fn set_last_changed(&self, group: &str) -> Result<PhpValue, QueryError> {
        let previous = self.get(b"last_changed", group)?;
        let time = text(&self.microtime.microtime());
        self.set(b"last_changed", &time, group)?;
        let hook = HookName::from("wp_cache_set_last_changed");
        if !self
            .hooks
            .skip_if_empty(&hook, Count::Actions)
            .map_err(hook_error)?
        {
            self.hooks
                .do_action(
                    &hook,
                    vec![
                        to_hook_value(&text(group.as_bytes())),
                        to_hook_value(&time),
                        to_hook_value(&previous),
                    ],
                )
                .map_err(hook_error)?;
        }
        Ok(time)
    }

    /// `is_array( $salt ) ? implode( ':', $salt ) : $salt`.
    fn salt_of(salt: &PhpValue) -> Result<PhpValue, QueryError> {
        match salt {
            PhpValue::Array(_) => Ok(PhpValue::Str(implode(&NoObjectStrings, b":", salt)?)),
            other => Ok(other.clone()),
        }
    }

    /// `wp_cache_get_salted( $key, $group, $salt )`: the entry's `data` where it is an array whose `salt` and `data`
    /// are set and whose `salt` is identical to the salt (an array salt imploded with `:`); `None` (PHP's `false`)
    /// otherwise.
    pub fn get_salted(
        &self,
        key: &[u8],
        group: &str,
        salt: &PhpValue,
    ) -> Result<Option<PhpValue>, QueryError> {
        let salt = Self::salt_of(salt)?;
        let PhpValue::Array(entry) = self.get(key, group)? else {
            return Ok(None);
        };
        let (Some(stored), Some(data)) = (isset(&entry, "salt"), isset(&entry, "data")) else {
            return Ok(None);
        };
        if !identical(&salt, stored) {
            return Ok(None);
        }
        Ok(Some(data.clone()))
    }

    /// `wp_cache_set_salted( $key, $data, $group, $salt )`: `array( 'data' => $data, 'salt' => $salt )` stored, an
    /// array salt imploded with `:`.
    pub fn set_salted(
        &self,
        key: &[u8],
        data: PhpValue,
        group: &str,
        salt: &PhpValue,
    ) -> Result<(), QueryError> {
        let salt = Self::salt_of(salt)?;
        let entry = PhpValue::Array(vec![
            (PhpKey::Str(b"data".to_vec()), data),
            (PhpKey::Str(b"salt".to_vec()), salt),
        ]);
        self.set(key, &entry, group)
    }

    /// `wp_cache_get_multiple( $keys, $group )`: each key with its value, PHP's `false` for a miss.
    pub fn get_multiple(
        &self,
        keys: &[PhpValue],
        group: &str,
    ) -> Result<Vec<(PhpKey, PhpValue)>, QueryError> {
        let keys: Vec<HookValue> = keys.iter().map(to_hook_value).collect();
        self.cache
            .get_multiple(&keys, &to_hook_value(&text(group.as_bytes())), false)
            .map_err(cache_error)?
            .iter()
            .map(|(k, v)| Ok((from_key(k), from_cache(v)?)))
            .collect()
    }

    /// `wp_cache_add_multiple( $data, $group )`.
    pub fn add_multiple(
        &self,
        data: Vec<(PhpKey, PhpValue)>,
        group: &str,
    ) -> Result<(), QueryError> {
        let data = data
            .into_iter()
            .map(|(k, v)| Ok((to_key(&k)?, to_hook_value(&v))))
            .collect::<Result<Vec<(Key, HookValue)>, QueryError>>()?;
        self.cache
            .add_multiple(data, &to_hook_value(&text(group.as_bytes())), 0)
            .map(|_| ())
            .map_err(cache_error)
    }
}

//! `WP_User::get_data_by()` (class-wp-user.php L205-L274) and the Rust read surface over it.

use speedyspec_php_serialize::PhpValue;
use speedyspec_php_serialize::semantics::{is_empty, to_php_int};
use speedyspec_wp_db_contracts::Wpdb;
use speedyspec_wp_hooks_contracts::{HookApi, HookValue};
use speedyspec_wp_meta_contracts::Metadata;
use speedyspec_wp_object_cache_contracts::ObjectCache;
use speedyspec_wp_users_contracts::{
    CacheCleaners, Formatting, Microtime, Notices, Sites, Translator, User, UserError, UserField,
    UserRepository, Users,
};

use crate::caches::{cache_error, update_user_caches};
use crate::php::{hv, is_numeric, pv, trim};
use crate::user_data::UserDataMapper;

/// Everything reading users reaches, for one call.
pub struct UserReadPorts<'a> {
    /// The Hook API: `sanitize_user_field()`'s filters, `clean_user_cache`, `wp_cache_set_last_changed`.
    pub hooks: &'a dyn HookApi,
    /// `wp_cache_*`.
    pub cache: &'a dyn ObjectCache,
    /// The metadata API, with meta type `user`.
    pub meta: &'a dyn Metadata,
    /// `wp_users`.
    pub users: &'a dyn UserRepository,
    /// `sanitize_user()` and the escapers.
    pub formatting: &'a dyn Formatting,
    /// `_doing_it_wrong()` and the deprecation notices.
    pub notices: &'a dyn Notices,
    /// `__()`.
    pub translator: &'a dyn Translator,
    /// `microtime()`.
    pub clock: &'a dyn Microtime,
    /// The site and network.
    pub sites: &'a dyn Sites,
}

/// What `remove_user_from_blog()`'s author reassignment reaches beyond reading.
pub struct UserWritePorts<'a> {
    /// `$wpdb`.
    pub wpdb: &'a dyn Wpdb,
    /// `clean_post_cache()` and `clean_bookmark_cache()`.
    pub cleaners: &'a dyn CacheCleaners,
}

/// The field `switch ( $field )` matches, by PHP's loose `==`: a string matches its own name, `true` matches the
/// first case. `'id'` is checked strictly first, so `'ID'` (the alias) and `'id'` arrive here as `id`.
fn field_case(field: &PhpValue) -> Option<UserField> {
    match field {
        PhpValue::Str(s) => match s.as_slice() {
            b"id" => Some(UserField::Id),
            b"slug" => Some(UserField::Slug),
            b"email" => Some(UserField::Email),
            b"login" => Some(UserField::Login),
            _ => None,
        },
        PhpValue::Bool(true) => Some(UserField::Id),
        _ => None,
    }
}

fn group(name: &str) -> HookValue {
    HookValue::Str(name.into())
}

/// `WP_User::get_data_by( $field, $value )`: the cached entry or the row, as the cache holds it (a `stdClass`), or
/// `None` where WordPress returns `false`. These are WordPress's steps in order: `'ID'` is `'id'`; an id must be
/// `is_numeric()`, is cast with `(int)` and is refused below 1; any other value is `trim()`med; a falsy value is
/// refused; only the login passes through `sanitize_user()`; the field's cache group maps the value to an id, then
/// `users` gives the entry; a miss reads the row and caches it with `update_user_caches()`.
///
/// A value `trim()` refuses (an array, an object) is [`UserError::Type`] with PHP's message.
pub fn get_data_by(
    field: &PhpValue,
    value: &PhpValue,
    ports: &UserReadPorts,
) -> Result<Option<HookValue>, UserError> {
    let id_alias = matches!(field, PhpValue::Str(s) if s == b"ID");
    let is_id = id_alias || matches!(field, PhpValue::Str(s) if s == b"id");
    let value = if is_id {
        if !is_numeric(value) {
            return Ok(None);
        }
        let id = to_php_int(value);
        if id < 1 {
            return Ok(None);
        }
        PhpValue::Int(id)
    } else {
        PhpValue::Str(trim(value)?)
    };
    if is_empty(&value) {
        return Ok(None);
    }
    let case = if is_id {
        Some(UserField::Id)
    } else {
        field_case(field)
    };
    let Some(case) = case else {
        return Ok(None);
    };
    let (value, user_id) = match case {
        UserField::Id => (value.clone(), Some(hv(&value))),
        UserField::Login => {
            let sanitized = ports.formatting.sanitize_user(&value, false)?;
            let id = cached(ports, &sanitized, "userlogins")?;
            (sanitized, id)
        }
        other => {
            let id = cached(ports, &value, other.cache_group().unwrap_or_default())?;
            (value, id)
        }
    };
    if let Some(user_id) = user_id {
        let entry = ports
            .cache
            .get(&user_id, &group("users"), false)
            .map_err(cache_error)?;
        if let Some(entry) = entry
            && pv(&entry).is_none_or(|v| !is_empty(&v))
        {
            return Ok(Some(entry));
        }
    }
    let bytes = speedyspec_php_serialize::semantics::to_php_string(&value);
    let Some(user) = ports.users.find_by(case, &bytes)? else {
        return Ok(None);
    };
    let data = UserDataMapper::to_data(&user);
    update_user_caches(&data, ports)?;
    Ok(Some(hv(&data)))
}

/// `wp_cache_get( $value, $group )`, `None` for a miss (`false`).
fn cached(
    ports: &UserReadPorts,
    key: &PhpValue,
    group_name: &str,
) -> Result<Option<HookValue>, UserError> {
    let found = ports
        .cache
        .get(&hv(key), &group(group_name), false)
        .map_err(cache_error)?;
    Ok(found.filter(|v| !matches!(v, HookValue::Bool(false))))
}

/// The Rust read surface over [`get_data_by`].
pub struct NativeUsers<'a> {
    ports: UserReadPorts<'a>,
}

impl<'a> NativeUsers<'a> {
    /// The surface over `ports`.
    pub fn new(ports: UserReadPorts<'a>) -> Self {
        Self { ports }
    }
}

impl Users for NativeUsers<'_> {
    fn data_by(&self, field: &PhpValue, value: &PhpValue) -> Result<Option<PhpValue>, UserError> {
        get_data_by(field, value, &self.ports).map(|found| found.as_ref().and_then(pv))
    }

    fn user_by(&self, field: UserField, value: &[u8]) -> Result<Option<User>, UserError> {
        let name: &[u8] = match field {
            UserField::Id => b"id",
            UserField::Slug => b"slug",
            UserField::Email => b"email",
            UserField::Login => b"login",
        };
        Ok(self
            .data_by(
                &PhpValue::Str(name.to_vec()),
                &PhpValue::Str(value.to_vec()),
            )?
            .as_ref()
            .and_then(UserDataMapper::from_data))
    }
}

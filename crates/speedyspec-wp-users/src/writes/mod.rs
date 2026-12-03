//! Writing users, WordPress 7.2-RC2's user.php L2109-L3058, pluggable.php's `wp_set_password()` (L3114-L3146), as
//! Composed Methods in RC2's order over the write ports and a [`UserWriteSteps`] Template Method the PHP side fills
//! (the `WP_User` objects RC2 builds, its methods dispatched through PHP so a subclass runs).

mod delete;
mod exists;
mod insert;
mod password;
mod preferences;
mod profile_email;
mod register;
mod slash;
mod steps;
mod update;

use speedyspec_php_serialize::{PhpKey, PhpValue};
use speedyspec_wp_db_contracts::Wpdb;
use speedyspec_wp_hooks_contracts::{HookName, HookValue};
use speedyspec_wp_options_contracts::Options;
use speedyspec_wp_users_contracts::{
    AdminNotices, AuthCookieRefresh, CacheCleaners, Constants, CurrentUser, ErrorObjects, Links,
    Locales, Mailer, MetaRegistration, NewUserNotification, Passwords, RequestValues, Urls,
    UserByField, UserById, UserError, UserPosts, UserWriteError,
};

pub use delete::{delete_user, editable_roles};
pub use exists::{email_exists, username_exists, validate_username};
pub use insert::insert_user;
pub use password::{create_user, set_password};
pub use preferences::register_persisted_preferences_meta;
pub use profile_email::{new_user_email_admin_notice, send_confirmation_on_profile_email};
pub use register::{register_new_user, send_new_user_notifications};
pub use slash::{
    add_magic_quotes, addslashes, mb_len, mb_prefix, stripslashes, wp_slash, wp_unslash,
};
pub use steps::UserWriteSteps;
pub use update::{additional_user_keys, update_user};

use crate::UserReadPorts;
use crate::php::{hook_error, hv, pv};
use crate::user_query::UserQueryRoles;

/// What the writes reach: phase 2's read ports, and the ports to code the users port doesn't own.
pub struct UserWritingPorts<'a> {
    /// The read ports: hooks, cache, meta, the repository, formatting, notices, translator, clock and sites.
    pub read: UserReadPorts<'a>,
    /// `get_option()`.
    pub options: &'a dyn Options,
    /// `$wpdb`, for `wp_delete_user()`'s posts, links and usermeta statements.
    pub wpdb: &'a dyn Wpdb,
    /// `defined( 'WP_IMPORTING' )`.
    pub constants: &'a dyn Constants,
    /// `get_user_by()`.
    pub by_field: &'a dyn UserByField,
    /// `get_userdata()`.
    pub by_id: &'a dyn UserById,
    /// `wp_hash_password()`, `wp_generate_password()`, `wp_rand()`.
    pub passwords: &'a dyn Passwords,
    /// `wp_mail()`.
    pub mailer: &'a dyn Mailer,
    /// `wp_delete_link()`.
    pub links: &'a dyn Links,
    /// `get_post_types()`, `wp_delete_post()`.
    pub user_posts: &'a dyn UserPosts,
    /// `clean_post_cache()`, `clean_bookmark_cache()`.
    pub cleaners: &'a dyn CacheCleaners,
    /// The locale switching.
    pub locales: &'a dyn Locales,
    /// `home_url()` and the other URLs.
    pub urls: &'a dyn Urls,
    /// `WP_Error` objects.
    pub errors: &'a dyn ErrorObjects,
    /// `$_POST`, `$_COOKIE` and globals.
    pub request: &'a dyn RequestValues,
    /// `wp_admin_notice()`.
    pub admin_notices: &'a dyn AdminNotices,
    /// `register_meta()`.
    pub registration: &'a dyn MetaRegistration,
    /// The auth cookie refresh.
    pub cookies: &'a dyn AuthCookieRefresh,
    /// `wp_new_user_notification()`.
    pub notifier: &'a dyn NewUserNotification,
    /// `wp_get_current_user()`.
    pub current: &'a dyn CurrentUser,
    /// `wp_roles()->roles`.
    pub roles: &'a dyn UserQueryRoles,
}

/// An array's entry by name.
pub(crate) fn field<'v>(data: &'v PhpValue, name: &str) -> Option<&'v PhpValue> {
    match data {
        PhpValue::Array(items) => speedyspec_php_serialize::semantics::get(items, name),
        _ => None,
    }
}

/// `empty( $data[ $name ] )`.
pub(crate) fn empty_field(data: &PhpValue, name: &str) -> bool {
    field(data, name).is_none_or(speedyspec_php_serialize::semantics::is_empty)
}

/// `isset( $data[ $name ] )`: present and not `null`.
pub(crate) fn isset_field(data: &PhpValue, name: &str) -> bool {
    field(data, name).is_some_and(|v| !matches!(v, PhpValue::Null))
}

/// A string key.
pub(crate) fn key(name: &str) -> PhpKey {
    PhpKey::Str(name.as_bytes().to_vec())
}

/// A string value.
pub(crate) fn text(bytes: &[u8]) -> PhpValue {
    PhpValue::Str(bytes.to_vec())
}

/// `apply_filters( $hook, $value, ...$args )`.
pub(crate) fn filter(
    ports: &UserReadPorts,
    hook: &str,
    value: HookValue,
    args: Vec<HookValue>,
) -> Result<HookValue, UserError> {
    ports
        .hooks
        .apply_filters(&HookName::from(hook), value, args)
        .map_err(hook_error)
}

/// `apply_filters()` of a PHP value, the answer read back as one (`null` when it has no serialized form).
pub(crate) fn filter_value(
    ports: &UserReadPorts,
    hook: &str,
    value: &PhpValue,
    args: Vec<HookValue>,
) -> Result<PhpValue, UserError> {
    Ok(pv(&filter(ports, hook, hv(value), args)?).unwrap_or(PhpValue::Null))
}

/// `do_action( $hook, ...$args )`.
pub(crate) fn action(
    ports: &UserReadPorts,
    hook: &str,
    args: Vec<HookValue>,
) -> Result<(), UserError> {
    ports
        .hooks
        .do_action(&HookName::from(hook), args)
        .map_err(hook_error)
}

/// A `WP_Error` value with the message translated.
pub(crate) fn wp_error(
    ports: &UserReadPorts,
    code: &str,
    message: &str,
) -> Result<UserWriteError, UserError> {
    Ok(UserWriteError {
        code: code.to_string(),
        message: ports.translator.translate(message, None)?,
        data: PhpValue::Null,
    })
}

/// `get_option( $name )` as a PHP value.
pub(crate) fn option(ports: &UserWritingPorts, name: &str) -> Result<PhpValue, UserError> {
    let value = ports
        .options
        .get_option(name, None)
        .map_err(|e| UserError::Hook(e.to_string()))?;
    Ok(pv(&value).unwrap_or(PhpValue::Null))
}

/// `time()`, read from the clock's `microtime()`.
pub(crate) fn now(ports: &UserReadPorts) -> Result<i64, UserError> {
    let micro = ports.clock.microtime()?;
    Ok(String::from_utf8_lossy(&micro)
        .split(' ')
        .nth(1)
        .and_then(|s| s.parse().ok())
        .unwrap_or(0))
}

/// `gmdate( 'Y-m-d H:i:s', $time )`.
pub(crate) fn gmdate(time: i64) -> String {
    let days = time.div_euclid(86_400);
    let secs = time.rem_euclid(86_400);
    // Howard Hinnant's civil_from_days.
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!(
        "{year:04}-{month:02}-{day:02} {:02}:{:02}:{:02}",
        secs / 3600,
        secs % 3600 / 60,
        secs % 60
    )
}

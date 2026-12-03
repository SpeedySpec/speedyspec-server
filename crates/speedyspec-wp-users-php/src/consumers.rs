//! The native adapters behind the consumers' users ports (Adapter), bound at the consumers' keys by `UsersArea`:
//! posts' `Users` ([`NativePostUsers`] at [`POST_USERS`]), query's `Users` ([`NativeQueryUsers`] at the query
//! contracts' `USERS`) and the operation contracts' `Identity` ([`NativeIdentity`] at `IDENTITY`), and
//! [`IdentityProxy`], which the runtime hands the operation, REST, abilities and admin areas (Proxy).
//!
//! Each adapter holds nothing but resolves the users ports from the area on every call (`CURRENT_USER`,
//! `CAPABILITIES`, `USER_BY_FIELD`, `USER_BY_ID`), so a PHP binding at any of them is seen.
//!
//! Values cross between php crates as Rust values only. Each php crate keeps its own table of live PHP objects and
//! its own parked exception, so:
//! - an exception a callback throws reaches posts as the same object (the `HookError`'s payload), and query as its
//!   class and message (`QueryError::Thrown`), which query throws anew; `NativeIdentity` denies and logs. The parked
//!   exception is taken before the adapter returns, so nothing is left for the next native;
//! - a user object reaches query by value (`copied`), and query's codec builds it again with `unserialize()`;
//! - another crate's live marker can't be resolved here: a check given one denies and logs, failing closed.

use std::rc::{Rc, Weak};

use speedyspec_container::Container;
use speedyspec_operation_contracts::{Identity, Value as Neutral};
use speedyspec_php_ext::{Key, Value};
use speedyspec_php_serialize::PhpValue;
use speedyspec_wp_hooks_contracts::HookError;
use speedyspec_wp_posts_contracts::{PostError, Users as PostUsers};
use speedyspec_wp_query_contracts::{QueryError, Users as QueryUsers};
use speedyspec_wp_users_contracts::{IDENTITY, UserError};

use crate::adapters::{describe, php_value, restore_parked, take_parked};
use crate::codec::{copied, string};
use crate::user_native::unavailable;

/// posts-php's key for its `Users` port (`speedyspec_wp_posts_php::USERS`): the posts contracts don't name it, so it is
/// copied here, and `tests/keys.rs` checks it against posts-php's.
pub const POST_USERS: &str = "SpeedySpec\\WpPosts\\Users";

/// The start of the users crate's own live marker; any other `\0SpeedySpec\…` marker is another crate's.
const OWN_MARKER: &[u8] = b"\0SpeedySpec\\WpUsers\\Live:";

/// Whether `value` holds another php crate's live marker anywhere, which this crate can't resolve.
fn foreign(value: &PhpValue) -> bool {
    match value {
        PhpValue::Custom { class, data } => {
            class.starts_with("\0SpeedySpec\\")
                || (data.starts_with(b"\0SpeedySpec\\") && !data.starts_with(OWN_MARKER))
        }
        PhpValue::Object { class, properties } => {
            class.starts_with("\0SpeedySpec\\") || properties.iter().any(|(_, v)| foreign(v))
        }
        PhpValue::Array(items) => items.iter().any(|(_, v)| foreign(v)),
        _ => false,
    }
}

/// Logs a check that met another crate's live marker; the check denies.
fn refuse_foreign(port: &str) -> bool {
    eprintln!(
        "speedyspec_wordpress: the {port} capability check was given another area's live value, which it can't read; it denies"
    );
    false
}

fn area() -> Result<Rc<crate::Shared>, UserError> {
    crate::shared().map_err(|_| unavailable())
}

/// A consumer's call into the area: run as a native function's body (so the users ports leave a callback's exception
/// parked rather than turning it into text), then the exception taken with the error, and an outer native call's
/// parked exception put back. Nothing stays parked for the next native.
fn consumer_entry<T>(
    body: impl FnOnce() -> Result<T, UserError>,
) -> Result<T, (UserError, Option<Value>)> {
    let outer = take_parked();
    let result = crate::native::as_native(body);
    let parked = take_parked();
    if let Some(outer) = outer {
        restore_parked(outer);
    }
    match (result, parked) {
        (Ok(value), None) => Ok(value),
        (Ok(_), Some(exception)) => {
            let (class, message) = describe(&exception);
            Err((UserError::Thrown { class, message }, Some(exception)))
        }
        (Err(error), exception) => Err((error, exception)),
    }
}

/// The arguments as PHP values, through this crate's codec.
fn php_args(args: &[PhpValue]) -> Result<Vec<Value>, UserError> {
    args.iter().map(php_value).collect()
}

// ----- posts.

/// posts' `Users` over the current user: the use cases' `is_user_logged_in()`, `get_current_user_id()` and
/// `current_user_can()`. A failure carries users' parked exception as the hook error's payload, so posts rethrows
/// the very object.
pub struct NativePostUsers;

fn post_error((error, exception): (UserError, Option<Value>)) -> PostError {
    let payload = exception.map(|exception| Rc::new(exception) as Rc<dyn std::any::Any>);
    PostError::Hook(HookError {
        message: error.to_string(),
        payload,
    })
}

impl PostUsers for NativePostUsers {
    fn is_user_logged_in(&self) -> Result<bool, PostError> {
        consumer_entry(|| area()?.current.logged_in()).map_err(post_error)
    }

    fn get_current_user_id(&self) -> Result<u64, PostError> {
        consumer_entry(|| area()?.current.id())
            .map(|id| u64::try_from(id).unwrap_or(0))
            .map_err(post_error)
    }

    fn current_user_can(
        &self,
        capability: &PhpValue,
        args: &[PhpValue],
    ) -> Result<bool, PostError> {
        if foreign(capability) || args.iter().any(foreign) {
            return Ok(refuse_foreign("posts"));
        }
        consumer_entry(|| area()?.current.can(capability, &php_args(args)?)).map_err(post_error)
    }
}

// ----- query.

/// query's `Users` over the current user and the user lookups. A failure is the parked exception's class and message
/// (`QueryError::Type` for a `TypeError`), which query's native throws anew; a user crosses by value.
pub struct NativeQueryUsers;

fn query_error((error, exception): (UserError, Option<Value>)) -> QueryError {
    if let Some(exception) = exception {
        let (class, message) = describe(&exception);
        if class == "TypeError" {
            return QueryError::Type(message);
        }
        return QueryError::Thrown { class, message };
    }
    match error {
        UserError::Type(message) => QueryError::Type(message),
        UserError::Thrown { class, message } => QueryError::Thrown { class, message },
        other => QueryError::Thrown {
            class: "Error".into(),
            message: other.to_string(),
        },
    }
}

/// A user the lookups answered, by value: `false` stays `false`.
fn by_value(found: &Value) -> Result<PhpValue, UserError> {
    copied(found).map_err(crate::user_adapters::native_error)
}

impl QueryUsers for NativeQueryUsers {
    fn is_user_logged_in(&self) -> Result<bool, QueryError> {
        consumer_entry(|| area()?.current.logged_in()).map_err(query_error)
    }

    fn get_current_user_id(&self) -> Result<u64, QueryError> {
        consumer_entry(|| area()?.current.id())
            .map(|id| u64::try_from(id).unwrap_or(0))
            .map_err(query_error)
    }

    fn current_user_can(
        &self,
        capability: &PhpValue,
        args: &[PhpValue],
    ) -> Result<bool, QueryError> {
        if foreign(capability) || args.iter().any(foreign) {
            return Ok(refuse_foreign("query"));
        }
        consumer_entry(|| area()?.current.can(capability, &php_args(args)?)).map_err(query_error)
    }

    fn get_user_by(&self, field: &[u8], value: &PhpValue) -> Result<PhpValue, QueryError> {
        consumer_entry(|| {
            let found = area()?
                .by_field
                .get_user_by(&string(field), &php_value(value)?)?;
            by_value(&found)
        })
        .map_err(query_error)
    }

    fn get_userdata(&self, user_id: &PhpValue) -> Result<PhpValue, QueryError> {
        consumer_entry(|| {
            let found = area()?.by_id.get_userdata(&php_value(user_id)?)?;
            by_value(&found)
        })
        .map_err(query_error)
    }
}

// ----- operation.

/// The operation contracts' `Identity` over `user_can()`: anonymous is user 0, as `PhpIdentity` gives it, and any
/// failure denies and logs.
pub struct NativeIdentity;

/// A neutral value as PHP holds it, as operation-php's `convert::to_php` maps it: dates as `%Y-%m-%dT%H:%M:%S`.
pub(crate) fn neutral_php(value: &Neutral) -> Value {
    match value {
        Neutral::Null => Value::Null,
        Neutral::Bool(b) => Value::Bool(*b),
        Neutral::Int(i) => Value::Int(*i),
        Neutral::Float(f) => Value::Float(*f),
        Neutral::String(s) => Value::Str(s.clone()),
        Neutral::Binary(bytes) => Value::Bytes(bytes.clone()),
        Neutral::DateTime(dt) => Value::Str(dt.format("%Y-%m-%dT%H:%M:%S").to_string()),
        Neutral::List(items) => Value::Array(
            items
                .iter()
                .enumerate()
                .map(|(i, v)| (Key::Int(i as i64), neutral_php(v)))
                .collect(),
        ),
        Neutral::Map(map) => Value::Array(
            map.iter()
                .map(|(k, v)| (Key::Str(k.clone()), neutral_php(v)))
                .collect(),
        ),
    }
}

impl Identity for NativeIdentity {
    fn can(&self, user: Option<u64>, capability: &str, args: &[Neutral]) -> bool {
        let user = Value::Int(user.map_or(0, |u| i64::try_from(u).unwrap_or(0)));
        let args: Vec<Value> = args.iter().map(neutral_php).collect();
        let answer = consumer_entry(|| {
            area()?.capabilities.user_can(
                &user,
                &PhpValue::Str(capability.as_bytes().to_vec()),
                &args,
            )
        });
        match answer {
            Ok(can) => can,
            Err((err, _)) => {
                eprintln!("speedyspec_wordpress: the capability check user_can() failed: {err}");
                false
            }
        }
    }
}

/// The `Identity` every transport area is handed (Proxy): the one bound at `IDENTITY`, resolved on every call, so
/// a PHP binding in a request is seen, or `fallback` (the runtime's `PhpIdentity`) when nothing is bound or the
/// container is gone.
pub struct IdentityProxy {
    container: Weak<Container>,
    fallback: Rc<dyn Identity>,
}

impl IdentityProxy {
    /// The proxy over `container`'s `IDENTITY` binding, with `fallback` for when there is none.
    pub fn new(container: &Rc<Container>, fallback: Rc<dyn Identity>) -> IdentityProxy {
        IdentityProxy {
            container: Rc::downgrade(container),
            fallback,
        }
    }
}

impl Identity for IdentityProxy {
    fn can(&self, user: Option<u64>, capability: &str, args: &[Neutral]) -> bool {
        let bound = self
            .container
            .upgrade()
            .and_then(|c| c.make_port::<dyn Identity>(IDENTITY).ok());
        match bound {
            Some(identity) => identity.can(user, capability, args),
            None => self.fallback.can(user, capability, args),
        }
    }
}

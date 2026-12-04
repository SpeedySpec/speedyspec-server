//! The current user's natives (`SpeedySpec\WpUsers\Native\…`), which `current.php` calls: pluggable.php's
//! `wp_set_current_user()`, `wp_get_current_user()` and `is_user_logged_in()`, user.php's `_wp_get_current_user()`,
//! `get_current_user_id()` and `setup_userdata()`, and capabilities.php's `current_user_can()` and
//! `current_user_can_for_site()` (WordPress 7.2-RC2), in WordPress's step order.
//!
//! The rules are the Rust ones (`speedyspec-wp-users`'s `current`). These functions do what the rules leave to them:
//! read and write the global `$current_user` and the seven `setup_userdata()` globals live (PHP's globals are
//! authoritative; no user is cached in Rust), read the user's properties and call its methods through PHP (so a
//! subclass and its magic `__get` run), and run `determine_current_user` and `set_current_user` through the Hook API.
//!
//! Where WordPress calls a pluggable function, the native calls its port ([`CurrentUserSetter`],
//! [`CurrentUserGetter`], [`LoggedInCheck`] and `UserById`), so a PHP binding at the key is seen; the other functions
//! (`_wp_get_current_user()`, `setup_userdata()`, `get_current_user_id()`, `current_user_can()` and `user_can()`) are
//! called directly, as WordPress calls them.
//!
//! [`CurrentUserSetter`]: speedyspec_wp_users_contracts::CurrentUserSetter
//! [`CurrentUserGetter`]: speedyspec_wp_users_contracts::CurrentUserGetter
//! [`LoggedInCheck`]: speedyspec_wp_users_contracts::LoggedInCheck

use speedyspec_php_ext::Value;
use speedyspec_php_serialize::semantics::is_empty;
use speedyspec_wp_hooks_contracts::{HookApi, HookName, HookValue};
use speedyspec_wp_users::{
    CurrentUserShape, CurrentUserStep, UserdataFacts, current_user_step, keeps_current_user,
    userdata_globals,
};
use speedyspec_wp_users_contracts::UserError;

use crate::adapters::{call_helper, php_value, rust_value, truthy};
use crate::native::{Native, R, a, port_error};
use crate::user_adapters::native_error;
use crate::user_native::{int_of, unavailable};

fn word(text: &str) -> Value {
    Value::Str(text.into())
}

fn hook(name: &str) -> HookName {
    HookName::from(HookValue::Str(name.into()))
}

fn shared() -> Result<std::rc::Rc<crate::Shared>, UserError> {
    crate::shared().map_err(|_| unavailable())
}

/// `$GLOBALS[ $name ]`, or `None` when it is unset.
fn global(name: &str) -> Result<Option<Value>, UserError> {
    match call_helper("global_value", &[word(name)])? {
        Value::Array(mut items) if items.len() == 1 => Ok(Some(items.remove(0).1)),
        _ => Ok(None),
    }
}

/// `$GLOBALS[ $name ] = $value`.
fn set_global(name: &str, value: Value) -> Result<(), UserError> {
    call_helper("set_global", &[word(name), value]).map(|_| ())
}

/// The global `$current_user` as `wp_set_current_user()` and `_wp_get_current_user()` return it: their local
/// `$current_user`, a reference to the global. A listener's `unset( $GLOBALS['current_user'] )` breaks the reference
/// and leaves the local holding `local`, the user just set; an assignment, `null` included, reaches it.
fn current_global_or(local: Value) -> Result<Value, UserError> {
    Ok(global("current_user")?.unwrap_or(local))
}

/// `$object->$name`, from outside the object (a magic property reaches `__get`, and a value that isn't an object
/// raises PHP's warning and reads `null`).
fn prop(object: &Value, name: &str) -> Result<Value, UserError> {
    call_helper("prop", &[object.clone(), word(name)])
}

fn is_wp_user(value: &Value) -> Result<bool, UserError> {
    if speedyspec_php::object_id(value).is_none() {
        return Ok(false);
    }
    Ok(truthy(&call_helper(
        "is_wp_user",
        std::slice::from_ref(value),
    )?))
}

/// How `_wp_get_current_user()` tells the global apart (user.php L3839-L3856).
fn shape(current: Option<&Value>) -> Result<CurrentUserShape, UserError> {
    let Some(value) = current else {
        return Ok(CurrentUserShape::Empty);
    };
    if speedyspec_php::object_id(value).is_some() {
        if is_wp_user(value)? {
            return Ok(CurrentUserShape::WpUser);
        }
        let with_id = call_helper("isset_prop", &[value.clone(), word("ID")])?;
        return Ok(if truthy(&with_id) {
            CurrentUserShape::ObjectWithId
        } else {
            CurrentUserShape::Junk
        });
    }
    Ok(if is_empty(&rust_value(value)?) {
        CurrentUserShape::Empty
    } else {
        CurrentUserShape::Junk
    })
}

// ----- The defaults the ports and the natives share.

/// `wp_set_current_user( $id, $name )` (pluggable.php L27-L51).
pub(crate) fn set_default(id: &Value, name: &Value) -> Result<Value, UserError> {
    let shared = shared()?;
    if let Some(current) = global("current_user")?
        && is_wp_user(&current)?
        && keeps_current_user(&rust_value(&prop(&current, "ID")?)?, &rust_value(id)?)
    {
        return Ok(current);
    }
    let user = call_helper("make_user", &[id.clone(), name.clone()])?;
    set_global("current_user", user.clone())?;
    setup_default(&prop(&user, "ID")?)?;
    let hooks: &dyn HookApi = &shared.hooks;
    hooks
        .do_action(&hook("set_current_user"), Vec::new())
        .map_err(|e| UserError::Hook(e.to_string()))?;
    current_global_or(user)
}

/// `_wp_get_current_user()` (user.php L3836-L3885), the default `wp_get_current_user()`.
pub(crate) fn get_default() -> Result<Value, UserError> {
    let shared = shared()?;
    let current = global("current_user")?;
    let shape = shape(current.as_ref())?;
    let xmlrpc = shape == CurrentUserShape::Empty && shared.constants.is_true("XMLRPC_REQUEST")?;
    let nobody = || Value::Int(0);
    let unnamed = Value::Str(String::new());
    let set = match current_user_step(shape, xmlrpc) {
        CurrentUserStep::Keep => return Ok(current.unwrap_or(Value::Null)),
        CurrentUserStep::Upgrade => {
            let id = prop(current.as_ref().unwrap_or(&Value::Null), "ID")?;
            set_global("current_user", Value::Null)?;
            shared.setter.wp_set_current_user(&id, &unnamed)?
        }
        CurrentUserStep::Junk => {
            set_global("current_user", Value::Null)?;
            shared.setter.wp_set_current_user(&nobody(), &unnamed)?
        }
        CurrentUserStep::Zero => shared.setter.wp_set_current_user(&nobody(), &unnamed)?,
        CurrentUserStep::Determine => {
            let hooks: &dyn HookApi = &shared.hooks;
            let user_id = hooks
                .apply_filters(
                    &hook("determine_current_user"),
                    Value::Bool(false),
                    Vec::new(),
                )
                .map_err(|e| UserError::Hook(e.to_string()))?;
            let id = if truthy(&user_id) { user_id } else { nobody() };
            shared.setter.wp_set_current_user(&id, &unnamed)?
        }
    };
    // RC2's local `$current_user` is the one `wp_set_current_user()` set, so an unset global falls back to its answer.
    current_global_or(set)
}

/// `get_current_user_id()` (user.php L726-L732): `(int) wp_get_current_user()->ID`.
pub(crate) fn id_default() -> Result<i64, UserError> {
    let user = shared()?.getter.wp_get_current_user()?;
    Ok(int_of(&rust_value(&prop(&user, "ID")?)?))
}

/// `is_user_logged_in()` (pluggable.php L1268-L1272): `wp_get_current_user()->exists()`.
pub(crate) fn logged_in_default() -> Result<bool, UserError> {
    let user = shared()?.getter.wp_get_current_user()?;
    Ok(truthy(&call_helper("user_exists", &[user])?))
}

/// `setup_userdata( $for_user_id )` (user.php L1661-L1689): the seven globals, in RC2's order.
pub(crate) fn setup_default(for_user_id: &Value) -> Result<(), UserError> {
    let shared = shared()?;
    let id = if truthy(for_user_id) {
        for_user_id.clone()
    } else {
        Value::Int(id_default()?)
    };
    let user = php_value(&rust_value(&shared.by_id.get_userdata(&id)?)?)?;
    let found = truthy(&user);
    let facts = if found {
        let read = |name: &str| rust_value(&prop(&user, name)?);
        Some(UserdataFacts {
            id: read("ID")?,
            level: read("user_level")?,
            login: read("user_login")?,
            email: read("user_email")?,
            url: read("user_url")?,
            display_name: read("display_name")?,
        })
    } else {
        None
    };
    for (name, value) in userdata_globals(facts.as_ref()) {
        let value = if name == "userdata" && found {
            user.clone()
        } else {
            php_value(&value)?
        };
        set_global(name, value)?;
    }
    Ok(())
}

/// `current_user_can( $capability, ...$args )` (capabilities.php L913-L915): `user_can()` with the current user.
pub(crate) fn can_default(capability: &Value, args: &[Value]) -> Result<Value, UserError> {
    let user = shared()?.getter.wp_get_current_user()?;
    let mut all = vec![user, capability.clone()];
    all.extend(args.iter().cloned());
    crate::user_native::user_can(&all).map_err(native_error)
}

/// `current_user_can_for_site( $site_id, $capability, ...$args )` (capabilities.php L939-L949): the switch takes
/// the site id unvalidated and as it is (`switch_to_blog()` compares it with `===`), and is undone only when it
/// answered truthy.
pub(crate) fn can_for_site_default(
    site: &Value,
    capability: &Value,
    args: &[Value],
) -> Result<Value, UserError> {
    let shared = shared()?;
    let switched =
        shared.sites.is_multisite()? && shared.sites.switch_to_blog(&rust_value(site)?)?;
    let can = can_default(capability, args)?;
    if switched {
        shared.sites.restore_current_blog()?;
    }
    Ok(can)
}

// ----- The natives.

fn rest(args: &[Value], from: usize) -> Vec<Value> {
    args.iter()
        .skip(from)
        .map(|v| v.read().into_owned())
        .collect()
}

/// `wp_set_current_user( $id, $name )`, through the port bound at its key.
fn wp_set_current_user(args: &[Value]) -> R {
    crate::shared()?
        .setter
        .wp_set_current_user(&a(args, 0), &a(args, 1))
        .map_err(port_error)
}

/// `wp_get_current_user()`, through the port bound at its key.
fn wp_get_current_user(_: &[Value]) -> R {
    crate::shared()?
        .getter
        .wp_get_current_user()
        .map_err(port_error)
}

/// `is_user_logged_in()`, through the port bound at its key.
fn is_user_logged_in(_: &[Value]) -> R {
    crate::shared()?
        .logged_in
        .is_user_logged_in()
        .map(Value::Bool)
        .map_err(port_error)
}

fn wp_get_current_user_private(_: &[Value]) -> R {
    get_default().map_err(port_error)
}

fn get_current_user_id(_: &[Value]) -> R {
    id_default().map(Value::Int).map_err(port_error)
}

fn setup_userdata(args: &[Value]) -> R {
    setup_default(&a(args, 0))
        .map(|()| Value::Null)
        .map_err(port_error)
}

fn current_user_can(args: &[Value]) -> R {
    can_default(&a(args, 0), &rest(args, 1)).map_err(port_error)
}

fn current_user_can_for_site(args: &[Value]) -> R {
    can_for_site_default(&a(args, 0), &a(args, 1), &rest(args, 2)).map_err(port_error)
}

/// The current user's natives, by their names under [`NATIVE`](crate::NATIVE).
pub(crate) const ENTRIES: &[(&str, Native)] = &[
    ("wp_set_current_user", wp_set_current_user),
    ("wp_get_current_user", wp_get_current_user),
    ("is_user_logged_in", is_user_logged_in),
    ("_wp_get_current_user", wp_get_current_user_private),
    ("get_current_user_id", get_current_user_id),
    ("setup_userdata", setup_userdata),
    ("current_user_can", current_user_can),
    ("current_user_can_for_site", current_user_can_for_site),
];

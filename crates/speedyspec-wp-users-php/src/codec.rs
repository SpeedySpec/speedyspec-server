//! PHP values and the users rules' values (`PhpValue`), both ways (Adapter), as speedyspec-wp-query-php's codec
//! makes them (another seam's private module, so copied).
//!
//! The rules read a role object's properties and arguments as `PhpValue`s. A PHP object (a REST controller, an object a
//! plugin puts in the args or the labels) stays the object itself: a [`PhpValue::Custom`] of the object's
//! class whose data names a slot in this request's table of live values, so a `TypeError` names the class as PHP
//! does, `===` between two of them is identity, and handing one back to PHP gives the very object. A native function's
//! markers are forgotten when it returns (each is back in PHP by then); a Rust caller's stay until the request ends,
//! since what it is given may carry them.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};

use speedyspec_php::native::NativeError;
use speedyspec_php_ext::{Key, Value};

use crate::native::thrown;
use speedyspec_php_serialize::semantics::is_integer_key;
use speedyspec_php_serialize::{OpaquePhpValue, PhpKey, PhpValue, serialize};

/// The start of a live marker's data: no serialized PHP value starts with a NUL byte.
const LIVE: &[u8] = b"\0SpeedySpec\\WpUsers\\Live:";

/// The PHP helpers the classes' file declares (`roles.php`).
pub(crate) const HELPERS: &str = "SpeedySpec\\WpUsers\\Php\\";

/// The live values of this request, by id, and the scopes that made them.
#[derive(Default)]
struct Live {
    values: HashMap<u64, Value>,
    by_object: HashMap<u64, u64>,
    next: u64,
    /// The ids kept until the request ends: those a Rust caller's call made ([`kept`]), or made outside any call.
    kept: HashSet<u64>,
    scopes: Vec<Scope>,
}

/// The ids one call made, and whether they outlive it.
struct Scope {
    made: Vec<u64>,
    keep: bool,
}

thread_local! {
    static LIVE_VALUES: RefCell<Live> = RefCell::new(Live::default());
}

/// Forgets the live values: the request that made them is over.
pub(crate) fn clear_live() {
    LIVE_VALUES.with(|l| *l.borrow_mut() = Live::default());
}

/// Runs `body` as a scope of live values: those it makes are forgotten when it returns, unless `keep` (or an outer
/// kept scope uses them).
fn scoped<T>(keep: bool, body: impl FnOnce() -> T) -> T {
    LIVE_VALUES.with(|l| {
        l.borrow_mut().scopes.push(Scope {
            made: Vec::new(),
            keep,
        })
    });
    let out = body();
    LIVE_VALUES.with(|l| {
        let mut l = l.borrow_mut();
        let Some(scope) = l.scopes.pop() else {
            return;
        };
        for id in scope.made {
            if scope.keep {
                l.kept.insert(id);
            } else if !l.kept.contains(&id) {
                let removed = l.values.remove(&id);
                if let Some(object) = removed.as_ref().and_then(speedyspec_php::object_id) {
                    l.by_object.remove(&object);
                }
            }
        }
    });
    out
}

/// Runs a native function's body: the live values it makes are forgotten when it returns, as each is back in PHP
/// by then.
pub(crate) fn entered<T>(body: impl FnOnce() -> T) -> T {
    scoped(false, body)
}

/// Forgets the scopes: the request that ran them is over.
pub(crate) fn reset_depth() {
    LIVE_VALUES.with(|l| l.borrow_mut().scopes.clear());
}

/// A PHP failure: the exception PHP threw, or `None` when PHP is unwinding or absent.
#[derive(Debug)]
pub struct Thrown(pub Option<Value>);

/// Calls a PHP callable, keeping the exception it throws.
pub(crate) fn call(callable: &Value, args: &[Value]) -> Result<Value, Thrown> {
    speedyspec_php::call_catching(callable, args).map_err(|failure| Thrown(failure.exception))
}

/// Calls a PHP function by name, keeping the exception it throws.
pub(crate) fn php(name: &str, args: &[Value]) -> Result<Value, Thrown> {
    call(&Value::Str(name.into()), args)
}

/// Calls one of the classes' file's helpers.
pub(crate) fn helper(name: &str, args: &[Value]) -> Result<Value, Thrown> {
    php(&format!("{HELPERS}{name}"), args)
}

/// `$object->$method( ...$args )` for a public method.
pub(crate) fn method(object: &Value, name: &str, args: &[Value]) -> Result<Value, Thrown> {
    let callable = Value::Array(vec![
        (Key::Int(0), object.clone()),
        (Key::Int(1), Value::Str(name.into())),
    ]);
    call(&callable, args)
}

/// Bytes as a PHP string value: text when it is UTF-8.
pub(crate) fn string(bytes: &[u8]) -> Value {
    match std::str::from_utf8(bytes) {
        Ok(s) => Value::Str(s.to_owned()),
        Err(_) => Value::Bytes(bytes.to_vec()),
    }
}

fn bytes_of(value: &Value) -> Option<Vec<u8>> {
    match value {
        Value::Str(s) => Some(s.as_bytes().to_vec()),
        Value::Bytes(b) => Some(b.clone()),
        _ => None,
    }
}

fn keep(value: &Value) -> Result<PhpValue, Thrown> {
    let class = match speedyspec_php::object_id(value) {
        Some(_) => {
            let class = php("get_class", std::slice::from_ref(value))?;
            String::from_utf8_lossy(&bytes_of(&class).unwrap_or_default()).into_owned()
        }
        None => "resource".to_owned(),
    };
    let id = LIVE_VALUES.with(|l| {
        let mut l = l.borrow_mut();
        let object = speedyspec_php::object_id(value);
        let keep_here = l.scopes.last().is_none_or(|s| s.keep);
        if let Some(id) = object.and_then(|o| l.by_object.get(&o).copied()) {
            if keep_here {
                l.kept.insert(id);
            }
            return id;
        }
        let id = l.next;
        l.next += 1;
        l.values.insert(id, value.clone());
        if let Some(object) = object {
            l.by_object.insert(object, id);
        }
        match l.scopes.last_mut() {
            Some(scope) => scope.made.push(id),
            None => {
                l.kept.insert(id);
            }
        }
        id
    });
    let mut data = LIVE.to_vec();
    data.extend_from_slice(id.to_string().as_bytes());
    Ok(PhpValue::Custom { class, data })
}

fn live(data: &[u8]) -> Option<Value> {
    let id: u64 = std::str::from_utf8(data.strip_prefix(LIVE)?)
        .ok()?
        .parse()
        .ok()?;
    LIVE_VALUES.with(|l| l.borrow().values.get(&id).cloned())
}

/// A PHP value as the rules take it (see the module's docs).
pub fn from_php(value: &Value) -> Result<PhpValue, Thrown> {
    let read = value.read();
    Ok(match &*read {
        Value::Null => PhpValue::Null,
        Value::Bool(b) => PhpValue::Bool(*b),
        Value::Int(i) => PhpValue::Int(*i),
        Value::Float(f) => PhpValue::Float(*f),
        Value::Str(s) => PhpValue::Str(s.as_bytes().to_vec()),
        Value::Bytes(b) => PhpValue::Str(b.clone()),
        Value::Array(items) => PhpValue::Array(
            items
                .iter()
                .map(|(k, v)| {
                    let key = match k {
                        Key::Int(i) => PhpKey::Int(*i),
                        Key::Str(s) => PhpKey::Str(s.as_bytes().to_vec()),
                    };
                    Ok((key, from_php(v)?))
                })
                .collect::<Result<_, Thrown>>()?,
        ),
        Value::Opaque(any) => match any.downcast_ref::<OpaquePhpValue>() {
            Some(carried) => carried.0.clone(),
            None => keep(&read)?,
        },
    })
}

/// A PHP value as a stored copy: an object (anywhere inside) is copied through PHP's own `serialize()`, as
/// `maybe_serialize()` and the object cache store one, so the copy holds what PHP would write rather than the live
/// object. For meta values and user cache entries. An object whose `serialize()` text can't be read back is an
/// `Error`, so nothing is written silently.
pub fn copied(value: &Value) -> Result<PhpValue, NativeError> {
    let read = value.read();
    Ok(match &*read {
        Value::Array(items) => PhpValue::Array(
            items
                .iter()
                .map(|(k, v)| {
                    let key = match k {
                        Key::Int(i) => PhpKey::Int(*i),
                        Key::Str(s) => PhpKey::Str(s.as_bytes().to_vec()),
                    };
                    Ok((key, copied(v)?))
                })
                .collect::<Result<_, NativeError>>()?,
        ),
        Value::Opaque(any) => match any.downcast_ref::<OpaquePhpValue>() {
            Some(carried) => carried.0.clone(),
            None if speedyspec_php::object_id(&read).is_some() => {
                let text = php("serialize", std::slice::from_ref(&*read)).map_err(thrown)?;
                let bytes = bytes_of(&text).ok_or_else(|| {
                    NativeError::throw("Error", "serialize() of the value answered no string")
                })?;
                speedyspec_php_serialize::unserialize(&bytes).map_err(|e| {
                    NativeError::throw(
                        "Error",
                        format!("the value's serialize() text can't be read back: {e}"),
                    )
                })?
            }
            None => keep(&read).map_err(thrown)?,
        },
        _ => from_php(&read).map_err(thrown)?,
    })
}

/// True when a value the rules carry ([`OpaquePhpValue`]) is anywhere in a hook value.
fn carries(value: &Value) -> bool {
    match value {
        Value::Opaque(any) => any.downcast_ref::<OpaquePhpValue>().is_some(),
        Value::Array(items) => items.iter().any(|(_, v)| carries(v)),
        _ => false,
    }
}

/// A hook argument as a PHP callback takes it: each value the rules carry is the PHP value again (a live marker the
/// very object, an object copied by value rebuilt by PHP); anything else, a PHP reference included, is untouched.
pub(crate) fn hook_in(value: Value) -> Result<Value, Thrown> {
    if !carries(&value) {
        return Ok(value);
    }
    Ok(match value {
        Value::Opaque(any) => match any.downcast_ref::<OpaquePhpValue>() {
            Some(carried) => to_php(&carried.0)?,
            None => Value::Opaque(any),
        },
        Value::Array(items) => Value::Array(
            items
                .into_iter()
                .map(|(k, v)| Ok((k, hook_in(v)?)))
                .collect::<Result<_, Thrown>>()?,
        ),
        other => other,
    })
}

/// True when a live marker is anywhere in `value`.
fn holds_live(value: &PhpValue) -> bool {
    match value {
        PhpValue::Custom { data, .. } => data.starts_with(LIVE),
        PhpValue::Array(items) => items.iter().any(|(_, v)| holds_live(v)),
        _ => false,
    }
}

/// A value the rules carry, as a stored copy ([`copied`]): each live marker's object copied through PHP's own
/// `serialize()`, as `update_user_meta()` stores it. A value without live markers is itself.
pub(crate) fn stored(value: PhpValue) -> Result<PhpValue, NativeError> {
    if !holds_live(&value) {
        return Ok(value);
    }
    copied(&to_php(&value).map_err(thrown)?)
}

/// An array key as PHP stores it: a canonical integer string is an int key.
fn array_key(key: &PhpKey) -> Key {
    match key {
        PhpKey::Int(i) => Key::Int(*i),
        PhpKey::Str(s) => {
            if is_integer_key(s)
                && let Some(i) = std::str::from_utf8(s).ok().and_then(|s| s.parse().ok())
            {
                return Key::Int(i);
            }
            Key::Str(String::from_utf8_lossy(s).into_owned())
        }
    }
}

/// `unserialize( serialize( $value ) )` in PHP: the value as PHP builds it.
fn built_by_php(value: &PhpValue) -> Result<Value, Thrown> {
    let text = serialize(value);
    let text = match String::from_utf8(text) {
        Ok(s) => Value::Str(s),
        Err(e) => Value::Bytes(e.into_bytes()),
    };
    php("unserialize", &[text])
}

/// A `PhpValue` as PHP holds it (see the module's docs).
pub fn to_php(value: &PhpValue) -> Result<Value, Thrown> {
    Ok(match value {
        PhpValue::Null => Value::Null,
        PhpValue::Bool(b) => Value::Bool(*b),
        PhpValue::Int(i) => Value::Int(*i),
        PhpValue::Float(f) => Value::Float(*f),
        PhpValue::Str(s) => string(s),
        PhpValue::Array(items)
            if items
                .iter()
                .all(|(k, _)| !matches!(k, PhpKey::Str(s) if std::str::from_utf8(s).is_err())) =>
        {
            Value::Array(
                items
                    .iter()
                    .map(|(k, v)| Ok((array_key(k), to_php(v)?)))
                    .collect::<Result<_, Thrown>>()?,
            )
        }
        PhpValue::Custom { data, .. } if data.starts_with(LIVE) => {
            live(data).unwrap_or(Value::Null)
        }
        // A key that is not UTF-8, an object copied by value, an enum: PHP's own unserialize() builds it.
        other => built_by_php(other)?,
    })
}

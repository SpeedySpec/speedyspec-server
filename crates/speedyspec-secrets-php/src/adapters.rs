//! The Secrets API's ports over PHP (Adapters), and calling PHP so an exception it throws travels whole.

use std::any::Any;
use std::cell::{OnceCell, RefCell};
use std::rc::Rc;

use speedyspec_hooks::{Key, Value};
use speedyspec_php::PhpError;
use speedyspec_php_ext::PhpObject;
use speedyspec_secrets::CurrentScope;
use speedyspec_secrets_contracts::{
    DataKey, Keyring, Scope, SealedRecord, SecretName, SecretStorage, SecretsError, WrappedKey,
};
use speedyspec_wp_hooks_contracts::HookError;

/// The payload of a failure PHP is unwinding from (`exit()`, a fatal error): nothing is thrown for it.
pub(crate) struct Unwinding;

/// What a PHP exception becomes on its way through the Secrets API: [`SecretsError::Hook`], its payload the
/// exception object, so the native function rethrows the very same object.
pub(crate) fn thrown(exception: Value) -> SecretsError {
    SecretsError::Hook(HookError {
        message: "a PHP callback threw an exception".into(),
        payload: Some(Rc::new(exception) as Rc<dyn Any>),
    })
}

/// Calls `callable(...$args)`, keeping the exception PHP throws; `exit()` and fatal errors stay silent.
pub(crate) fn call(callable: &Value, args: &[Value]) -> Result<Value, SecretsError> {
    speedyspec_php::call_catching(callable, args).map_err(|failure| match failure.exception {
        Some(exception) => thrown(exception),
        None => match failure.error {
            PhpError::Exit(_) | PhpError::Fatal { .. } => SecretsError::Hook(HookError {
                message: "PHP is unwinding".into(),
                payload: Some(Rc::new(Unwinding) as Rc<dyn Any>),
            }),
            // Fixed text: a conversion or boot failure's own text may quote what it was given.
            PhpError::Conversion(_) => {
                SecretsError::Storage("a value could not cross between PHP and Rust".into())
            }
            _ => SecretsError::Storage("a PHP call failed".into()),
        },
    })
}

/// Calls the PHP function `name`.
pub(crate) fn call_function(name: &str, args: &[Value]) -> Result<Value, SecretsError> {
    call(&Value::Str(name.to_owned()), args)
}

/// Whether the PHP function `name` is declared.
pub(crate) fn exists(name: &str) -> bool {
    matches!(
        speedyspec_php::call(
            &Value::Str("function_exists".into()),
            &[Value::Str(name.to_owned())]
        ),
        Ok(Value::Bool(true))
    )
}

/// Calls `$target->$method(...$args)`, keeping the exception PHP throws.
fn call_method(target: &Value, method: &str, args: &[Value]) -> Result<Value, SecretsError> {
    let callable = Value::Array(vec![
        (Key::Int(0), target.clone()),
        (Key::Int(1), Value::Str(method.to_owned())),
    ]);
    call(&callable, args)
}

/// PHP's truthiness of a value.
pub(crate) fn truthy(value: &Value) -> bool {
    match &*value.read() {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Int(i) => *i != 0,
        Value::Float(f) => *f != 0.0,
        Value::Str(s) => !(s.is_empty() || s == "0"),
        Value::Bytes(b) => !(b.is_empty() || b == b"0"),
        Value::Array(items) => !items.is_empty(),
        Value::Opaque(_) => true,
    }
}

/// A PHP string's bytes; `None` for any other type.
pub(crate) fn string_bytes(value: &Value) -> Option<Vec<u8>> {
    match &*value.read() {
        Value::Str(s) => Some(s.as_bytes().to_vec()),
        Value::Bytes(b) => Some(b.clone()),
        _ => None,
    }
}

/// Bytes as a PHP string.
pub(crate) fn php_string(bytes: &[u8]) -> Value {
    match std::str::from_utf8(bytes) {
        Ok(s) => Value::Str(s.to_owned()),
        Err(_) => Value::Bytes(bytes.to_vec()),
    }
}

/// The current site from PHP: `get_current_network_id()`, `get_current_blog_id()` and `is_multisite()`, which follow
/// `switch_to_blog()`. Network 1, blog 1 and a single site only while a function is not declared; an exception one
/// throws is returned whole, and an answer that is not an id is an error.
#[derive(Debug, Default, Clone, Copy)]
pub struct PhpCurrentScope;

impl PhpCurrentScope {
    fn ask(name: &str) -> Result<u64, SecretsError> {
        if !exists(name) {
            return Ok(1);
        }
        let answer = call_function(name, &[])?;
        let id = match &*answer.read() {
            Value::Int(i) => u64::try_from(*i).ok(),
            Value::Str(s) => s.parse().ok(),
            _ => None,
        };
        id.ok_or_else(|| SecretsError::Storage(format!("{name}() must return an id")))
    }
}

impl CurrentScope for PhpCurrentScope {
    fn current(&self) -> Result<(u64, u64), SecretsError> {
        Ok((
            Self::ask("get_current_network_id")?,
            Self::ask("get_current_blog_id")?,
        ))
    }

    fn is_multisite(&self) -> Result<bool, SecretsError> {
        if !exists("is_multisite") {
            return Ok(false);
        }
        Ok(truthy(&call_function("is_multisite", &[])?))
    }
}

/// A PHP object implementing `SpeedySpec\Secrets\SecretStorage` (Adapter). It gets sealed records' bytes only.
pub struct PhpSecretStorage(PhpObject);

impl PhpSecretStorage {
    pub fn new(object: PhpObject) -> PhpSecretStorage {
        PhpSecretStorage(object)
    }

    fn call(&self, method: &str, args: &[Value]) -> Result<Value, SecretsError> {
        call_method(self.0.value(), method, args)
    }
}

fn scope_arg(scope: &Scope) -> Value {
    Value::Str(scope.aad_label())
}

fn name_arg(name: &SecretName) -> Value {
    Value::Str(name.as_str().to_owned())
}

fn record_arg(record: &SealedRecord) -> Result<Value, SecretsError> {
    Ok(Value::Bytes(record.to_bytes()?))
}

impl SecretStorage for PhpSecretStorage {
    fn load(&self, scope: &Scope, name: &SecretName) -> Result<Option<SealedRecord>, SecretsError> {
        let value = self.call("load", &[scope_arg(scope), name_arg(name)])?;
        if matches!(&*value.read(), Value::Null) {
            return Ok(None);
        }
        let bytes = string_bytes(&value).ok_or_else(|| {
            SecretsError::Storage("SecretStorage::load() must return a string or null".into())
        })?;
        SealedRecord::from_bytes(&bytes)
            .map(Some)
            .map_err(|_| SecretsError::Tampered)
    }

    fn store(
        &self,
        scope: &Scope,
        name: &SecretName,
        record: &SealedRecord,
    ) -> Result<(), SecretsError> {
        self.call(
            "store",
            &[scope_arg(scope), name_arg(name), record_arg(record)?],
        )
        .map(drop)
    }

    fn store_if(
        &self,
        scope: &Scope,
        name: &SecretName,
        expected: Option<&SealedRecord>,
        record: &SealedRecord,
    ) -> Result<(), SecretsError> {
        let expected = match expected {
            Some(expected) => record_arg(expected)?,
            None => Value::Null,
        };
        let stored = self.call(
            "store_if",
            &[
                scope_arg(scope),
                name_arg(name),
                expected,
                record_arg(record)?,
            ],
        )?;
        if truthy(&stored) {
            Ok(())
        } else {
            Err(SecretsError::Conflict)
        }
    }

    fn delete(&self, scope: &Scope, name: &SecretName) -> Result<bool, SecretsError> {
        Ok(truthy(
            &self.call("delete", &[scope_arg(scope), name_arg(name)])?,
        ))
    }

    fn names(&self, scope: &Scope) -> Result<Vec<SecretName>, SecretsError> {
        let value = self.call("names", &[scope_arg(scope)])?;
        let Value::Array(items) = &*value.read() else {
            return Err(SecretsError::Storage(
                "SecretStorage::names() must return an array".into(),
            ));
        };
        items
            .iter()
            .map(|(_, item)| {
                let bytes = string_bytes(item).ok_or_else(|| {
                    SecretsError::Storage("SecretStorage::names() must list strings".into())
                })?;
                SecretName::new(&String::from_utf8_lossy(&bytes))
            })
            .collect()
    }
}

/// A PHP object implementing `SpeedySpec\Secrets\Keyring` (Adapter). Its id is asked once it answers.
///
/// `Keyring::id()` can't fail, so a failing `id()` (an exception, a non-string) answers `""`, caches nothing, and
/// the failure is returned whole by the keyring's next fallible call.
pub struct PhpKeyring {
    object: PhpObject,
    id: OnceCell<String>,
    failed: RefCell<Option<SecretsError>>,
}

impl PhpKeyring {
    pub fn new(object: PhpObject) -> PhpKeyring {
        PhpKeyring {
            object,
            id: OnceCell::new(),
            failed: RefCell::new(None),
        }
    }

    /// Calls `$keyring->$method()`, first returning a failure `id()` left.
    fn call(&self, method: &str, args: &[Value]) -> Result<Value, SecretsError> {
        if let Some(failed) = self.failed.borrow_mut().take() {
            return Err(failed);
        }
        call_method(self.object.value(), method, args)
    }
}

/// A wrapped key as PHP sees it.
fn wrapped_arg(wrapped: &WrappedKey) -> Value {
    Value::Array(vec![
        (
            Key::Str("keyring".into()),
            Value::Str(wrapped.keyring().into()),
        ),
        (
            Key::Str("key_id".into()),
            Value::Str(wrapped.key_id().into()),
        ),
        (
            Key::Str("bytes".into()),
            Value::Bytes(wrapped.bytes().to_vec()),
        ),
    ])
}

/// The wrapped key a PHP keyring answered.
fn wrapped_from(value: &Value, method: &str) -> Result<WrappedKey, SecretsError> {
    let invalid = || {
        SecretsError::Storage(format!(
            "Keyring::{method}() must return ['keyring' => string, 'key_id' => string, 'bytes' => string]"
        ))
    };
    let Value::Array(items) = &*value.read() else {
        return Err(invalid());
    };
    let field = |name: &str| {
        items
            .iter()
            .find(|(key, _)| matches!(key, Key::Str(k) if k == name))
            .and_then(|(_, v)| string_bytes(v))
            .ok_or_else(invalid)
    };
    let text = |name: &str| field(name).map(|b| String::from_utf8_lossy(&b).into_owned());
    Ok(WrappedKey::new(
        text("keyring")?,
        text("key_id")?,
        field("bytes")?,
    ))
}

/// The text a PHP keyring answered.
fn text_from(value: &Value, method: &str) -> Result<String, SecretsError> {
    string_bytes(value)
        .map(|b| String::from_utf8_lossy(&b).into_owned())
        .ok_or_else(|| SecretsError::Storage(format!("Keyring::{method}() must return a string")))
}

impl Keyring for PhpKeyring {
    fn id(&self) -> &str {
        if let Some(id) = self.id.get() {
            return id;
        }
        match self
            .call("id", &[])
            .and_then(|value| text_from(&value, "id"))
        {
            Ok(id) => self.id.get_or_init(|| id),
            Err(err) => {
                *self.failed.borrow_mut() = Some(err);
                ""
            }
        }
    }

    fn wrap(&self, scope: &Scope, key: &DataKey) -> Result<WrappedKey, SecretsError> {
        let value = self.call(
            "wrap",
            &[scope_arg(scope), Value::Bytes(key.as_bytes().to_vec())],
        )?;
        wrapped_from(&value, "wrap")
    }

    fn unwrap(&self, scope: &Scope, wrapped: &WrappedKey) -> Result<DataKey, SecretsError> {
        let value = self.call("unwrap", &[scope_arg(scope), wrapped_arg(wrapped)])?;
        let bytes = string_bytes(&value).ok_or_else(|| {
            SecretsError::Storage("Keyring::unwrap() must return a string".into())
        })?;
        DataKey::from_slice(&bytes)
    }

    fn rewrap(&self, scope: &Scope, wrapped: &WrappedKey) -> Result<WrappedKey, SecretsError> {
        let value = self.call("rewrap", &[scope_arg(scope), wrapped_arg(wrapped)])?;
        wrapped_from(&value, "rewrap")
    }

    fn fingerprint(&self, scope: &Scope, value: &[u8]) -> Result<String, SecretsError> {
        let answer = self.call("fingerprint", &[scope_arg(scope), php_string(value)])?;
        text_from(&answer, "fingerprint")
    }
}

/// A storage and keyring that always fail as [`SecretsError::Unavailable`], bound when the configured backend can't
/// be built (no database for the options storage, no master key). The API fails closed and never falls back.
#[derive(Debug, Clone)]
pub struct Unavailable(String);

impl Unavailable {
    /// Fails with `why`, which must name what is missing and never a value.
    pub fn new(why: impl Into<String>) -> Unavailable {
        Unavailable(why.into())
    }

    fn fail<T>(&self) -> Result<T, SecretsError> {
        Err(SecretsError::Unavailable(self.0.clone()))
    }
}

impl SecretStorage for Unavailable {
    fn load(&self, _: &Scope, _: &SecretName) -> Result<Option<SealedRecord>, SecretsError> {
        self.fail()
    }

    fn store(&self, _: &Scope, _: &SecretName, _: &SealedRecord) -> Result<(), SecretsError> {
        self.fail()
    }

    fn store_if(
        &self,
        _: &Scope,
        _: &SecretName,
        _: Option<&SealedRecord>,
        _: &SealedRecord,
    ) -> Result<(), SecretsError> {
        self.fail()
    }

    fn delete(&self, _: &Scope, _: &SecretName) -> Result<bool, SecretsError> {
        self.fail()
    }

    fn names(&self, _: &Scope) -> Result<Vec<SecretName>, SecretsError> {
        self.fail()
    }
}

impl Keyring for Unavailable {
    fn id(&self) -> &str {
        "unavailable"
    }

    fn wrap(&self, _: &Scope, _: &DataKey) -> Result<WrappedKey, SecretsError> {
        self.fail()
    }

    fn unwrap(&self, _: &Scope, _: &WrappedKey) -> Result<DataKey, SecretsError> {
        self.fail()
    }

    fn rewrap(&self, _: &Scope, _: &WrappedKey) -> Result<WrappedKey, SecretsError> {
        self.fail()
    }

    fn fingerprint(&self, _: &Scope, _: &[u8]) -> Result<String, SecretsError> {
        self.fail()
    }
}

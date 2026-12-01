//! The native functions behind the facade (`SpeedySpec\Secrets\Native\…`), one command handler per operation.
//!
//! Each resolves the storage and keyring ports from the container on every call, so a PHP replacement bound for the
//! request answers, and runs the Service Layer ([`SecretsApi`]) over them. A result crosses as `[0, $value]`; a
//! failure as `[1, $code, $message]`, which the facade turns into a `WP_Error`. A PHP exception (from a hook
//! callback, a port twin, `get_option()`…) is rethrown as the same object instead.

use std::rc::Rc;

use speedyspec_container::Container;
use speedyspec_hooks::{Key, Value};
use speedyspec_php::ext_php_rs::builders::FunctionBuilder;
use speedyspec_php::native::{self, NativeError};
use speedyspec_secrets::{CurrentScope, SecretsApi, SystemClock};
use speedyspec_secrets_contracts::{
    Cipher, Keyring, Scope, SecretName, SecretStorage, SecretVersion, SecretsError, Zeroizing,
};
use speedyspec_wp_hooks::WpHookApi;

use crate::adapters::{Unwinding, call_function, exists, php_string, string_bytes, truthy};
use crate::area::{KEYRING, SECRET_STORAGE};
use crate::caps;
use crate::secret_class::SecretTable;

const NATIVE: &str = "SpeedySpec\\Secrets\\Native\\";

/// What the native functions share.
pub(crate) struct Natives {
    pub(crate) container: Rc<Container>,
    pub(crate) hooks: Rc<WpHookApi>,
    pub(crate) cipher: Rc<dyn Cipher>,
    pub(crate) current: Rc<dyn CurrentScope>,
    pub(crate) secrets: SecretTable,
}

/// The `WP_Error` code for a failure.
fn code(err: &SecretsError) -> &'static str {
    match err {
        SecretsError::NotFound => "secrets_not_found",
        SecretsError::Unavailable(_) => "secrets_unavailable",
        SecretsError::Tampered => "secrets_tampered",
        SecretsError::KeyMismatch => "secrets_key_mismatch",
        SecretsError::Denied => "secrets_denied",
        SecretsError::Invalid(_) => "secrets_invalid",
        _ => "secrets_storage",
    }
}

/// The value to PHP: `[0, $value]`, `[1, $code, $message]`, or the exception a callback threw, rethrown. No
/// message carries a value: [`SecretsError`]'s never do.
fn answer(result: Result<Value, SecretsError>) -> Result<Value, NativeError> {
    let list = |items: Vec<Value>| {
        Value::Array(
            items
                .into_iter()
                .enumerate()
                .map(|(i, v)| (Key::Int(i as i64), v))
                .collect(),
        )
    };
    match result {
        Ok(value) => Ok(list(vec![Value::Int(0), value])),
        Err(SecretsError::Hook(err)) => Err(match &err.payload {
            Some(payload) => match payload.downcast_ref::<Value>() {
                Some(exception) => NativeError::Rethrow(exception.clone()),
                None if payload.is::<Unwinding>() => NativeError::Silent,
                None => NativeError::throw("Error", err.message.clone()),
            },
            None => NativeError::throw("Error", err.message.clone()),
        }),
        Err(err) => Ok(list(vec![
            Value::Int(1),
            Value::Str(code(&err).into()),
            Value::Str(err.to_string()),
        ])),
    }
}

/// Argument `i` as text; the facade has typed it `string`.
fn text(args: &[Value], i: usize) -> Result<String, SecretsError> {
    string_bytes(args.get(i).unwrap_or(&Value::Null))
        .map(|b| String::from_utf8_lossy(&b).into_owned())
        .ok_or_else(|| SecretsError::Invalid(format!("argument {} must be a string", i + 1)))
}

fn name(args: &[Value], i: usize) -> Result<SecretName, SecretsError> {
    SecretName::new(&text(args, i)?)
}

/// Whether the call is for the network: argument 0.
fn network(args: &[Value]) -> bool {
    args.first().is_some_and(truthy)
}

/// `get_current_user_id()`, 0 while it is not declared.
fn actor() -> Result<u64, SecretsError> {
    if !exists("get_current_user_id") {
        return Ok(0);
    }
    Ok(match &*call_function("get_current_user_id", &[])?.read() {
        Value::Int(i) => u64::try_from(*i).unwrap_or(0),
        _ => 0,
    })
}

impl Natives {
    /// The Service Layer over the ports bound now.
    fn api(&self) -> Result<SecretsApi, SecretsError> {
        let unbound = |e: speedyspec_container::ContainerError| {
            SecretsError::Unavailable(format!("no secrets backend is bound: {e}"))
        };
        let storage = self
            .container
            .make_port::<dyn SecretStorage>(SECRET_STORAGE)
            .map_err(unbound)?;
        let keyring = self
            .container
            .make_port::<dyn Keyring>(KEYRING)
            .map_err(unbound)?;
        Ok(SecretsApi::new(
            storage,
            keyring,
            self.cipher.clone(),
            self.hooks.clone(),
            Rc::new(SystemClock),
        ))
    }

    /// The current site, or the current network.
    fn scope(&self, network: bool) -> Scope {
        let (network_id, blog) = self.current.current();
        if network {
            Scope::Network {
                network: network_id,
            }
        } else {
            Scope::Site {
                network: network_id,
                blog,
            }
        }
    }

    /// `set( bool $network, string $name, string $value )`.
    fn set(&self, args: &[Value]) -> Result<Value, SecretsError> {
        let network = network(args);
        caps::require(network)?;
        let name = name(args, 1)?;
        let value = Zeroizing::new(
            string_bytes(args.get(2).unwrap_or(&Value::Null))
                .ok_or_else(|| SecretsError::Invalid("a secret's value is a string".into()))?,
        );
        self.api()?
            .set(&self.scope(network), &name, &value, actor()?)?;
        Ok(Value::Bool(true))
    }

    /// `get( bool $network, string $name, string $version )`: `null`, or `[$handle, $fingerprint]`.
    fn get(&self, args: &[Value]) -> Result<Value, SecretsError> {
        let name = name(args, 1)?;
        let version = match text(args, 2)?.as_str() {
            "current" => SecretVersion::Current,
            "previous" => SecretVersion::Previous,
            _ => {
                return Err(SecretsError::Invalid(
                    "a version is SecretVersion::CURRENT or SecretVersion::PREVIOUS".into(),
                ));
            }
        };
        let Some(secret) = self
            .api()?
            .get(&self.scope(network(args)), &name, version)?
        else {
            return Ok(Value::Null);
        };
        let fingerprint = secret.fingerprint().to_owned();
        let handle = self.secrets.add(secret);
        Ok(Value::Array(vec![
            (Key::Int(0), Value::Int(handle)),
            (Key::Int(1), Value::Str(fingerprint)),
        ]))
    }

    /// `delete( bool $network, string $name )`.
    fn delete(&self, args: &[Value]) -> Result<Value, SecretsError> {
        let network = network(args);
        caps::require(network)?;
        let name = name(args, 1)?;
        Ok(Value::Bool(self.api()?.delete(
            &self.scope(network),
            &name,
            actor()?,
        )?))
    }

    /// `import_option( string $option, string $name )`: reads the option, sets the secret, and only then deletes
    /// the option, so a failure before the delete leaves the option as it was. A non-string option is refused
    /// untouched; a missing one is `secrets_not_found`.
    fn import_option(&self, args: &[Value]) -> Result<Value, SecretsError> {
        caps::require(false)?;
        let option = text(args, 0)?;
        let name = name(args, 1)?;
        if !exists("get_option") || !exists("delete_option") {
            return Err(SecretsError::Unavailable(
                "the option functions are not declared".into(),
            ));
        }
        let read = call_function("get_option", &[Value::Str(option.clone())])?;
        if matches!(&*read.read(), Value::Bool(false)) {
            return Err(SecretsError::NotFound);
        }
        let value = Zeroizing::new(string_bytes(&read).ok_or_else(|| {
            SecretsError::Invalid(
                "only a string option can be imported; import each field of an array under its own name"
                    .into(),
            )
        })?);
        drop(read);
        // Any failure keeps the option, even a hook's that threw after the secret was stored: a storage twin's
        // exception travels the same way, so the option goes only once set() has returned cleanly.
        self.api()?
            .set(&self.scope(false), &name, &value, actor()?)?;
        let deleted = call_function("delete_option", &[Value::Str(option)])?;
        if !truthy(&deleted) {
            return Err(SecretsError::Storage(
                "the secret was stored, but the option could not be deleted".into(),
            ));
        }
        Ok(Value::Bool(true))
    }

    /// `reveal( int $handle )`: the plaintext, copied into PHP.
    fn reveal(&self, args: &[Value]) -> Result<Value, NativeError> {
        let handle = match args.first() {
            Some(Value::Int(h)) => *h,
            _ => -1,
        };
        self.secrets.with(handle, php_string).ok_or_else(|| {
            NativeError::throw(
                "LogicException",
                "this secret belongs to a request that has ended",
            )
        })
    }
}

pub(crate) fn functions(natives: &Rc<Natives>) -> Vec<FunctionBuilder<'static>> {
    type Command = fn(&Natives, &[Value]) -> Result<Value, SecretsError>;
    let commands: [(&str, Command); 4] = [
        ("set", Natives::set),
        ("get", Natives::get),
        ("delete", Natives::delete),
        ("import_option", Natives::import_option),
    ];
    let mut functions: Vec<FunctionBuilder<'static>> = commands
        .into_iter()
        .map(|(name, command)| {
            let n = natives.clone();
            native::function(&format!("{NATIVE}{name}"), move |args| {
                answer(command(&n, args))
            })
        })
        .collect();
    let n = natives.clone();
    functions.push(native::function(&format!("{NATIVE}reveal"), move |args| {
        n.reveal(args)
    }));
    functions
}

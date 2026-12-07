//! The native functions in `SpeedySpec\Secrets`, one command handler per operation.
//!
//! Each mirrors a function of the
//! [proposal](https://make.wordpress.org/core/2026/08/25/proposal-a-secrets-api-for-wordpress-7-2/)
//! ([Trac #66187](https://core.trac.wordpress.org/ticket/66187)) under SpeedySpec's name: `set_secret()` mirrors
//! `wp_set_secret()`, `get_secret()` `wp_get_secret()`, `delete_secret()` `wp_delete_secret()`, and the network
//! variants theirs. `rotate_master_key()` and `retire_previous_secrets()` are SpeedySpec's: the proposal rotates a
//! secret's value, not the key that seals it. Each resolves the storage and keyring ports from the container on every call, so a PHP
//! replacement bound for the request answers, and runs the Service Layer ([`SecretsApi`]) over them. A failure is a
//! `WP_Error` whose message never carries a value; a PHP exception (from a hook callback, a port twin,
//! `get_option()`…) is rethrown as the same object.
//!
//! The functions are declared with their real parameters, and a value parameter is `#[\SensitiveParameter]`, so an
//! exception trace through `set_secret()` never shows the value. Their bodies run through speedyspec-php's native
//! dispatcher, which keeps bailouts and panics from crossing Rust frames.

use std::rc::Rc;

use ext_php_rs::args::Arg;
use ext_php_rs::builders::FunctionBuilder;
use ext_php_rs::convert::IntoZval;
use ext_php_rs::flags::DataType;
use ext_php_rs::types::{ZendObject, Zval};
use ext_php_rs::zend::{ClassEntry, ExecuteData};

/// A native function's entry point, as `FunctionBuilder::new` takes it.
type FunctionHandler = extern "C" fn(&mut ExecuteData, &mut Zval);
use speedyspec_container::Container;
use speedyspec_hooks::{Key, Value};
use speedyspec_php::native::{self, NativeError};
use speedyspec_secrets::{CurrentScope, SecretsApi, SystemClock};
use speedyspec_secrets_contracts::{
    Cipher, Keyring, Scope, SecretName, SecretStorage, SecretVersion, SecretsError, Zeroizing,
};
use speedyspec_wp_hooks::WpHookApi;

use crate::adapters::{Unwinding, call_function, exists, string_bytes, truthy};
use crate::area::{KEYRING, SECRET_STORAGE};
use crate::caps;
use crate::secret_class::PhpSecret;

const NAMESPACE: &str = "SpeedySpec\\Secrets\\";

/// The `$GLOBALS` slot a native object passes through on its way into a [`Value`]: a NUL-prefixed name no PHP
/// variable can have. It holds the object only for the length of [`handoff`].
const HANDOFF: &str = "\0speedyspec_secrets_handoff";

/// What the native functions share.
pub(crate) struct Natives {
    pub(crate) container: Rc<Container>,
    pub(crate) hooks: Rc<WpHookApi>,
    pub(crate) cipher: Rc<dyn Cipher>,
    pub(crate) current: Rc<dyn CurrentScope>,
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

/// A native object (a `Secret`, a new `WP_Error`) as a [`Value`] the dispatcher returns to PHP: it is put in a
/// `$GLOBALS` slot no PHP code can name, read back as a handle, and the slot is removed. Runs no PHP code.
fn handoff(zv: Zval) -> Result<Value, NativeError> {
    let mut zv = std::mem::ManuallyDrop::new(zv);
    // SAFETY: a request is open (a native function is running), so the symbol table is live; the table takes over
    // the zval's reference.
    unsafe {
        let table = &raw mut (*ext_php_rs::ffi::ext_php_rs_executor_globals()).symbol_table;
        ext_php_rs::ffi::zend_hash_str_update(
            table,
            HANDOFF.as_ptr().cast(),
            HANDOFF.len(),
            std::ptr::from_mut::<Zval>(&mut zv).cast(),
        );
    }
    let value = speedyspec_php::global(HANDOFF);
    // SAFETY: as above; the slot's reference is released, the handle read above keeps its own.
    unsafe {
        let table = &raw mut (*ext_php_rs::ffi::ext_php_rs_executor_globals()).symbol_table;
        ext_php_rs::ffi::zend_hash_str_del(table, HANDOFF.as_ptr().cast(), HANDOFF.len());
    }
    value.ok_or_else(|| NativeError::throw("Error", "the object could not be handed to PHP"))
}

/// `new WP_Error( $code, $message )`. Its constructor runs as PHP code, through the dispatcher's guarded calls.
fn wp_error(code: &str, message: String) -> Result<Value, NativeError> {
    let ce = ClassEntry::try_find("WP_Error")
        .ok_or_else(|| NativeError::throw("Error", "Class \"WP_Error\" not found"))?;
    let object = ZendObject::new(ce)
        .into_zval(false)
        .map_err(|e| NativeError::throw("Error", e.to_string()))?;
    let error = handoff(object)?;
    let constructor = Value::Array(vec![
        (Key::Int(0), error.clone()),
        (Key::Int(1), Value::Str("__construct".into())),
    ]);
    speedyspec_php::call_catching(
        &constructor,
        &[Value::Str(code.into()), Value::Str(message)],
    )
    .map_err(|failure| match failure.exception {
        Some(exception) => NativeError::Rethrow(exception),
        None => NativeError::Silent,
    })?;
    Ok(error)
}

/// The value to PHP: the answer, a `WP_Error`, or the exception a callback threw, rethrown. No message carries a
/// value: [`SecretsError`]'s never do.
fn answer(result: Result<Value, SecretsError>) -> Result<Value, NativeError> {
    match result {
        Ok(value) => Ok(value),
        Err(SecretsError::Hook(err)) => Err(match &err.payload {
            Some(payload) => match payload.downcast_ref::<Value>() {
                Some(exception) => NativeError::Rethrow(exception.clone()),
                None if payload.is::<Unwinding>() => NativeError::Silent,
                None => NativeError::throw("Error", err.message.clone()),
            },
            None => NativeError::throw("Error", err.message.clone()),
        }),
        Err(err) => wp_error(code(&err), err.to_string()),
    }
}

/// PHP's type name, for a `TypeError`.
fn type_name(value: &Value) -> &'static str {
    match value {
        Value::Null => "null",
        Value::Bool(_) => "bool",
        Value::Int(_) => "int",
        Value::Float(_) => "float",
        Value::Str(_) | Value::Bytes(_) => "string",
        Value::Array(_) => "array",
        Value::Opaque(_) => "object",
    }
}

/// One function's parameters: their names, which is sensitive, and how many are required.
#[derive(Clone, Copy)]
struct Signature {
    function: &'static str,
    params: &'static [&'static str],
    sensitive: Option<&'static str>,
    required: usize,
}

impl Signature {
    /// The arguments as strings, coerced as PHP coerces a `string` parameter outside strict mode. Too few or too
    /// many is an `ArgumentCountError`; an array, object or null a `TypeError`. Neither message shows a value.
    fn strings(&self, args: &[Value]) -> Result<Vec<Vec<u8>>, NativeError> {
        let name = format!("{NAMESPACE}{}", self.function);
        let max = self.params.len();
        if args.len() < self.required || args.len() > max {
            let expects = if self.required == max {
                format!("exactly {max}")
            } else if args.len() < self.required {
                format!("at least {}", self.required)
            } else {
                format!("at most {max}")
            };
            let s = if expects.ends_with(" 1") { "" } else { "s" };
            return Err(NativeError::throw(
                "ArgumentCountError",
                format!(
                    "{name}() expects {expects} argument{s}, {} given",
                    args.len()
                ),
            ));
        }
        args.iter()
            .enumerate()
            .map(|(i, arg)| {
                let arg = arg.read();
                Ok(match &*arg {
                    Value::Str(s) => s.as_bytes().to_vec(),
                    Value::Bytes(b) => b.clone(),
                    Value::Int(n) => n.to_string().into_bytes(),
                    Value::Float(f) => f.to_string().into_bytes(),
                    Value::Bool(b) => {
                        if *b {
                            b"1".to_vec()
                        } else {
                            Vec::new()
                        }
                    }
                    other => {
                        return Err(NativeError::throw(
                            "TypeError",
                            format!(
                                "{name}(): Argument #{} (${}) must be of type string, {} given",
                                i + 1,
                                self.params[i],
                                type_name(other)
                            ),
                        ));
                    }
                })
            })
            .collect()
    }

    /// The PHP function: the dispatcher's entry, under the real parameter list, so reflection shows the parameters
    /// and the sensitive one is marked `#[\SensitiveParameter]` when the module starts.
    fn function(
        &self,
        handler: impl Fn(&[Value]) -> Result<Value, NativeError> + 'static,
    ) -> FunctionBuilder<'static> {
        let name = format!("{NAMESPACE}{}", self.function);
        // `native::function` files the handler under the name and builds an entry for the dispatcher: the entry's
        // handler is the dispatcher, which finds the handler by the called function's name.
        let (entry, _) = native::function(&name, handler)
            .build()
            .expect("a native function's entry builds");
        let dispatch = entry.handler.expect("a native function has a handler");
        // SAFETY: the same function, typed as ext-php-rs names it: `zend_execute_data*` and `zval*` are
        // `ExecuteData` and `Zval`, and the calling convention is the same.
        let dispatch: FunctionHandler = unsafe { std::mem::transmute(dispatch) };
        let mut builder = FunctionBuilder::new(name, dispatch);
        for (i, param) in self.params.iter().enumerate() {
            if i == self.required {
                builder = builder.not_required();
            }
            let mut arg = Arg::new(*param, DataType::String);
            if Some(*param) == self.sensitive {
                arg = arg.sensitive();
            }
            if *param == "version" {
                arg = arg.default("\\SpeedySpec\\Secrets\\SecretVersion::CURRENT");
            }
            builder = builder.arg(arg);
        }
        builder.returns(DataType::Mixed, false, true)
    }
}

fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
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
    pub(crate) fn api(&self) -> Result<SecretsApi, SecretsError> {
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
    fn scope(&self, network: bool) -> Result<Scope, SecretsError> {
        let (network_id, blog) = self.current.current()?;
        Ok(if network {
            Scope::Network {
                network: network_id,
            }
        } else {
            Scope::Site {
                network: network_id,
                blog,
            }
        })
    }

    /// `set_secret( $name, $value )` and `set_network_secret()`.
    fn set(
        &self,
        network: bool,
        name: &[u8],
        value: Zeroizing<Vec<u8>>,
    ) -> Result<Value, SecretsError> {
        caps::require(network)?;
        let name = SecretName::new(&text(name))?;
        self.api()?
            .set(&self.scope(network)?, &name, &value, actor()?)?;
        Ok(Value::Bool(true))
    }

    /// `get_secret( $name, $version )` and `get_network_secret()`: a `Secret`, or `null`.
    fn get(&self, network: bool, name: &[u8], version: &[u8]) -> Result<Value, NativeError> {
        let found = (|| {
            let name = SecretName::new(&text(name))?;
            let version = match version {
                b"current" => SecretVersion::Current,
                b"previous" => SecretVersion::Previous,
                _ => {
                    return Err(SecretsError::Invalid(
                        "a version is SecretVersion::CURRENT or SecretVersion::PREVIOUS".into(),
                    ));
                }
            };
            self.api()?.get(&self.scope(network)?, &name, version)
        })();
        match found {
            Ok(None) => Ok(Value::Null),
            Ok(Some(secret)) => {
                let fingerprint = secret.fingerprint().to_owned();
                let value = Zeroizing::new(secret.reveal().to_vec());
                drop(secret);
                let object = PhpSecret::object(value, fingerprint)
                    .into_zval(false)
                    .map_err(|e| NativeError::throw("Error", e.to_string()))?;
                handoff(object)
            }
            Err(err) => answer(Err(err)),
        }
    }

    /// `delete_secret( $name )` and `delete_network_secret()`.
    fn delete(&self, network: bool, name: &[u8]) -> Result<Value, SecretsError> {
        caps::require(network)?;
        let name = SecretName::new(&text(name))?;
        Ok(Value::Bool(self.api()?.delete(
            &self.scope(network)?,
            &name,
            actor()?,
        )?))
    }

    /// Runs `each` over every scope this install holds: on a multisite, each site of the current network
    /// (`get_sites()`, switching to it with `switch_to_blog()`), else the current site; then the current network. A
    /// scope is reached only through the blog it belongs to, since the options storage serves the current blog only.
    /// A multisite without `get_sites()` or `switch_to_blog()` declared covers the current site only.
    fn walk(
        &self,
        mut each: impl FnMut(&Scope) -> Result<(), SecretsError>,
    ) -> Result<(), SecretsError> {
        let walk_sites = self.current.is_multisite()?
            && exists("get_sites")
            && exists("switch_to_blog")
            && exists("restore_current_blog");
        if walk_sites {
            let (network, _) = self.current.current()?;
            let query = Value::Array(vec![
                (Key::Str("fields".into()), Value::Str("ids".into())),
                (
                    Key::Str("network_id".into()),
                    Value::Int(i64::try_from(network).unwrap_or(0)),
                ),
                (Key::Str("number".into()), Value::Int(0)),
            ]);
            let ids = call_function("get_sites", &[query])?;
            let Value::Array(ids) = ids.read().into_owned() else {
                return Err(SecretsError::Storage(
                    "get_sites() must return an array".into(),
                ));
            };
            for (_, id) in ids {
                call_function("switch_to_blog", &[id])?;
                let done = self.scope(false).and_then(|scope| each(&scope));
                let restored = call_function("restore_current_blog", &[]);
                done?;
                restored?;
            }
        } else {
            each(&self.scope(false)?)?;
        }
        each(&self.scope(true)?)
    }

    /// `rotate_master_key()` and `retire_previous_secrets()`: `step` on every secret of every scope ([`Natives::walk`]),
    /// as `[$counted => n, 'failed' => n]`. Needs `speedyspec_manage_network_secrets`. A secret that fails (a master
    /// key the keyring no longer holds, a tampered record) is counted and the walk goes on; a scope whose names
    /// can't be listed counts once. A PHP exception (a storage twin's) stops the walk and is rethrown whole.
    fn each_secret(
        &self,
        counted: &str,
        step: impl Fn(&SecretsApi, &Scope, &SecretName) -> Result<bool, SecretsError>,
    ) -> Result<Value, SecretsError> {
        caps::require(true)?;
        let api = self.api()?;
        let (mut done, mut failed) = (0i64, 0i64);
        self.walk(|scope| {
            let names = match api.names(scope) {
                Ok(names) => names,
                Err(SecretsError::Hook(e)) => return Err(SecretsError::Hook(e)),
                Err(_) => {
                    failed += 1;
                    return Ok(());
                }
            };
            for name in names {
                match step(&api, scope, &name) {
                    Ok(true) => done += 1,
                    Ok(false) => {}
                    Err(SecretsError::Hook(e)) => return Err(SecretsError::Hook(e)),
                    Err(_) => failed += 1,
                }
            }
            Ok(())
        })?;
        Ok(Value::Array(vec![
            (Key::Str(counted.into()), Value::Int(done)),
            (Key::Str("failed".into()), Value::Int(failed)),
        ]))
    }

    /// `import_option( $option, $name )`: reads the option, sets the secret, and only then deletes the option, so
    /// any failure before the delete leaves the option as it was. A non-string option is refused untouched; a
    /// missing one is `secrets_not_found`.
    ///
    /// The set fires `speedyspec_secret_changed` before the option is deleted: a callback sees the secret stored
    /// and the option still there. A callback that throws keeps the option (the secret stays stored), since a
    /// storage twin's exception travels the same way and the option goes only once `set` returned cleanly.
    fn import_option(&self, option: &[u8], name: &[u8]) -> Result<Value, SecretsError> {
        caps::require(false)?;
        let option = text(option);
        let name = SecretName::new(&text(name))?;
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
        self.api()?
            .set(&self.scope(false)?, &name, &value, actor()?)?;
        let deleted = call_function("delete_option", &[Value::Str(option)])?;
        if !truthy(&deleted) {
            return Err(SecretsError::Storage(
                "the secret was stored, but the option could not be deleted".into(),
            ));
        }
        Ok(Value::Bool(true))
    }
}

const SET: Signature = Signature {
    function: "set_secret",
    params: &["name", "value"],
    sensitive: Some("value"),
    required: 2,
};
const SET_NETWORK: Signature = Signature {
    function: "set_network_secret",
    ..SET
};
const GET: Signature = Signature {
    function: "get_secret",
    params: &["name", "version"],
    sensitive: None,
    required: 1,
};
const GET_NETWORK: Signature = Signature {
    function: "get_network_secret",
    ..GET
};
const DELETE: Signature = Signature {
    function: "delete_secret",
    params: &["name"],
    sensitive: None,
    required: 1,
};
const DELETE_NETWORK: Signature = Signature {
    function: "delete_network_secret",
    ..DELETE
};
const ROTATE: Signature = Signature {
    function: "rotate_master_key",
    params: &[],
    sensitive: None,
    required: 0,
};
const RETIRE: Signature = Signature {
    function: "retire_previous_secrets",
    ..ROTATE
};
const IMPORT: Signature = Signature {
    function: "import_option",
    params: &["option", "name"],
    sensitive: None,
    required: 2,
};

pub(crate) fn functions(natives: &Rc<Natives>) -> Vec<FunctionBuilder<'static>> {
    let mut functions = Vec::new();
    for (signature, network) in [(SET, false), (SET_NETWORK, true)] {
        let n = natives.clone();
        let s = signature;
        functions.push(signature.function(move |args| {
            let mut a = s.strings(args)?;
            let value = Zeroizing::new(std::mem::take(&mut a[1]));
            answer(n.set(network, &a[0], value))
        }));
    }
    for (signature, network) in [(GET, false), (GET_NETWORK, true)] {
        let n = natives.clone();
        let s = signature;
        functions.push(signature.function(move |args| {
            let a = s.strings(args)?;
            let version = a.get(1).map_or(&b"current"[..], Vec::as_slice);
            n.get(network, &a[0], version)
        }));
    }
    for (signature, network) in [(DELETE, false), (DELETE_NETWORK, true)] {
        let n = natives.clone();
        let s = signature;
        functions.push(signature.function(move |args| {
            let a = s.strings(args)?;
            answer(n.delete(network, &a[0]))
        }));
    }
    let n = natives.clone();
    functions.push(IMPORT.function(move |args| {
        let a = IMPORT.strings(args)?;
        answer(n.import_option(&a[0], &a[1]))
    }));
    let n = natives.clone();
    functions.push(ROTATE.function(move |args| {
        ROTATE.strings(args)?;
        answer(n.each_secret("rotated", |api, scope, name| api.rotate_secret(scope, name)))
    }));
    let n = natives.clone();
    functions.push(RETIRE.function(move |args| {
        RETIRE.strings(args)?;
        answer(n.each_secret("retired", |api, scope, name| {
            api.retire_previous(scope, name)
        }))
    }));
    functions
}

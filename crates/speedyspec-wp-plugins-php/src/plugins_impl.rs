//! The driving ports for Rust callers (the admin's extension routes): [`NativePlugins`] answers [`Plugins`],
//! [`PluginCatalog`] and [`PluginState`] over the same domain objects the natives run, and
//! [`PhpLegacyPluginDeletion`] deletes through WordPress's own `delete_plugins()`, which is not ported yet.
//!
//! **The pending cell (ruling R19).** Every method runs inside [`pending::run`], as a native does: an infallible port
//! that met a throw keeps it, and the method reports that throw (it happened first) coded as
//! [`PHP_ERROR_CODE`] (a PHP `Error`, a fatal error or an `exit`) or [`PHP_EXCEPTION_CODE`] (any other throwable).
//!
//! **What a plain-value method swallows.** [`Plugins::all`], [`Plugins::in_folder`], [`Plugins::data`],
//! [`Plugins::is_active`], [`Plugins::is_active_for_network`], [`Plugins::is_network_only`],
//! [`Plugins::deactivate`], [`Plugins::clean_cache`], [`Plugins::files`], [`Plugins::editable_extensions`],
//! [`PluginCatalog::dropin_table`] and [`PluginState::error`] have no error to return, so a throw from a hook
//! callback inside them is dropped: the method answers what it has (nothing written after the throw, as WordPress
//! stops there) or its neutral answer (an empty list, `false`, the file's empty header, `None`). An `exit` or a
//! fatal error inside one leaves PHP unwinding, which the caller's guard reads from PHP's state.
//!
//! Patterns: Facade (one driving port over the catalog, state and activation), Adapter ([`PhpLegacyPluginDeletion`]
//! over `delete_plugins()`).

use std::cell::RefCell;
use std::path::Path;
use std::rc::Rc;

use speedyspec_php::native::NativeError;
use speedyspec_php_ext::{Key, Value};
use speedyspec_php_serialize::{PhpValue, from_hook_value};
use speedyspec_wp_filesystem_contracts::{ConnectionType, Resolved as Credentials};
use speedyspec_wp_plugins::{Activation, ActivationError, Catalog, State};
use speedyspec_wp_plugins_contracts::{
    DeleteOutcome, Dropin, LegacyPluginDeletion, PHP_ERROR_CODE, PHP_EXCEPTION_CODE, PluginCatalog,
    PluginCode, PluginData, PluginEnvironment, PluginError, PluginFile, PluginState, Plugins,
};

use crate::adapters::{call, failure_message, is_php_error, pending, str_arg, text_of};
use crate::code_adapter::code_plugin_error;
use crate::codec::rethrow;

/// A throw kept in the pending cell (or a native's own failure), coded as the driving ports report a throw.
pub(crate) fn native_plugin_error(error: NativeError) -> PluginError {
    let (is_error, message) = match &error {
        NativeError::Rethrow(thrown) => {
            let message = Value::Array(vec![
                (Key::Int(0), thrown.clone()),
                (Key::Int(1), str_arg("getMessage")),
            ]);
            let message = speedyspec_php::call_catching(&message, &[])
                .map(|v| text_of(&v))
                .unwrap_or_default();
            (is_php_error(thrown), message)
        }
        NativeError::Throw { class, message } => {
            let is_error = matches!(
                call(
                    "is_a",
                    &[str_arg(class), str_arg("Error"), Value::Bool(true)]
                ),
                Ok(Value::Bool(true))
            );
            (is_error, message.clone())
        }
        NativeError::Silent => (true, String::new()),
    };
    PluginError {
        code: if is_error {
            PHP_ERROR_CODE
        } else {
            PHP_EXCEPTION_CODE
        }
        .to_owned(),
        message,
        data: PhpValue::Null,
    }
}

/// A `WP_Error` object as [`PluginError`]: its first code, message and data, read through its own getters.
pub(crate) fn wp_error_object(object: &Value) -> PluginError {
    let get = |method: &str| {
        let callable = Value::Array(vec![
            (Key::Int(0), object.clone()),
            (Key::Int(1), str_arg(method)),
        ]);
        speedyspec_php::call_catching(&callable, &[])
    };
    let read = || -> Result<PluginError, speedyspec_php::CallFailure> {
        Ok(PluginError {
            code: text_of(&get("get_error_code")?),
            message: text_of(&get("get_error_message")?),
            data: from_hook_value(&get("get_error_data")?).unwrap_or(PhpValue::Null),
        })
    };
    read().unwrap_or_else(|failure| native_plugin_error(rethrow(failure)))
}

/// Runs one method inside the pending cell: a kept throw wins over the method's answer, as it happened first.
fn run<T>(method: impl FnOnce() -> Result<T, PluginError>) -> Result<T, PluginError> {
    match pending::run(|| Ok::<_, NativeError>(method())) {
        Ok(answer) => answer,
        Err(kept) => Err(native_plugin_error(kept)),
    }
}

/// [`run`] for a method with no error to return: the failure is swallowed and `fallback` answers.
fn swallow<T>(fallback: T, method: impl FnOnce() -> Result<T, PluginError>) -> T {
    run(method).unwrap_or(fallback)
}

/// The driving ports over the domain the natives run.
pub struct NativePlugins {
    pub(crate) catalog: Rc<Catalog>,
    pub(crate) state: Rc<State>,
    pub(crate) activation: Rc<Activation>,
    pub(crate) deletion: Rc<dyn LegacyPluginDeletion>,
    pub(crate) code: Rc<dyn PluginCode>,
    pub(crate) env: Rc<dyn PluginEnvironment>,
}

impl NativePlugins {
    /// An activation or resume failure, coded as the driving ports report it.
    fn activation_error(&self, error: ActivationError) -> PluginError {
        match error {
            ActivationError::WpError(object) => wp_error_object(&object),
            ActivationError::Thrown(thrown) => self.activation.plugin_error(&thrown),
            ActivationError::Code(failure) => code_plugin_error(&failure),
        }
    }

    fn state_bool(
        &self,
        file: &PluginFile,
        read: impl FnOnce(&State, &str) -> Result<bool, speedyspec_wp_plugins::StateError>,
    ) -> bool {
        swallow(false, || {
            read(&self.state, file.as_str()).map_err(|e| self.state.plugin_error(&e))
        })
    }
}

impl Plugins for NativePlugins {
    fn all(&self) -> Vec<PluginData> {
        self.in_folder("")
    }

    fn in_folder(&self, folder: &str) -> Vec<PluginData> {
        swallow(Vec::new(), || {
            self.catalog
                .plugins(folder)
                .map_err(|e| self.catalog.plugin_error(&e))
        })
    }

    fn data(&self, file: &PluginFile) -> PluginData {
        let empty = PluginData {
            file: file.as_str().to_owned(),
            ..PluginData::default()
        };
        swallow(empty, || {
            let path = self.env.dirs().plugins.join(file.as_str());
            self.catalog
                .data(Path::new(&path), true, true)
                .map(|headers| headers.to_plugin_data(file.as_str()))
                .map_err(|e| self.catalog.plugin_error(&e))
        })
    }

    /// `validate_plugin()`, its `WP_Error` constructed as RC2 constructs it (so `wp_error_added` fires).
    fn validate(&self, file: &str) -> Result<PluginFile, PluginError> {
        run(|| match self.state.validate(file) {
            Err(thrown) => Err(self.state.plugin_error(&thrown)),
            Ok(Ok(file)) => Ok(file),
            Ok(Err(error)) => match crate::reads_native::wp_error(&error) {
                Ok(_) => Err(error),
                Err(thrown) => Err(native_plugin_error(thrown)),
            },
        })
    }

    fn is_active(&self, file: &PluginFile) -> bool {
        self.state_bool(file, State::is_active)
    }

    fn is_active_for_network(&self, file: &PluginFile) -> bool {
        self.state_bool(file, State::is_active_for_network)
    }

    fn is_network_only(&self, file: &PluginFile) -> bool {
        self.state_bool(file, State::is_network_only)
    }

    /// `activate_plugin( $file, '', $network_wide )`. The plugin code's failure is coded by its kind; for a fatal
    /// error or an `exit` the caller's guard reads PHP's state.
    fn activate(&self, file: &PluginFile, network_wide: bool) -> Result<(), PluginError> {
        run(|| {
            self.activation
                .activate(file.as_str(), "", network_wide, false)
                .map_err(|e| self.activation_error(e))
        })
    }

    /// `deactivate_plugins( $files, false, $network_wide )`; a throw is swallowed (see the module).
    fn deactivate(&self, files: &[PluginFile], network_wide: Option<bool>) {
        let files: Vec<String> = files.iter().map(|f| f.as_str().to_owned()).collect();
        swallow((), || {
            self.activation.deactivate(&files, false, network_wide)
        });
    }

    /// `plugin_sandbox_scrape()` with its output dropped (the capture is closed again, where RC2's admin screen
    /// leaves its buffer to the page), then `resume_plugin( $file )`. A failed load returns at once, the capture
    /// left open, as WordPress stops there.
    fn resume(&self, file: &PluginFile) -> Result<(), PluginError> {
        run(|| {
            self.code.start_capture();
            self.code
                .scrape(file)
                .map_err(|failure| code_plugin_error(&failure))?;
            self.code.finish_capture();
            self.activation
                .resume(file.as_str(), "")
                .map_err(|e| self.activation_error(e))
        })
    }

    fn delete(&self, files: &[PluginFile], credentials: &Credentials) -> DeleteOutcome {
        run(|| Ok(self.deletion.delete(files, credentials))).unwrap_or_else(DeleteOutcome::Error)
    }

    fn clean_cache(&self, clear_update_cache: bool) {
        swallow((), || {
            self.catalog
                .clean_cache(clear_update_cache)
                .map_err(|e| self.catalog.plugin_error(&e))
        });
    }

    fn files(&self, plugin: &PluginFile) -> Vec<String> {
        swallow(Vec::new(), || {
            self.catalog
                .files(plugin)
                .map_err(|e| self.catalog.plugin_error(&e))
        })
    }

    fn editable_extensions(&self, plugin: &PluginFile) -> Vec<String> {
        swallow(Vec::new(), || {
            self.catalog
                .editable_extensions(plugin)
                .map(|types| {
                    types
                        .into_iter()
                        .map(|(_, v)| {
                            String::from_utf8_lossy(
                                &speedyspec_php_serialize::semantics::to_php_string(&v),
                            )
                            .into_owned()
                        })
                        .collect()
                })
                .map_err(|e| self.catalog.plugin_error(&e))
        })
    }
}

impl PluginCatalog for NativePlugins {
    fn must_use(&self) -> Result<Vec<PluginData>, PluginError> {
        run(|| self.catalog.must_use())
    }

    fn dropins(&self) -> Result<Vec<PluginData>, PluginError> {
        run(|| self.catalog.dropins())
    }

    fn dropin_table(&self) -> Vec<Dropin> {
        swallow(Vec::new(), || Ok(self.catalog.dropin_table()))
    }
}

impl PluginState for NativePlugins {
    fn validate_requirements(&self, file: &PluginFile) -> Result<(), PluginError> {
        run(|| PluginState::validate_requirements(&*self.state, file))
    }

    fn validate_active(&self) -> Result<Vec<(String, PluginError)>, PluginError> {
        run(|| PluginState::validate_active(&*self.state))
    }

    /// `is_plugin_paused()` in RC2's order (the global's `isset()`, then `is_plugin_active()`, then the key test),
    /// as the native runs it.
    fn is_paused(&self, file: &str) -> Result<bool, PluginError> {
        match crate::reads_native::is_plugin_paused(&[str_arg(file)]) {
            Ok(Value::Bool(paused)) => Ok(paused),
            Ok(_) => Ok(false),
            Err(thrown) => Err(native_plugin_error(thrown)),
        }
    }

    fn error(&self, file: &str) -> Option<PhpValue> {
        swallow(None, || Ok(self.state.error(file)))
    }
}

thread_local! {
    /// What the `request_filesystem_credentials` filter answers while [`PhpLegacyPluginDeletion`] runs.
    static CREDENTIALS: RefCell<Option<Value>> = const { RefCell::new(None) };
}

/// The native behind the temporary `request_filesystem_credentials` filter: the credentials the caller resolved
/// (`true` for the direct method), or the value filtered when none are set.
pub(crate) fn credentials_answer(args: &[Value]) -> Result<Value, NativeError> {
    Ok(CREDENTIALS
        .with(|c| c.borrow().clone())
        .unwrap_or_else(|| args.first().cloned().unwrap_or(Value::Null)))
}

/// The filter's callback, by its PHP name.
const CREDENTIALS_CALLBACK: &str = "SpeedySpec\\WpPlugins\\Native\\credentials_answer";

/// The credentials as `request_filesystem_credentials()` returns them: `true` for the direct method, else the
/// array `WP_Filesystem()` reads.
pub(crate) fn credentials_value(credentials: &Credentials) -> Value {
    let Credentials::Credentials(c) = credentials else {
        return Value::Bool(true);
    };
    let connection_type = match c.connection_type {
        ConnectionType::Ftp => "ftp",
        ConnectionType::Ftps => "ftps",
        ConnectionType::Ssh => "ssh",
    };
    let mut entries = vec![
        (Key::Str("hostname".into()), str_arg(&c.hostname)),
        (Key::Str("username".into()), str_arg(&c.username)),
        (Key::Str("password".into()), str_arg(c.password.as_str())),
        (
            Key::Str("public_key".into()),
            str_arg(c.public_key.as_str()),
        ),
        (
            Key::Str("private_key".into()),
            str_arg(c.private_key.as_str()),
        ),
        (Key::Str("connection_type".into()), str_arg(connection_type)),
    ];
    if let Some(port) = c.port {
        entries.push((Key::Str("port".into()), Value::Int(i64::from(port))));
    }
    Value::Array(entries)
}

/// `delete_plugins()` as WordPress declares it (not ported yet), its `request_filesystem_credentials` call answered
/// with the caller's credentials through a filter added at the last priority for the call and removed after.
pub struct PhpLegacyPluginDeletion;

impl LegacyPluginDeletion for PhpLegacyPluginDeletion {
    fn delete(&self, files: &[PluginFile], credentials: &Credentials) -> DeleteOutcome {
        let filter = [
            str_arg("request_filesystem_credentials"),
            str_arg(CREDENTIALS_CALLBACK),
            Value::Int(i64::MAX),
        ];
        CREDENTIALS.with(|c| *c.borrow_mut() = Some(credentials_value(credentials)));
        let added = call("add_filter", &filter);
        let files = Value::Array(
            (0i64..)
                .zip(files)
                .map(|(i, f)| (Key::Int(i), str_arg(f.as_str())))
                .collect(),
        );
        let result = added.and_then(|_| call("delete_plugins", &[files]));
        CREDENTIALS.with(|c| *c.borrow_mut() = None);
        // The filter is removed even after a throw; an unwinding PHP refuses the call, which changes nothing.
        let _ = call("remove_filter", &filter);
        match result {
            Ok(Value::Bool(true)) => DeleteOutcome::Deleted,
            Ok(Value::Bool(false)) => DeleteOutcome::Failed,
            Ok(Value::Null) => DeleteOutcome::CredentialsNeeded,
            Ok(other) => DeleteOutcome::Error(wp_error_object(&other)),
            Err(failure) => {
                let message = failure_message(&failure);
                let mut error = native_plugin_error(rethrow(failure));
                if error.message.is_empty() {
                    error.message = message;
                }
                DeleteOutcome::Error(error)
            }
        }
    }
}

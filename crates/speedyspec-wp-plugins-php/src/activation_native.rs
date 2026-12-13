//! The admin's plugin activation (wp-admin/includes/plugin.php, WordPress 7.2-RC2), native over
//! `speedyspec-wp-plugins`' [`Activation`](speedyspec_wp_plugins::Activation): `activate_plugin()`,
//! `activate_plugins()`, `deactivate_plugins()`, `validate_active_plugins()`, `resume_plugin()` and
//! `plugin_sandbox_scrape()`.
//!
//! Each native runs inside [`pending::run`], so a throw an infallible port kept is rethrown once the domain returns
//! (and, through [`crate::code_adapter`], no plugin code runs after it). What leaves the domain goes back to PHP as
//! RC2 hands it: a `WP_Error` object as that same object, a throw as the same thrown object
//! ([`state_error`]), and the plugin code's failure as its thrown object, or nothing while PHP unwinds from an
//! `exit` or a fatal error ([`code_error`]).
//!
//! Patterns: Facade (one native per WordPress function over the domain), Adapter (PHP values to the domain's).

use speedyspec_php::native::NativeError;
use speedyspec_php_ext::{Key, Value};
use speedyspec_php_serialize::{PhpKey, PhpValue, from_hook_value};
use speedyspec_wp_plugins::ActivationError;
use speedyspec_wp_plugins_contracts::PluginFile;

use crate::adapters::pending;
use crate::code_adapter::code_error;
use crate::codec::{arg, php_string, string_key, truthy};
use crate::reads_native::state_error;
use crate::shared;

/// A string argument (lossily, when it is not UTF-8), `default` when it was not passed.
fn text_or(args: &[Value], i: usize, default: &str) -> Result<String, NativeError> {
    if args.len() <= i {
        return Ok(default.to_owned());
    }
    Ok(String::from_utf8_lossy(&php_string(&arg(args, i))?).into_owned())
}

/// A boolean argument with its default when it was not passed.
fn flag(args: &[Value], i: usize, default: bool) -> bool {
    if args.len() > i {
        truthy(&arg(args, i))
    } else {
        default
    }
}

/// What PHP gets back for a failed activation or resume: the `WP_Error` object as the answer, anything else thrown.
fn answer(result: Result<(), ActivationError>, done: Value) -> Result<Value, NativeError> {
    match result {
        Ok(()) => Ok(done),
        Err(ActivationError::WpError(object)) => Ok(object),
        Err(ActivationError::Thrown(thrown)) => Err(state_error(thrown)),
        Err(ActivationError::Code(failure)) => Err(code_error(&failure)),
    }
}

/// `activate_plugin( $plugin, $redirect = '', $network_wide = false, $silent = false )`: `null`, or the `WP_Error`.
pub(crate) fn activate_plugin(args: &[Value]) -> Result<Value, NativeError> {
    pending::run(|| {
        let plugin = text_or(args, 0, "")?;
        let redirect = text_or(args, 1, "")?;
        let shared = shared()?;
        let result = shared.activation.activate(
            &plugin,
            &redirect,
            flag(args, 2, false),
            flag(args, 3, false),
        );
        answer(result, Value::Null)
    })
}

/// `activate_plugins( $plugins, $redirect = '', $network_wide = false, $silent = false )`: `true`, or the
/// `plugins_invalid` `WP_Error`. A non-array `$plugins` is one plugin (`$plugins = array( $plugins )`).
pub(crate) fn activate_plugins(args: &[Value]) -> Result<Value, NativeError> {
    pending::run(|| {
        let plugins = match arg(args, 0) {
            Value::Array(items) => items
                .iter()
                .map(|(_, v)| php_string(v).map(|b| String::from_utf8_lossy(&b).into_owned()))
                .collect::<Result<Vec<_>, _>>()?,
            other => vec![String::from_utf8_lossy(&php_string(&other)?).into_owned()],
        };
        let redirect = text_or(args, 1, "")?;
        let shared = shared()?;
        let result = shared.activation.activate_many(
            &plugins,
            &redirect,
            flag(args, 2, false),
            flag(args, 3, false),
        );
        answer(result, Value::Bool(true))
    })
}

/// `$network_wide` as `deactivate_plugins()` tests it: `true` and `false` strictly, anything else (`null`, its
/// default) as neither.
fn network_wide(value: &Value) -> Option<bool> {
    match value {
        Value::Bool(b) => Some(*b),
        _ => None,
    }
}

/// `deactivate_plugins( $plugins, $silent = false, $network_wide = null )`.
pub(crate) fn deactivate_plugins(args: &[Value]) -> Result<Value, NativeError> {
    pending::run(|| {
        let plugins = from_hook_value(&arg(args, 0)).unwrap_or(PhpValue::Null);
        let shared = shared()?;
        shared
            .state
            .deactivate(&plugins, flag(args, 1, false), network_wide(&arg(args, 2)))
            .map_err(state_error)?;
        Ok(Value::Null)
    })
}

/// `validate_active_plugins()`: each invalid plugin's `WP_Error` object, as `validate_plugin()` built it, under its
/// path.
pub(crate) fn validate_active_plugins(_args: &[Value]) -> Result<Value, NativeError> {
    pending::run(|| {
        let invalid = shared()?.state.validate_active().map_err(state_error)?;
        Ok(Value::Array(
            invalid
                .into_iter()
                .map(|(key, invalid)| {
                    let key = match key {
                        PhpKey::Int(i) => Key::Int(i),
                        PhpKey::Str(bytes) => string_key(&bytes),
                    };
                    (key, invalid.object)
                })
                .collect(),
        ))
    })
}

/// `resume_plugin( $plugin, $redirect = '' )`: `true`, or the `could_not_resume_plugin` `WP_Error`.
pub(crate) fn resume_plugin(args: &[Value]) -> Result<Value, NativeError> {
    pending::run(|| {
        let plugin = text_or(args, 0, "")?;
        let redirect = text_or(args, 1, "")?;
        let result = shared()?.activation.resume(&plugin, &redirect);
        answer(result, Value::Bool(true))
    })
}

/// `plugin_sandbox_scrape( $plugin )`: loads the plugin with `WP_SANDBOX_SCRAPING` defined.
pub(crate) fn plugin_sandbox_scrape(args: &[Value]) -> Result<Value, NativeError> {
    pending::run(|| {
        let plugin = text_or(args, 0, "")?;
        shared()?
            .code
            .scrape(&PluginFile::from_validated(plugin))
            .map_err(|failure| code_error(&failure))?;
        Ok(Value::Null)
    })
}

//! [`PhpPluginCode`]: the gateway through which plugin PHP runs (`plugin_sandbox_scrape()`, the activation hooks and
//! the output buffer `activate_plugin()` opens around them), and how its failures leave Rust: [`code_failure`]
//! classifies a failed PHP call as the admin's extension routes do (`thrown_error()` in speedyspec-admin-php), and
//! [`code_error`] and [`code_plugin_error`] hand it back to a PHP caller (the same thrown object, or nothing while PHP
//! unwinds) or to a Rust one (coded as the driving ports report a throw).
//!
//! **No plugin code after a kept throw** is the rule of the gateway the domain reaches,
//! [`crate::container_port::ContainerPort`]: it holds for this adapter and for any gateway PHP binds at
//! `PLUGIN_CODE`.
//!
//! Patterns: Gateway (the one way plugin PHP runs), Adapter (PHP failures to [`CodeFailure`]).

use std::rc::Rc;

use speedyspec_php::native::NativeError;
use speedyspec_php::{CallFailure, PhpError};
use speedyspec_php_ext::Value;
use speedyspec_php_serialize::{PhpValue, to_hook_value};
use speedyspec_wp_plugins_contracts::{
    CodeFailure, CodeFailureKind, PHP_ERROR_CODE, PHP_EXCEPTION_CODE, PluginCode, PluginError,
    PluginFile,
};

use crate::adapters::{call, call_or_keep, failure_message, is_php_error, str_arg};
use crate::codec::{bytes_value, php_string};

/// `include_once WP_PLUGIN_DIR . '/' . $plugin;` inside a function whose parameter is `$plugin`, as
/// `plugin_sandbox_scrape()` includes the file: the plugin's top-level variables are that function's locals, and
/// `$plugin` is in its scope.
const INCLUDE: &str =
    "return static function ($plugin) { include_once WP_PLUGIN_DIR . '/' . $plugin; };";

/// How a failed PHP call ended, as [`CodeFailure`], classified as the admin's `thrown_error()` classifies it: an
/// uncaught throwable is [`CodeFailureKind::Error`] when its object is an `Error` and [`CodeFailureKind::Exception`]
/// otherwise (also when the object did not come back), the object kept; an `exit` is [`CodeFailureKind::Exit`];
/// anything else a fatal error, [`CodeFailureKind::Fatal`].
pub(crate) fn code_failure(failure: CallFailure) -> CodeFailure {
    let message = failure_message(&failure);
    match failure.error {
        PhpError::Exception { .. } => CodeFailure {
            kind: if failure.exception.as_ref().is_some_and(is_php_error) {
                CodeFailureKind::Error
            } else {
                CodeFailureKind::Exception
            },
            message,
            exception: failure
                .exception
                .map(|e| Rc::new(e) as Rc<dyn std::any::Any>),
        },
        PhpError::Exit(_) => CodeFailure {
            kind: CodeFailureKind::Exit,
            message: String::new(),
            exception: None,
        },
        _ => CodeFailure {
            kind: CodeFailureKind::Fatal,
            message,
            exception: None,
        },
    }
}

/// What a PHP caller sees of a code failure: the thrown object again; a new `Exception` or `Error` with its message
/// when the object did not come back; nothing while PHP unwinds (an `exit` or a fatal error).
pub(crate) fn code_error(failure: &CodeFailure) -> NativeError {
    if let Some(thrown) = failure
        .exception
        .as_ref()
        .and_then(|e| e.downcast_ref::<Value>())
    {
        return NativeError::Rethrow(thrown.clone());
    }
    match failure.kind {
        CodeFailureKind::Exception => NativeError::throw("Exception", failure.message.clone()),
        CodeFailureKind::Error => NativeError::throw("Error", failure.message.clone()),
        CodeFailureKind::Fatal | CodeFailureKind::Exit => NativeError::Silent,
    }
}

/// A code failure as the driving ports report a throw: an `Error` (and a fatal error or an `exit`, which PHP ends the
/// request on, as the admin's `thrown_error()` leaves them to the guard) is [`PHP_ERROR_CODE`], any other throwable
/// [`PHP_EXCEPTION_CODE`].
pub(crate) fn code_plugin_error(failure: &CodeFailure) -> PluginError {
    PluginError {
        code: match failure.kind {
            CodeFailureKind::Exception => PHP_EXCEPTION_CODE,
            CodeFailureKind::Error | CodeFailureKind::Fatal | CodeFailureKind::Exit => {
                PHP_ERROR_CODE
            }
        }
        .to_owned(),
        message: failure.message.clone(),
        data: PhpValue::Null,
    }
}

/// A PHP string's bytes.
fn bytes_of(value: &Value) -> Vec<u8> {
    match value {
        Value::Str(s) => s.clone().into_bytes(),
        Value::Bytes(b) => b.clone(),
        _ => Vec::new(),
    }
}

/// The plugin code gateway over PHP's output buffers, `define()`, the native `wp_register_plugin_realpath()`,
/// `include_once` and `do_action()`.
pub struct PhpPluginCode;

impl PluginCode for PhpPluginCode {
    fn start_capture(&self) {
        call_or_keep("ob_start", &[]);
    }

    fn finish_capture(&self) -> Vec<u8> {
        // if ( ob_get_length() > 0 ) { $output = ob_get_clean(); … } ob_end_clean();
        let length = call_or_keep("ob_get_length", &[]);
        if matches!(length, Some(Value::Int(n)) if n > 0) {
            return call_or_keep("ob_get_clean", &[])
                .map(|v| bytes_of(&v))
                .unwrap_or_default();
        }
        call_or_keep("ob_end_clean", &[]);
        Vec::new()
    }

    fn discard_capture(&self) {
        call_or_keep("ob_clean", &[]);
    }

    fn scrape(&self, file: &PluginFile) -> Result<(), CodeFailure> {
        // if ( ! defined( 'WP_SANDBOX_SCRAPING' ) ) define( 'WP_SANDBOX_SCRAPING', true );
        let constant = str_arg("WP_SANDBOX_SCRAPING");
        let defined = call("defined", std::slice::from_ref(&constant)).map_err(code_failure)?;
        if !matches!(defined, Value::Bool(true)) {
            call("define", &[constant, Value::Bool(true)]).map_err(code_failure)?;
        }
        // wp_register_plugin_realpath( WP_PLUGIN_DIR . '/' . $plugin );
        let dir = call("constant", &[str_arg("WP_PLUGIN_DIR")]).map_err(code_failure)?;
        let mut path = php_string(&dir).map_err(|e| CodeFailure {
            kind: CodeFailureKind::Fatal,
            message: format!("{e:?}"),
            exception: None,
        })?;
        path.push(b'/');
        path.extend_from_slice(file.as_str().as_bytes());
        call("wp_register_plugin_realpath", &[bytes_value(path)]).map_err(code_failure)?;
        // include_once WP_PLUGIN_DIR . '/' . $plugin;
        let include =
            speedyspec_php::eval("speedyspec://wp-plugins-scrape", INCLUDE).map_err(|e| {
                CodeFailure {
                    kind: CodeFailureKind::Fatal,
                    message: e.to_string(),
                    exception: None,
                }
            })?;
        speedyspec_php::call_catching(&include, &[str_arg(file.as_str())])
            .map(drop)
            .map_err(code_failure)
    }

    fn fire(&self, hook: &str, args: Vec<PhpValue>) -> Result<(), CodeFailure> {
        let mut call_args = Vec::with_capacity(args.len() + 1);
        call_args.push(str_arg(hook));
        call_args.extend(args.iter().map(to_hook_value));
        call("do_action", &call_args)
            .map(drop)
            .map_err(code_failure)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn failure(error: PhpError, exception: Option<Value>) -> CallFailure {
        CallFailure { error, exception }
    }

    #[test]
    fn exit_and_fatal_keep_no_object_and_code_as_an_error() {
        let exit = code_failure(failure(PhpError::Exit(0), None));
        assert_eq!(exit.kind, CodeFailureKind::Exit);
        assert!(exit.exception.is_none());
        assert_eq!(code_error(&exit), NativeError::Silent);
        assert_eq!(code_plugin_error(&exit).code, PHP_ERROR_CODE);

        let fatal = code_failure(failure(
            PhpError::Fatal {
                message: "Allowed memory size exhausted".into(),
                file: "x.php".into(),
                line: 3,
            },
            None,
        ));
        assert_eq!(fatal.kind, CodeFailureKind::Fatal);
        assert_eq!(code_error(&fatal), NativeError::Silent);
        assert_eq!(code_plugin_error(&fatal).code, PHP_ERROR_CODE);
    }

    /// As `thrown_error` classifies it: an uncaught throwable whose object did not come back is an exception (only an
    /// object that is an `Error` makes it one), not a fatal error.
    #[test]
    fn an_exception_without_its_object_is_an_exception() {
        let thrown = code_failure(failure(
            PhpError::Exception {
                class: "RuntimeException".into(),
                message: "lost".into(),
                file: "x.php".into(),
                line: 3,
            },
            None,
        ));
        assert_eq!(thrown.kind, CodeFailureKind::Exception);
        assert_eq!(thrown.message, "lost");
        assert_eq!(code_plugin_error(&thrown).code, PHP_EXCEPTION_CODE);
        assert_eq!(code_error(&thrown), NativeError::throw("Exception", "lost"));
    }

    #[test]
    fn a_thrown_object_is_rethrown_as_itself() {
        let thrown = Value::Str("the thrown object".into());
        let exception = CodeFailure {
            kind: CodeFailureKind::Exception,
            message: "no".into(),
            exception: Some(Rc::new(thrown.clone())),
        };
        assert_eq!(code_error(&exception), NativeError::Rethrow(thrown));
        let reported = code_plugin_error(&exception);
        assert_eq!(
            (reported.code.as_str(), reported.message.as_str()),
            (PHP_EXCEPTION_CODE, "no")
        );
    }
}

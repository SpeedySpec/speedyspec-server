//! PHP adapters for the domain's locale ports: switching effects run WordPress's loaders and fire WordPress's
//! actions; errors keep the PHP exception they came from, so the native function rethrows it unchanged.

use std::fmt;
use std::rc::Rc;

use speedyspec_hooks::Value;
use speedyspec_php::native::NativeError;
use speedyspec_wp_i18n::{I18nApi, I18nError};
use speedyspec_wp_i18n_contracts::{
    PhpValue, PortError, SwitchEffects, TextDomainDirectories, TextDomainRegistry,
};

/// A PHP call that failed, with the exception object PHP threw (when it threw one).
#[derive(Debug)]
pub(crate) struct PhpFailure {
    message: String,
    exception: Option<Value>,
}

impl fmt::Display for PhpFailure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for PhpFailure {}

/// Calls a PHP function by name, as WordPress code would call it.
pub(crate) fn call(function: &str, args: &[Value]) -> Result<Value, PortError> {
    speedyspec_php::call_catching(&Value::Str(function.to_owned()), args).map_err(|f| {
        PortError(Box::new(PhpFailure {
            message: f.error.to_string(),
            exception: f.exception,
        }))
    })
}

/// The PHP error a failed native call raises: the original exception when there is one.
pub(crate) fn native_error(err: I18nError) -> NativeError {
    match err {
        I18nError::Hook(h) => {
            if let Some(exception) = h.payload.as_ref().and_then(|p| p.downcast_ref::<Value>()) {
                return NativeError::Rethrow(exception.clone());
            }
            NativeError::throw("Error", h.message)
        }
        I18nError::Port(p) => match p.0.downcast_ref::<PhpFailure>() {
            Some(PhpFailure {
                exception: Some(e), ..
            }) => NativeError::Rethrow(e.clone()),
            _ => NativeError::throw("Error", p.to_string()),
        },
        I18nError::Plural(e) => NativeError::throw(e.php_class(), e.to_string()),
        I18nError::Type(m) => NativeError::throw("TypeError", m),
    }
}

/// `WP_Locale_Switcher`'s effects in a PHP request.
pub(crate) struct PhpSwitchEffects {
    pub api: Rc<I18nApi>,
}

fn hook(e: I18nError) -> PortError {
    PortError(Box::new(HookFailure(e)))
}

/// A hook failure carried through the port, unwrapped again by [`port_error`].
#[derive(Debug)]
pub(crate) struct HookFailure(pub I18nError);

impl fmt::Display for HookFailure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(f)
    }
}

impl std::error::Error for HookFailure {}

/// A port error as the native function raises it.
pub(crate) fn port_error(err: PortError) -> NativeError {
    match err.0.downcast::<HookFailure>() {
        Ok(h) => native_error(h.0),
        Err(other) => native_error(I18nError::Port(PortError(other))),
    }
}

impl SwitchEffects for PhpSwitchEffects {
    fn determine_locale(&self) -> Result<PhpValue, PortError> {
        call("determine_locale", &[])
    }

    fn user_locale(&self, user: &PhpValue) -> Result<PhpValue, PortError> {
        call("get_user_locale", std::slice::from_ref(user))
    }

    fn change_locale(&self, locale: &PhpValue) -> Result<(), PortError> {
        call(
            "SpeedySpec\\WpI18n\\switcher_change_locale",
            std::slice::from_ref(locale),
        )?;
        self.api
            .action("change_locale", vec![locale.clone()])
            .map_err(hook)
    }

    fn switched(&self, locale: &PhpValue, user: &PhpValue) -> Result<(), PortError> {
        self.api
            .action("switch_locale", vec![locale.clone(), user.clone()])
            .map_err(hook)
    }

    fn restored(&self, locale: &PhpValue, previous: &PhpValue) -> Result<(), PortError> {
        self.api
            .action(
                "restore_previous_locale",
                vec![locale.clone(), previous.clone()],
            )
            .map_err(hook)
    }
}

/// A PHP value as PHP's string conversion gives it, for the scalar values these ports read.
pub(crate) fn php_string(v: &Value) -> String {
    match v {
        Value::Str(s) => s.clone(),
        Value::Bytes(b) => String::from_utf8_lossy(b).into_owned(),
        Value::Int(n) => n.to_string(),
        Value::Float(f) => f.to_string(),
        Value::Bool(true) => "1".into(),
        _ => String::new(),
    }
}

/// Calls `$object->$method( ...$args )` through PHP dispatch, so a subclass's override runs.
pub(crate) fn call_method(
    object: &Value,
    method: &str,
    args: &[Value],
) -> Result<Value, PortError> {
    speedyspec_php::call_catching(&crate::registry::method_callable(object, method), args).map_err(
        |f| {
            PortError(Box::new(PhpFailure {
                message: f.error.to_string(),
                exception: f.exception,
            }))
        },
    )
}

/// `$wp_textdomain_registry->$method( ...$args )`, as WordPress code calls it.
fn registry_call(method: &str, args: &[Value]) -> Result<Value, PortError> {
    let registry = speedyspec_php::global("wp_textdomain_registry").unwrap_or(Value::Null);
    call_method(&registry, method, args)
}

/// A directory as `get()` answers it: `false` (or null) is none.
fn directory_of(v: Value) -> Option<String> {
    match v {
        Value::Bool(false) | Value::Null => None,
        other => Some(php_string(&other)),
    }
}

/// `$wp_textdomain_registry` in a PHP request, for Rust callers: each call is the object's own method, by dispatch.
pub struct PhpTextDomainRegistry;

impl TextDomainRegistry for PhpTextDomainRegistry {
    fn get(&self, domain: &str, locale: &str) -> Result<Option<String>, PortError> {
        registry_call(
            "get",
            &[Value::Str(domain.to_owned()), Value::Str(locale.to_owned())],
        )
        .map(directory_of)
    }

    fn has(&self, domain: &str) -> Result<bool, PortError> {
        let v = registry_call("has", &[Value::Str(domain.to_owned())])?;
        Ok(match v {
            Value::Bool(b) => b,
            Value::Null => false,
            Value::Int(n) => n != 0,
            Value::Str(s) => !s.is_empty() && s != "0",
            Value::Array(items) => !items.is_empty(),
            _ => true,
        })
    }

    fn set(&self, domain: &str, locale: &str, path: Option<&str>) -> Result<(), PortError> {
        let path = path.map_or(Value::Bool(false), |p| Value::Str(p.to_owned()));
        registry_call(
            "set",
            &[
                Value::Str(domain.to_owned()),
                Value::Str(locale.to_owned()),
                path,
            ],
        )
        .map(|_| ())
    }

    fn set_custom_path(&self, domain: &str, path: &str) -> Result<(), PortError> {
        registry_call(
            "set_custom_path",
            &[Value::Str(domain.to_owned()), Value::Str(path.to_owned())],
        )
        .map(|_| ())
    }

    fn language_files_from_path(&self, path: &str) -> Result<Vec<String>, PortError> {
        registry_call(
            "get_language_files_from_path",
            &[Value::Str(path.to_owned())],
        )
        .map(|files| crate::registry::strings(&files))
    }
}

/// `$wp_textdomain_registry->get()` in a PHP request (its `lang_dir_for_domain` filter included), by dispatch.
pub struct PhpTextDomainDirectories;

impl TextDomainDirectories for PhpTextDomainDirectories {
    fn directory(&self, domain: &str, locale: &str) -> Result<Option<String>, PortError> {
        PhpTextDomainRegistry.get(domain, locale)
    }
}

/// What `_load_script_textdomain_from_src()` asks WordPress, in a PHP request.
pub(crate) struct PhpScriptSources;

impl speedyspec_wp_i18n_contracts::ScriptSources for PhpScriptSources {
    fn determine_locale(&self) -> Result<String, PortError> {
        call("determine_locale", &[]).map(|v| php_string(&v))
    }

    fn registry_path(&self, domain: &str, locale: &str) -> Result<Option<String>, PortError> {
        PhpTextDomainDirectories.directory(domain, locale)
    }

    fn parse_url(
        &self,
        url: &str,
    ) -> Result<Option<speedyspec_wp_i18n_contracts::UrlParts>, PortError> {
        let v = call("wp_parse_url", &[Value::Str(url.to_owned())])?;
        let Value::Array(items) = v else {
            return Ok(None);
        };
        let part = |name: &str| {
            items.iter().find_map(|(k, v)| match (k, v) {
                (speedyspec_hooks::Key::Str(k), Value::Null) if k == name => None,
                (speedyspec_hooks::Key::Str(k), v) if k == name => Some(php_string(v)),
                _ => None,
            })
        };
        Ok(Some(speedyspec_wp_i18n_contracts::UrlParts {
            scheme: part("scheme"),
            host: part("host"),
            path: part("path"),
        }))
    }

    fn content_url(&self) -> Result<String, PortError> {
        call("content_url", &[]).map(|v| php_string(&v))
    }

    fn plugins_url(&self) -> Result<String, PortError> {
        call("plugins_url", &[]).map(|v| php_string(&v))
    }

    fn site_url(&self) -> Result<String, PortError> {
        call("site_url", &[]).map(|v| php_string(&v))
    }

    fn theme_root(&self) -> Result<String, PortError> {
        call("get_theme_root", &[]).map(|v| php_string(&v))
    }

    fn lang_dir(&self) -> String {
        call("constant", &[Value::Str("WP_LANG_DIR".into())])
            .map(|v| php_string(&v))
            .unwrap_or_default()
    }
}

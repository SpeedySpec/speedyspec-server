//! PHP adapters for the loading functions' ports (Adapter): each answer is WordPress's own function or constant,
//! called by name in the request, so whatever declares it (WordPress's PHP, or a native port) answers.

use speedyspec_hooks::Value;
use speedyspec_wp_i18n_contracts::{LoadContext, Notices, PortError, ThemeDirectories};

use crate::effects::{call, php_string};
use crate::state::shared;

/// PHP's truthiness of a value.
pub(crate) fn truthy(v: &Value) -> bool {
    match &*v.read() {
        Value::Null | Value::Bool(false) => false,
        Value::Bool(true) => true,
        Value::Int(n) => *n != 0,
        Value::Float(f) => *f != 0.0,
        Value::Str(s) => !s.is_empty() && s != "0",
        Value::Bytes(b) => !b.is_empty() && b.as_slice() != b"0",
        Value::Array(items) => !items.is_empty(),
        Value::Opaque(_) => true,
    }
}

fn truth_of(function: &str) -> Result<bool, PortError> {
    call(function, &[]).map(|v| truthy(&v))
}

/// `defined( $name ) && $name`, as WordPress tests its optional constants.
fn constant_set(name: &str) -> Result<bool, PortError> {
    let name = Value::Str(name.to_owned());
    if !truthy(&call("defined", std::slice::from_ref(&name))?) {
        return Ok(false);
    }
    call("constant", &[name]).map(|v| truthy(&v))
}

/// The active theme's directories: `get_template_directory()` and `get_stylesheet_directory()`, the paths the
/// loading functions use.
pub struct PhpThemeDirectories;

impl ThemeDirectories for PhpThemeDirectories {
    fn template(&self) -> Result<String, PortError> {
        call("get_template_directory", &[]).map(|v| php_string(&v))
    }

    fn stylesheet(&self) -> Result<String, PortError> {
        call("get_stylesheet_directory", &[]).map(|v| php_string(&v))
    }
}

/// `load_default_textdomain()`'s conditions, from WordPress's functions and constants.
pub struct PhpLoadContext;

impl LoadContext for PhpLoadContext {
    fn is_multisite(&self) -> Result<bool, PortError> {
        truth_of("is_multisite")
    }

    fn installing_network(&self) -> Result<bool, PortError> {
        constant_set("WP_INSTALLING_NETWORK")
    }

    /// `is_admin() || wp_installing() || ( defined( 'WP_REPAIRING' ) && WP_REPAIRING ) ||
    /// doing_action( 'wp_maybe_auto_update' )`, in that order, stopping at the first true.
    fn admin_strings_wanted(&self) -> Result<bool, PortError> {
        if truth_of("is_admin")? || truth_of("wp_installing")? || constant_set("WP_REPAIRING")? {
            return Ok(true);
        }
        Ok(shared().is_some_and(|s| {
            s.api
                .hooks()
                .doing_filter(Some(&Value::Str("wp_maybe_auto_update".into())))
        }))
    }

    fn is_network_admin(&self) -> Result<bool, PortError> {
        truth_of("is_network_admin")
    }

    fn lang_dir(&self) -> Result<String, PortError> {
        call("constant", &[Value::Str("WP_LANG_DIR".into())]).map(|v| php_string(&v))
    }
}

/// `_doing_it_wrong()` and `_deprecated_argument()`, called by name.
pub struct PhpNotices;

impl Notices for PhpNotices {
    fn doing_it_wrong(
        &self,
        function: &str,
        message: &str,
        version: &str,
    ) -> Result<(), PortError> {
        call(
            "_doing_it_wrong",
            &[
                Value::Str(function.to_owned()),
                Value::Str(message.to_owned()),
                Value::Str(version.to_owned()),
            ],
        )
        .map(|_| ())
    }

    fn deprecated_argument(&self, function: &str, version: &str) -> Result<(), PortError> {
        call(
            "_deprecated_argument",
            &[
                Value::Str(function.to_owned()),
                Value::Str(version.to_owned()),
            ],
        )
        .map(|_| ())
    }
}

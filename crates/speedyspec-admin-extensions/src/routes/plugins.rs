//! The Plugins routes that run plugin code (`WP_REST_Admin_Plugins_Controller`):
//!
//! - `POST plugins/activate` (operation `ss-admin-api/plugins-activate`): for the `plugins` screen, `plugins.php`'s
//!   `activate` (`wp_admin_activate_plugin()`), answering where it redirects; for another screen, the card's
//!   activation (`wp_admin_activate_plugin_for_card()`) with the screen's part (its builder, [`builder_for`]).
//! - `POST plugins/resume`: `plugins.php`'s `resume` (`wp_admin_resume_plugin()`).
//! - `POST plugins/deactivate`: `plugins.php`'s `deactivate` (`wp_admin_deactivate_plugin()`), the deactivation hooks
//!   under the guard without its fatal capture.
//! - `DELETE plugins/recent`: `plugins.php`'s `clear-recent-list` (`wp_admin_clear_recent_plugins()`).
//!
//! Each runs the plugin under the write runner and the extension guard ([`GuardedRun`]). The checks come in this
//! order: the arguments, as the REST server checks them; the signed-in user and the route's capabilities; the path
//! ([`validate_file`], no area needed) and the meta capability for it; the screen's builder; then the `plugins` area
//! and `validate_plugin()`. `nonces` is needed only for the `_error_nonce` of an error location (R9).
//!
//! Also here, shared with the theme and bulk routes: the request's arguments ([`check_args`]), the plugin checks
//! ([`check_screen`], [`check_plugin`], [`fatal_error`]), the deactivation under the guard ([`deactivate_guarded`]),
//! the `recently_activated` writes and a write's answer ([`location`]).

use std::cell::Cell;
use std::collections::BTreeMap;
use std::time::{SystemTime, UNIX_EPOCH};

use indexmap::IndexMap;
use speedyspec_admin::redirect_target;
use speedyspec_admin_contracts::{
    AdminCall, AdminError, AdminReply, PlainRouteHandler, with_unavailable,
};
use speedyspec_operation_contracts::Value;
use speedyspec_php_serialize::PhpValue;
use speedyspec_wp_hooks_contracts::{HookValue, Key};
use speedyspec_wp_plugins_contracts::{PluginError, PluginFile, Plugins};

use super::guarded::{EXITED, GuardedRun, exit_answer_without_fatal, route_error};
use crate::builders::{BuilderFamily, INLINE_MARKUP, add_query_arg, builder_for};
use crate::value::{float_value, is_numeric, scalar_string};
use crate::{
    CREDENTIAL_FIELDS, ExtError, ExtensionPorts, ExtensionPortsFactory, GuardContext, Guarded,
    ParamRefusal, check_capability, checked, invalid_params, list_query, missing_params, php_value,
    plugin_list_location, require, scalar_query, validate_file,
};

/// The prefix of the Plugins routes' own error codes.
pub(crate) const PREFIX: &str = "plugin";

/// An argument's type, as its schema gives it.
#[derive(Clone, Copy)]
pub(crate) enum ArgKind {
    String,
    Object,
    /// A string, one of these.
    Enum(&'static [&'static str]),
    /// An array of strings.
    StringList,
    /// An integer of at least `minimum` (`rest_validate_integer_value_from_schema()`).
    Integer {
        minimum: i64,
    },
    /// The Connection Information fields (`get_credentials_arg()`): an object of the [`CREDENTIAL_FIELDS`], each a
    /// string, no other property.
    Credentials,
}

/// An argument a route registers: its name, type and whether it is required.
pub(crate) struct Arg {
    pub name: &'static str,
    pub kind: ArgKind,
    pub required: bool,
}

/// A request parameter as `WP_REST_Request` reads it: the body, then the query; a `null` is not set.
pub(crate) fn param<'a>(call: &'a AdminCall, name: &str) -> Option<&'a Value> {
    call.body
        .get(name)
        .or_else(|| call.query.get(name))
        .filter(|value| !matches!(value, Value::Null))
}

/// A string argument, or `default` when it is not set.
pub(crate) fn string_param(call: &AdminCall, name: &str, default: &str) -> String {
    param(call, name)
        .and_then(scalar_string)
        .unwrap_or_else(|| default.to_owned())
}

/// `WP_REST_Request::has_valid_params()` over `args`, before the permission callback: the required ones missing
/// (`rest_missing_callback_param`), then each one given checked against its schema, in order, all refusals in one
/// `rest_invalid_param`.
pub(crate) fn check_args(
    p: &ExtensionPorts,
    call: &AdminCall,
    args: &[Arg],
) -> Result<(), ExtError> {
    let missing: Vec<&str> = args
        .iter()
        .filter(|arg| arg.required && param(call, arg.name).is_none())
        .map(|arg| arg.name)
        .collect();
    if !missing.is_empty() {
        return Err(missing_params(p, &missing));
    }
    let invalid: Vec<(&str, ParamRefusal)> = args
        .iter()
        .filter_map(|arg| {
            let value = param(call, arg.name)?;
            refusal(p, arg, value).map(|why| (arg.name, why))
        })
        .collect();
    if invalid.is_empty() {
        Ok(())
    } else {
        Err(invalid_params(p, &invalid))
    }
}

/// Why `rest_validate_value_from_schema()` refuses `value` for `arg`, if it does.
fn refusal(p: &ExtensionPorts, arg: &Arg, value: &Value) -> Option<ParamRefusal> {
    let t = |text: &str| p.helpers.translate(text, None);
    let not_of_type = |kind: &str| {
        t("%1$s is not of type %2$s.")
            .replacen("%1$s", arg.name, 1)
            .replacen("%2$s", kind, 1)
    };
    match (arg.kind, value) {
        (ArgKind::String, Value::String(_)) => None,
        (ArgKind::String | ArgKind::Enum(_), _) if !matches!(value, Value::String(_)) => {
            Some(invalid_type(arg.name, not_of_type("string")))
        }
        // `rest_is_object()`: an array (a list or a map), or an empty string.
        (ArgKind::Object, Value::Map(_) | Value::List(_)) => None,
        (ArgKind::Object, Value::String(s)) if s.is_empty() => None,
        (ArgKind::Object, _) => Some(invalid_type(arg.name, not_of_type("object"))),
        (ArgKind::Enum(allowed), Value::String(s)) if allowed.contains(&s.as_str()) => None,
        (ArgKind::Enum(allowed), _) => Some(not_in_enum(p, arg.name, allowed)),
        (ArgKind::String, _) => None,
        (ArgKind::StringList, value) => list_refusal(p, arg.name, value),
        (ArgKind::Integer { minimum }, value) => integer_refusal(p, arg.name, value, minimum),
        (ArgKind::Credentials, value) => credentials_refusal(p, arg.name, value),
    }
}

/// Why `rest_validate_object_value_from_schema()` refuses `value` for the credentials' schema: not an object, else the
/// first property in order that is not one of the [`CREDENTIAL_FIELDS`] (`rest_additional_properties_forbidden`) or
/// whose value is not a string. A refusal names the property, never its value.
fn credentials_refusal(p: &ExtensionPorts, name: &str, value: &Value) -> Option<ParamRefusal> {
    let t = |text: &str| p.helpers.translate(text, None);
    let not_of_type = |name: &str, kind: &str| {
        t("%1$s is not of type %2$s.")
            .replacen("%1$s", name, 1)
            .replacen("%2$s", kind, 1)
    };
    let properties: Vec<(String, &Value)> = match value {
        Value::Map(map) => map.iter().map(|(key, v)| (key.clone(), v)).collect(),
        Value::List(items) => items
            .iter()
            .enumerate()
            .map(|(i, v)| (i.to_string(), v))
            .collect(),
        Value::String(s) if s.is_empty() => Vec::new(),
        _ => return Some(invalid_type(name, not_of_type(name, "object"))),
    };
    properties.into_iter().find_map(|(property, v)| {
        if !CREDENTIAL_FIELDS.contains(&property.as_str()) {
            Some(ParamRefusal::without_data(
                "rest_additional_properties_forbidden",
                t("%1$s is not a valid property of Object.").replacen("%1$s", &property, 1),
            ))
        } else if !matches!(v, Value::String(_)) {
            let nested = format!("{name}[{property}]");
            Some(invalid_type(&nested, not_of_type(&nested, "string")))
        } else {
            None
        }
    })
}

/// Why `rest_validate_value_from_schema()` refuses `value` for an array of strings: not an array
/// (`rest_is_array()`: a list, a map with numeric keys, or a scalar it parses as a list), or the first item that is
/// not a string (`{name}[{index}] is not of type string.`).
fn list_refusal(p: &ExtensionPorts, name: &str, value: &Value) -> Option<ParamRefusal> {
    let not_of_type = |name: &str, kind: &str| {
        p.helpers
            .translate("%1$s is not of type %2$s.", None)
            .replacen("%1$s", name, 1)
            .replacen("%2$s", kind, 1)
    };
    let items: Vec<&Value> = match value {
        Value::List(items) => items.iter().collect(),
        Value::Map(map) if map.keys().all(|key| key.parse::<i64>().is_ok()) => {
            map.values().collect()
        }
        Value::Map(_) => return Some(invalid_type(name, not_of_type(name, "array"))),
        // A scalar is parsed as a comma or space separated list: its items are strings.
        _ => return None,
    };
    items
        .iter()
        .position(|item| !matches!(item, Value::String(_)))
        .map(|at| {
            let nested = format!("{name}[{at}]");
            invalid_type(&nested, not_of_type(&nested, "string"))
        })
}

/// Why `rest_validate_integer_value_from_schema()` refuses `value` for an integer of at least `minimum`: not numeric
/// (`rest_invalid_type`), below the minimum (`rest_out_of_bounds`), then not whole (`rest_is_integer()`, a
/// `rest_invalid_type` again).
fn integer_refusal(
    p: &ExtensionPorts,
    name: &str,
    value: &Value,
    minimum: i64,
) -> Option<ParamRefusal> {
    let t = |text: &str| p.helpers.translate(text, None);
    let not_integer = || {
        invalid_type(
            name,
            t("%1$s is not of type %2$s.")
                .replacen("%1$s", name, 1)
                .replacen("%2$s", "integer", 1),
        )
    };
    let numeric = match value {
        Value::Int(_) | Value::Float(_) => true,
        Value::String(text) => is_numeric(text),
        _ => false,
    };
    if !numeric {
        return Some(not_integer());
    }
    let number = float_value(value);
    if number < minimum as f64 {
        return Some(ParamRefusal::without_data(
            "rest_out_of_bounds",
            t("%1$s must be greater than or equal to %2$d")
                .replacen("%1$s", name, 1)
                .replacen("%2$d", &minimum.to_string(), 1),
        ));
    }
    let whole = match value {
        Value::Int(_) => true,
        // A canonical integer string of any magnitude.
        Value::String(text)
            if {
                let digits = text.trim().trim_start_matches(['+', '-']);
                !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit())
            } =>
        {
            true
        }
        _ => number.floor() == number,
    };
    (!whole).then(not_integer)
}

/// `rest_invalid_type`, whose data names `param` (the nested name for an item or a property).
fn invalid_type(param: &str, message: String) -> ParamRefusal {
    ParamRefusal::with_param("rest_invalid_type", message, param)
}

/// `rest_not_in_enum`: `{name} is not one of {allowed}.`, with no data (`rest_validate_enum()`).
pub(crate) fn not_in_enum(p: &ExtensionPorts, name: &str, allowed: &[&str]) -> ParamRefusal {
    ParamRefusal::without_data(
        "rest_not_in_enum",
        p.helpers
            .translate("%1$s is not one of %2$l.", None)
            .replacen("%1$s", name, 1)
            .replacen("%2$l", &sprintf_l(p, allowed), 1),
    )
}

/// An array-of-strings argument as the REST server hands it over (`(array)`, after `rest_sanitize_array()`): a list's
/// or numeric map's items, a scalar parsed as a list (`wp_parse_list()`); empty when not set.
pub(crate) fn list_param(call: &AdminCall, name: &str) -> Vec<String> {
    match param(call, name) {
        None => Vec::new(),
        Some(Value::List(items)) => items.iter().filter_map(scalar_string).collect(),
        Some(Value::Map(map)) => map.values().filter_map(scalar_string).collect(),
        Some(scalar) => scalar_string(scalar)
            .unwrap_or_default()
            .split(|c: char| c == ',' || c.is_whitespace())
            .filter(|item| !item.is_empty())
            .map(str::to_owned)
            .collect(),
    }
}

/// What `plugins.php` checks first (`WP_REST_Admin_Plugins_Controller::check_screen()`): a signed-in user with
/// `activate_plugins`.
pub(crate) fn check_screen(p: &ExtensionPorts, user: Option<u64>) -> Result<(), ExtError> {
    check_capability(
        p,
        user,
        "activate_plugins",
        &[],
        "Sorry, you are not allowed to manage plugins for this site.",
        "plugin_forbidden",
    )
}

/// `wp_sprintf_l()`'s list (without its `wp_sprintf_l` filter): `a`, `a and b`, `a, b, and c`.
fn sprintf_l(p: &ExtensionPorts, items: &[&str]) -> String {
    let separator = |pattern: &str| {
        p.helpers
            .translate(pattern, None)
            .replacen("%1$s", "", 1)
            .replacen("%2$s", "", 1)
    };
    match items {
        [] => String::new(),
        [one] => (*one).to_owned(),
        [first, second] => format!("{first}{}{second}", separator("%1$s and %2$s")),
        [first, middle @ .., last] => {
            let between = separator("%1$s, %2$s");
            let mut list = (*first).to_owned();
            for item in middle {
                list.push_str(&between);
                list.push_str(item);
            }
            list.push_str(&separator("%1$s, and %2$s"));
            list.push_str(last);
            list
        }
    }
}

/// The path check of `_wp_admin_valid_plugin()` (`validate_file()`, Rust: no area needed), then, when given, the meta
/// capability for the file (`(capability, refusal text)`, 403 `plugin_forbidden`).
pub(crate) fn check_path(
    p: &ExtensionPorts,
    user: Option<u64>,
    file: &str,
    cap: Option<(&str, &str)>,
) -> Result<(), ExtError> {
    if validate_file(file, &[]) != 0 {
        return Err(ExtError::new(
            "plugin_invalid",
            p.helpers.translate("Invalid plugin path.", None),
            400,
        ));
    }
    if let Some((cap, message)) = cap
        && !p.identity.can(user, cap, &[Value::from(file)])
    {
        return Err(ExtError::new(
            "plugin_forbidden",
            p.helpers.translate(message, None),
            403,
        ));
    }
    Ok(())
}

/// `validate_plugin()` (`plugins` unbound: unavailable), its error with status 400
/// (`WP_REST_Admin_Plugins_Controller::path_error()`).
pub(crate) fn valid_plugin(p: &ExtensionPorts, file: &str) -> Result<PluginFile, ExtError> {
    let plugins = require(&p.plugins, "plugins")?;
    plugins
        .validate(file)
        .map_err(|error| ExtError::new(&error.code, error.message, 400))
}

/// `WP_REST_Admin_Plugins_Controller::check_plugin()`: [`check_path`], then [`valid_plugin`].
pub(crate) fn check_plugin(
    p: &ExtensionPorts,
    user: Option<u64>,
    file: &str,
    cap: Option<(&str, &str)>,
) -> Result<PluginFile, ExtError> {
    check_path(p, user, file, cap)?;
    valid_plugin(p, file)
}

/// `_wp_admin_plugin_activation_fatal( $plugin, $list_query, $context )`: `plugin_activation_fatal`, 500, its message
/// the classic one (inline markup), its data the classic error location's target (`redirect`, `location`) with the
/// `_error_nonce` the native list follows; without `nonces`, the location has none.
pub(crate) fn fatal_error(
    p: &ExtensionPorts,
    file: &str,
    list: &BTreeMap<String, String>,
    context: GuardContext,
) -> ExtError {
    let action = match context {
        GuardContext::Resume => "plugin-resume-error_",
        _ => "plugin-activation-error_",
    };
    let nonce = p
        .nonces
        .as_ref()
        .map(|nonces| nonces.create(&format!("{action}{file}")));
    fatal_error_with(p, file, list, context, nonce.as_deref())
}

/// [`fatal_error`] with the nonce already made (`None`: `nonces` unbound).
fn fatal_error_with(
    p: &ExtensionPorts,
    file: &str,
    list: &BTreeMap<String, String>,
    context: GuardContext,
    nonce: Option<&str>,
) -> ExtError {
    let h = p.helpers.as_ref();
    let (message, location) = match context {
        GuardContext::Resume => (
            "Plugin could not be resumed because it triggered a <strong>fatal error</strong>.",
            plugin_list_location(h, list, &[("error", "resuming")]),
        ),
        GuardContext::ActivateSelected => (
            "Plugin could not be activated because it triggered a <strong>fatal error</strong>.",
            add_query_arg(&h.admin_url_to("plugins.php?error=true"), "plugin", file),
        ),
        _ => (
            "Plugin could not be activated because it triggered a <strong>fatal error</strong>.",
            plugin_list_location(h, list, &[("error", "true"), ("plugin", file)]),
        ),
    };
    let location = match nonce {
        Some(nonce) => add_query_arg(&location, "_error_nonce", nonce),
        None => location,
    };
    let target = redirect_target(&location, &plugin_list_location(h, list, &[]), h);
    let message = h.kses(&h.translate(message, None), &INLINE_MARKUP);
    ExtError::new("plugin_activation_fatal", message, 500)
        .with("redirect", target.redirect.map_or(Value::Null, Value::from))
        .with("location", target.location.map_or(Value::Null, Value::from))
}

/// A `WP_Error` of the plugin API as a route error: its data (an array) kept, its `status` read.
pub(crate) fn plugin_error(error: PluginError) -> ExtError {
    let data = match php_value(&error.data) {
        Value::Map(map) => map,
        _ => IndexMap::new(),
    };
    ExtError::from_data(&error.code, error.message, data)
}

/// `strlen( $value )` of a `WP_Error`'s data, as a string.
fn strlen(value: &PhpValue) -> usize {
    match value {
        PhpValue::Str(bytes) => bytes.len(),
        other => scalar_string(&php_value(other)).map_or(0, |s| s.len()),
    }
}

/// A failed option read or write inside a write: answered as a failed write, its message never shown.
pub(crate) fn option_failed(_: impl std::fmt::Debug) -> ExtError {
    ExtError::php_exception("The option could not be stored.")
}

/// `(array) $value`: an array as it is, `null` empty, a scalar as `[0 => $value]`.
pub(crate) fn php_array(value: HookValue) -> Vec<(Key, HookValue)> {
    match value {
        HookValue::Array(entries) => entries,
        HookValue::Null => Vec::new(),
        other => vec![(Key::Int(0), other)],
    }
}

/// Whether an array key is the plugin file `file`.
fn is_key(key: &Key, file: &str) -> bool {
    match key {
        Key::Str(name) => name == file,
        Key::Int(i) => i.to_string() == file,
    }
}

/// `(array) get_option( 'recently_activated' )`.
fn recently_activated(p: &ExtensionPorts) -> Result<Vec<(Key, HookValue)>, ExtError> {
    p.options
        .get_option("recently_activated", None)
        .map(php_array)
        .map_err(option_failed)
}

/// `unset( $recent[ $plugin ] )` for each of `files` on `(array) get_option( 'recently_activated' )`, then
/// `update_option( 'recently_activated', $recent, false )`.
pub(crate) fn forget_recently_activated(
    p: &ExtensionPorts,
    files: &[&str],
) -> Result<(), ExtError> {
    let mut recent = recently_activated(p)?;
    recent.retain(|(key, _)| !files.iter().any(|file| is_key(key, file)));
    p.options
        .update_option(
            "recently_activated",
            HookValue::Array(recent),
            HookValue::Bool(false),
        )
        .map(drop)
        .map_err(option_failed)
}

/// `$deactivated + (array) get_option( 'recently_activated' )`, each of `files` at `time()`, then
/// `update_option( 'recently_activated', …, false )`: the deactivated plugins first, an older entry of theirs gone.
pub(crate) fn remember_deactivated(p: &ExtensionPorts, files: &[&str]) -> Result<(), ExtError> {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| since.as_secs());
    let now = i64::try_from(now).unwrap_or(i64::MAX);
    let mut recent: Vec<(Key, HookValue)> = Vec::with_capacity(files.len());
    for file in files {
        if !recent.iter().any(|(key, _)| is_key(key, file)) {
            recent.push((Key::Str((*file).to_owned()), HookValue::Int(now)));
        }
    }
    for (key, value) in recently_activated(p)? {
        if !recent.iter().any(|(kept, _)| *kept == key) {
            recent.push((key, value));
        }
    }
    p.options
        .update_option(
            "recently_activated",
            HookValue::Array(recent),
            HookValue::Bool(false),
        )
        .map(drop)
        .map_err(option_failed)
}

/// `_wp_admin_plugin_deactivate( $plugins, $list_query, true )`: `deactivate_plugins( $plugins, false, false )` under
/// the guard, without its fatal capture (a PHP `Error` passes on as the write's error); an `exit` answers at shutdown
/// the target of the redirect the hooks made, else of `list_location`. `exited` is set after an `exit`: the write
/// stops at once and calls nothing more.
pub(crate) fn deactivate_guarded(
    p: &ExtensionPorts,
    plugins: &dyn Plugins,
    files: &[PluginFile],
    list_location: &str,
    exited: &Cell<bool>,
) -> Result<(), ExtError> {
    let answer = exit_answer_without_fatal(p, list_location);
    let ran = p.guard.run(GuardContext::Deactivate, answer, &mut || {
        plugins.deactivate(files, Some(false));
        Ok(Value::Null)
    });
    match ran {
        Guarded::Done(result) => result.map(drop),
        Guarded::Fatal { message, .. } => Err(ExtError::php_error(message)),
        Guarded::Exited { .. } => {
            exited.set(true);
            Err(ExtError::new(EXITED, "", 500))
        }
    }
}

/// `WP_REST_Admin_Plugins_Controller::location()`: a write's location as the target of where it goes (against the
/// list), or its error as a route answers it.
pub(crate) fn location(
    p: &ExtensionPorts,
    result: Result<Value, ExtError>,
    list_location: &str,
) -> Result<AdminReply, ExtError> {
    match result {
        Ok(location) => Ok(AdminReply::ok(
            redirect_target(
                &scalar_string(&location).unwrap_or_default(),
                list_location,
                p.helpers.as_ref(),
            )
            .to_value(),
        )),
        Err(error) => Err(route_error(p, error)),
    }
}

/// The list's target (`wp_admin_redirect_target( $list, $list )`): where a write that runs nothing goes. It is also the
/// reply of a write whose code called `exit`, which is never sent (the shutdown function answers): it calls no PHP.
pub(crate) fn list_target(p: &ExtensionPorts, list_location: &str) -> AdminReply {
    AdminReply::ok(redirect_target(list_location, list_location, p.helpers.as_ref()).to_value())
}

/// PHP's `dirname()` of a relative path: what comes before the last `/`, else `.`.
pub(crate) fn dirname(path: &str) -> &str {
    match path.trim_end_matches('/').rsplit_once('/') {
        Some(("", _)) => "/",
        Some((parent, _)) => parent,
        None => ".",
    }
}

/// The handler of `ss-admin-api/plugins-activate`.
pub(crate) struct ActivateRoute {
    pub ports: ExtensionPortsFactory,
}

impl PlainRouteHandler for ActivateRoute {
    fn handle(&self, call: &AdminCall) -> Result<AdminReply, AdminError> {
        let ports = (self.ports)();
        Ok(answered(&ports, activate_item(&ports, call)))
    }
}

/// The handler of `ss-admin-api/plugins-deactivate`.
pub(crate) struct DeactivateRoute {
    pub ports: ExtensionPortsFactory,
}

impl PlainRouteHandler for DeactivateRoute {
    fn handle(&self, call: &AdminCall) -> Result<AdminReply, AdminError> {
        let ports = (self.ports)();
        Ok(answered(&ports, deactivate_item(&ports, call)))
    }
}

/// The handler of `ss-admin-api/plugins-recent`.
pub(crate) struct RecentRoute {
    pub ports: ExtensionPortsFactory,
}

impl PlainRouteHandler for RecentRoute {
    fn handle(&self, call: &AdminCall) -> Result<AdminReply, AdminError> {
        let ports = (self.ports)();
        Ok(answered(&ports, clear_recent(&ports, call)))
    }
}

/// The handler of `ss-admin-api/plugins-resume`.
pub(crate) struct ResumeRoute {
    pub ports: ExtensionPortsFactory,
}

impl PlainRouteHandler for ResumeRoute {
    fn handle(&self, call: &AdminCall) -> Result<AdminReply, AdminError> {
        let ports = (self.ports)();
        Ok(answered(&ports, resume_item(&ports, call)))
    }
}

/// What a route gave: a guarded write's answer as it is (after an `exit` nothing more may be called), else the
/// reply, or the error, unless a helper failed meanwhile.
pub(crate) enum Given {
    Guarded(AdminReply),
    Checked(Result<AdminReply, ExtError>),
}

pub(crate) fn answered(p: &ExtensionPorts, given: Given) -> AdminReply {
    match given {
        Given::Guarded(reply) => reply,
        Given::Checked(answer) => match checked(p, answer) {
            Ok(reply) => reply,
            Err(error) => error.into_reply(),
        },
    }
}

/// `plugins/activate`'s arguments.
const ACTIVATE_ARGS: [Arg; 4] = [
    Arg {
        name: "plugin",
        kind: ArgKind::String,
        required: true,
    },
    Arg {
        name: "list",
        kind: ArgKind::Object,
        required: false,
    },
    Arg {
        name: "from",
        kind: ArgKind::Enum(&["", "import", "press-this"]),
        required: false,
    },
    Arg {
        name: "screen",
        kind: ArgKind::String,
        required: false,
    },
];

/// `plugins/resume`'s and `plugins/deactivate`'s arguments.
const PLUGIN_LIST_ARGS: [Arg; 2] = [
    Arg {
        name: "plugin",
        kind: ArgKind::String,
        required: true,
    },
    Arg {
        name: "list",
        kind: ArgKind::Object,
        required: false,
    },
];

/// `activate_permissions_check()` then `activate_item()`.
fn activate_item(p: &ExtensionPorts, call: &AdminCall) -> Given {
    let ready = (|| {
        check_args(p, call, &ACTIVATE_ARGS)?;
        let screen = string_param(call, "screen", "plugins");
        let general = if screen == "plugins" {
            "Sorry, you are not allowed to manage plugins for this site."
        } else {
            "Sorry, you are not allowed to activate plugins on this site."
        };
        let user = call.user.filter(|u| *u > 0);
        check_capability(
            p,
            user,
            "activate_plugins",
            &[],
            general,
            "plugin_forbidden",
        )?;
        let file = string_param(call, "plugin", "");
        check_path(
            p,
            user,
            &file,
            Some((
                "activate_plugin",
                "Sorry, you are not allowed to activate this plugin.",
            )),
        )?;
        let builder = match screen.as_str() {
            "plugins" => None,
            screen => Some(builder_for(p, BuilderFamily::Plugin, screen)?),
        };
        let file = valid_plugin(p, &file)?;
        let plugins = require(&p.plugins, "plugins")?.clone();
        Ok((user, file, plugins, builder))
    })();
    let (user, file, plugins, builder) = match ready {
        Ok(checked) => checked,
        Err(error) => return Given::Checked(Err(error)),
    };
    match builder {
        None => {
            let list = list_query(param(call, "list"));
            let from = string_param(call, "from", "");
            activate_on_list(p, plugins.as_ref(), &file, &list, &from)
        }
        Some(builder) => {
            let query = scalar_query(param(call, "query"));
            activate_card(p, user, plugins.as_ref(), &file, builder.as_ref(), &query)
        }
    }
}

/// `wp_admin_activate_plugin( $plugin, $list_query, $from )` under the guard, answering the target of where it
/// redirects (`guarded( wp_admin_redirect_target( $result, $list ) )`).
fn activate_on_list(
    p: &ExtensionPorts,
    plugins: &dyn Plugins,
    file: &PluginFile,
    list: &BTreeMap<String, String>,
    from: &str,
) -> Given {
    let h = p.helpers.as_ref();
    let list_location = plugin_list_location(h, list, &[]);
    let target_of = |location: &str| redirect_target(location, &list_location, h).to_value();
    // Network-only, from a site of a network: the list, nothing activated (the REST path is never the network admin).
    if p.multisite && plugins.is_network_only(file) {
        return Given::Checked(Ok(AdminReply::ok(target_of(&list_location))));
    }
    let nonce = p
        .nonces
        .as_ref()
        .map(|nonces| nonces.create(&format!("plugin-activation-error_{}", file.as_str())));
    let fatal = fatal_error_with(
        p,
        file.as_str(),
        list,
        GuardContext::Activate,
        nonce.as_deref(),
    );
    let run = GuardedRun::new(
        p,
        GuardContext::Activate,
        fatal,
        list_location.clone(),
        &list_location,
        h.admin_url(),
    );
    let charsout = Cell::new(None);
    let result = p.writes.run(PREFIX, true, &mut || {
        let activated = run.code(&mut || {
            plugins
                .activate(file, false)
                .map(|()| Value::Null)
                .map_err(|error| {
                    if error.code == "unexpected_output" {
                        charsout.set(Some(strlen(&error.data)));
                    }
                    plugin_error(error)
                })
        });
        match activated {
            Err(error) if error.code == "unexpected_output" => {
                let count = charsout.get().unwrap_or(0).to_string();
                let location = plugin_list_location(
                    h,
                    list,
                    &[
                        ("error", "true"),
                        ("charsout", &count),
                        ("plugin", file.as_str()),
                    ],
                );
                let location = match &nonce {
                    Some(nonce) => add_query_arg(&location, "_error_nonce", nonce),
                    None => location,
                };
                return Ok(Value::from(location));
            }
            activated => activated?,
        };
        // Only now that the plugin activated.
        forget_recently_activated(p, &[file.as_str()])?;
        Ok(Value::from(match from {
            // The Imports page, stripping the -importer suffix.
            "import" => h.admin_url_to(&format!(
                "import.php?import={}",
                dirname(file.as_str()).replace("-importer", "")
            )),
            "press-this" => h.admin_url_to("press-this.php"),
            _ => plugin_list_location(h, list, &[("activate", "true")]),
        }))
    });
    if run.exited() {
        return Given::Guarded(run.answer(result));
    }
    let answer = result.map(|location| {
        let body = target_of(&scalar_string(&location).unwrap_or_default());
        if charsout.get().is_some() && p.nonces.is_none() {
            with_unavailable(body, &["nonces"])
        } else {
            body
        }
    });
    Given::Checked(Ok(run.answer(answer)))
}

/// `wp_admin_activate_plugin_for_card( $plugin )` under the guard, answering its status array with the screen's part
/// (`array_merge( $result, $builder( $plugin, $query ) )`).
fn activate_card(
    p: &ExtensionPorts,
    user: Option<u64>,
    plugins: &dyn Plugins,
    file: &PluginFile,
    builder: &dyn crate::ScreenPartBuilder,
    query: &BTreeMap<String, String>,
) -> Given {
    let h = p.helpers.as_ref();
    let none = BTreeMap::new();
    let list_location = plugin_list_location(h, &none, &[]);
    let fatal = fatal_error(p, file.as_str(), &none, GuardContext::ActivateCard);
    let run = GuardedRun::new(
        p,
        GuardContext::ActivateCard,
        fatal,
        list_location.clone(),
        &list_location,
        h.admin_url(),
    );
    let result = p.writes.run(PREFIX, true, &mut || {
        let name = plugins
            .all()
            .into_iter()
            .find(|plugin| plugin.file == file.as_str())
            .map(|plugin| plugin.name)
            .unwrap_or_default();
        let mut status = IndexMap::from([
            ("activate".to_owned(), Value::from("plugin")),
            ("slug".to_owned(), Value::from(file.slug())),
            ("pluginName".to_owned(), Value::from(name.as_str())),
            ("plugin".to_owned(), Value::from(file.as_str())),
        ]);
        // A network-only plugin is activated for the entire network.
        if p.multisite
            && plugins.is_network_only(file)
            && !p.identity.can(user, "manage_network_plugins", &[])
        {
            return Err(ExtError::new(
                "plugin_forbidden",
                h.translate("Sorry, you are not allowed to activate this plugin.", None),
                403,
            ));
        }
        if plugins.is_active(file) {
            status.insert(
                "errorMessage".to_owned(),
                Value::from(
                    h.translate("%s is already active.", None)
                        .replacen("%s", &name, 1),
                ),
            );
        }
        run.code(&mut || {
            plugins
                .activate(file, false)
                .map(|()| Value::Null)
                .map_err(plugin_error)
        })?;
        Ok(Value::Map(status))
    });
    if run.exited() {
        return Given::Guarded(run.answer(result));
    }
    let answer = result.and_then(|status| {
        let Value::Map(mut status) = status else {
            return Ok(status);
        };
        match builder.build(file.as_str(), query) {
            Ok(part) => {
                status.extend(part);
                Ok(Value::Map(status))
            }
            // The request would end on it: the armed fatal answer.
            Err(error) if error.is_thrown() => Err(run.fatal()),
            Err(error) => Err(error),
        }
    });
    Given::Checked(Ok(run.answer(answer)))
}

/// `resume_permissions_check()` then `resume_item()`.
fn resume_item(p: &ExtensionPorts, call: &AdminCall) -> Given {
    let ready = (|| {
        check_args(p, call, &PLUGIN_LIST_ARGS)?;
        let user = call.user.filter(|u| *u > 0);
        check_screen(p, user)?;
        let refused = "Sorry, you are not allowed to resume this plugin.";
        check_capability(p, user, "resume_plugins", &[], refused, "plugin_forbidden")?;
        if p.multisite {
            return Err(ExtError::new(
                "plugin_resume_multisite",
                p.helpers.translate("Could not resume the plugin.", None),
                400,
            ));
        }
        let file = string_param(call, "plugin", "");
        let file = check_plugin(p, user, &file, Some(("resume_plugin", refused)))?;
        let plugins = require(&p.plugins, "plugins")?.clone();
        Ok((file, plugins))
    })();
    let (file, plugins) = match ready {
        Ok(checked) => checked,
        Err(error) => return Given::Checked(Err(error)),
    };
    let h = p.helpers.as_ref();
    let list = list_query(param(call, "list"));
    let list_location = plugin_list_location(h, &list, &[]);
    let fatal = fatal_error(p, file.as_str(), &list, GuardContext::Resume);
    let run = GuardedRun::new(
        p,
        GuardContext::Resume,
        fatal,
        list_location.clone(),
        &list_location,
        h.admin_url(),
    );
    let result = p.writes.run(PREFIX, true, &mut || {
        run.code(&mut || {
            plugins
                .resume(&file)
                .map(|()| Value::Null)
                .map_err(plugin_error)
        })?;
        Ok(Value::from(plugin_list_location(
            h,
            &list,
            &[("resume", "true")],
        )))
    });
    if run.exited() {
        return Given::Guarded(run.answer(result));
    }
    let answer = result.map(|location| {
        redirect_target(
            &scalar_string(&location).unwrap_or_default(),
            &list_location,
            h,
        )
        .to_value()
    });
    Given::Checked(Ok(run.answer(answer)))
}

/// `plugins/recent`'s arguments.
const LIST_ARGS: [Arg; 1] = [Arg {
    name: "list",
    kind: ArgKind::Object,
    required: false,
}];

/// `deactivate_permissions_check()` then `deactivate_item()` (`wp_admin_deactivate_plugin()`): a network-active
/// plugin is left as it is (the list); else its deactivation hooks run under the guard, it goes first in
/// `recently_activated`, and the location is the list with `deactivate=true`.
fn deactivate_item(p: &ExtensionPorts, call: &AdminCall) -> Given {
    let ready = (|| {
        check_args(p, call, &PLUGIN_LIST_ARGS)?;
        let user = call.user.filter(|u| *u > 0);
        check_screen(p, user)?;
        check_capability(
            p,
            user,
            "deactivate_plugins",
            &[],
            "Sorry, you are not allowed to deactivate plugins for this site.",
            "plugin_forbidden",
        )?;
        let file = string_param(call, "plugin", "");
        let file = check_plugin(
            p,
            user,
            &file,
            Some((
                "deactivate_plugin",
                "Sorry, you are not allowed to deactivate this plugin.",
            )),
        )?;
        let plugins = require(&p.plugins, "plugins")?.clone();
        Ok((file, plugins))
    })();
    let (file, plugins) = match ready {
        Ok(checked) => checked,
        Err(error) => return Given::Checked(Err(error)),
    };
    let h = p.helpers.as_ref();
    let list = list_query(param(call, "list"));
    let list_location = plugin_list_location(h, &list, &[]);
    let exited = Cell::new(false);
    let result = p.writes.run(PREFIX, true, &mut || {
        // From a site, a network-active plugin stays active.
        if plugins.is_active_for_network(&file) {
            return Ok(Value::from(list_location.as_str()));
        }
        deactivate_guarded(
            p,
            plugins.as_ref(),
            std::slice::from_ref(&file),
            &list_location,
            &exited,
        )?;
        remember_deactivated(p, &[file.as_str()])?;
        Ok(Value::from(plugin_list_location(
            h,
            &list,
            &[("deactivate", "true")],
        )))
    });
    if exited.get() {
        return Given::Guarded(list_target(p, &list_location));
    }
    Given::Checked(location(p, result, &list_location))
}

/// `recent_permissions_check()` then `clear_recent()`: `update_option( 'recently_activated', array(), false )`, and
/// the list. No area is needed (the options are always bound).
fn clear_recent(p: &ExtensionPorts, call: &AdminCall) -> Given {
    let ready = check_args(p, call, &LIST_ARGS)
        .and_then(|()| check_screen(p, call.user.filter(|u| *u > 0)));
    if let Err(error) = ready {
        return Given::Checked(Err(error));
    }
    let list = list_query(param(call, "list"));
    let list_location = plugin_list_location(p.helpers.as_ref(), &list, &[]);
    let result = p.writes.run(PREFIX, true, &mut || {
        p.options
            .update_option(
                "recently_activated",
                HookValue::Array(Vec::new()),
                HookValue::Bool(false),
            )
            .map_err(option_failed)?;
        Ok(Value::from(list_location.as_str()))
    });
    Given::Checked(location(p, result, &list_location))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dirname_as_php() {
        assert_eq!(
            dirname("wordpress-importer/wordpress-importer.php"),
            "wordpress-importer"
        );
        assert_eq!(dirname("a/b/c.php"), "a/b");
        assert_eq!(dirname("hello.php"), ".");
    }
}

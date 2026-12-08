//! The settings API's PHP functions, native: WordPress's arguments, defaults, globals, hooks and output. Also the PHP
//! adapters of the allowed options' ports ([`PhpAllowedOptionsSite`], [`PhpDeprecatedHook`]).

use std::rc::Rc;

use speedyspec_hooks::{Key, Value};
use speedyspec_php::native::NativeError;
use speedyspec_wp_hooks::WpHookApi;
use speedyspec_wp_hooks_contracts::{HookError, HookName, HookValue};
use speedyspec_wp_settings::{AllowedOptionsSite, DeprecatedHook, WpAllowedOptions, identical};

use crate::globals::error_entry;
use crate::php::{
    arg_or, call, call_hook, cast_array, echo, empty, exists, get, isset, key_of, native_error,
    push_global, read_global, require_args, set_path, string_of, string_value, translate, truthy,
    write_global,
};

fn s(text: &str) -> Value {
    Value::Str(text.to_owned())
}

/// `'misc'` and `'privacy'` pages were removed: `_deprecated_argument()` names the function, and the page moves to
/// `general` or `reading`.
fn moved_page(function: &str, page: Value) -> Result<Value, NativeError> {
    let (version, moved_to) = match &page {
        Value::Str(p) if p == "misc" => ("3.0.0", "general"),
        Value::Str(p) if p == "privacy" => ("3.5.0", "reading"),
        _ => return Ok(page),
    };
    let message =
        translate("The \"%s\" options group has been removed. Use another settings group.")?;
    let message = call("sprintf", &[message, page])?;
    call("_deprecated_argument", &[s(function), s(version), message])?;
    Ok(s(moved_to))
}

/// `array_merge( $defaults, $args )` for arrays: string keys replace in place, integer keys are appended renumbered.
fn array_merge(defaults: Vec<(Key, Value)>, args: Vec<(Key, Value)>) -> Vec<(Key, Value)> {
    let mut merged: Vec<(Key, Value)> = Vec::new();
    let mut next = 0;
    for (key, value) in defaults.into_iter().chain(args) {
        match key {
            Key::Int(_) => {
                merged.push((Key::Int(next), value));
                next += 1;
            }
            key => match merged.iter_mut().find(|(k, _)| *k == key) {
                Some((_, slot)) => *slot = value,
                None => merged.push((key, value)),
            },
        }
    }
    merged
}

/// `wp_parse_args( $args, $defaults )`: arrays merged here, anything else (a query string, an object) through
/// WordPress's own function.
fn parse_args(args: Value, defaults: Vec<(Key, Value)>) -> Result<Value, NativeError> {
    match args {
        Value::Array(items) => Ok(Value::Array(array_merge(defaults, items))),
        other => call("wp_parse_args", &[other, Value::Array(defaults)]),
    }
}

/// `add_settings_section( $id, $title, $callback, $page, $args = array() )`.
pub(crate) fn add_settings_section(args: &[Value]) -> Result<Value, NativeError> {
    require_args("add_settings_section", args, 4, false)?;
    let (id, title, callback) = (args[0].clone(), args[1].clone(), args[2].clone());
    let defaults = vec![
        (Key::Str("id".into()), id.clone()),
        (Key::Str("title".into()), title),
        (Key::Str("callback".into()), callback),
        (Key::Str("before_section".into()), s("")),
        (Key::Str("after_section".into()), s("")),
        (Key::Str("section_class".into()), s("")),
    ];
    let section = parse_args(arg_or(args, 4, Value::Array(Vec::new())), defaults)?;
    let page = moved_page("add_settings_section", args[3].clone())?;
    let path = [key_of(&page)?, key_of(&id)?];
    let sections = read_global("wp_settings_sections")?;
    write_global("wp_settings_sections", &set_path(sections, &path, section))?;
    Ok(Value::Null)
}

/// `add_settings_field( $id, $title, $callback, $page, $section = 'default', $args = array() )`.
pub(crate) fn add_settings_field(args: &[Value]) -> Result<Value, NativeError> {
    require_args("add_settings_field", args, 4, false)?;
    let page = moved_page("add_settings_field", args[3].clone())?;
    let section = arg_or(args, 4, s("default"));
    let field = Value::Array(vec![
        (Key::Str("id".into()), args[0].clone()),
        (Key::Str("title".into()), args[1].clone()),
        (Key::Str("callback".into()), args[2].clone()),
        (
            Key::Str("args".into()),
            arg_or(args, 5, Value::Array(Vec::new())),
        ),
    ]);
    let path = [key_of(&page)?, key_of(&section)?, key_of(&args[0])?];
    let fields = read_global("wp_settings_fields")?;
    write_global("wp_settings_fields", &set_path(fields, &path, field))?;
    Ok(Value::Null)
}

/// `add_settings_error( $setting, $code, $message, $type = 'error' )`.
pub(crate) fn add_settings_error(args: &[Value]) -> Result<Value, NativeError> {
    require_args("add_settings_error", args, 3, false)?;
    let entry = error_entry(
        args[0].clone(),
        args[1].clone(),
        args[2].clone(),
        arg_or(args, 3, s("error")),
    );
    push_global("wp_settings_errors", &entry)?;
    Ok(Value::Null)
}

/// `get_settings_errors( $setting = '', $sanitize = false )`.
pub(crate) fn get_settings_errors(args: &[Value]) -> Result<Value, NativeError> {
    let setting = arg_or(args, 0, s(""));
    if truthy(&arg_or(args, 1, Value::Bool(false))) {
        let value = call("get_option", std::slice::from_ref(&setting))?;
        call("sanitize_option", &[setting.clone(), value])?;
    }
    let updated = read_global("_GET")?;
    let updated = isset(&updated, &Key::Str("settings-updated".into())).is_some_and(truthy);
    if updated && truthy(&call("get_transient", &[s("settings_errors")])?) {
        let transient = call("get_transient", &[s("settings_errors")])?;
        let Value::Array(transient) = transient else {
            return Err(NativeError::throw(
                "TypeError",
                "array_merge(): Argument #2 must be of type array",
            ));
        };
        let current = cast_array(read_global("wp_settings_errors")?);
        write_global(
            "wp_settings_errors",
            &Value::Array(array_merge(current, transient)),
        )?;
        call("delete_transient", &[s("settings_errors")])?;
    }
    let errors = read_global("wp_settings_errors")?;
    if !truthy(&errors) {
        return Ok(Value::Array(Vec::new()));
    }
    if truthy(&setting) {
        let matching = cast_array(errors)
            .into_iter()
            .filter(|(_, details)| {
                let entry = get(details, &Key::Str("setting".into())).cloned();
                identical(&setting, &entry.unwrap_or(Value::Null))
            })
            .enumerate()
            .map(|(i, (_, details))| (Key::Int(i as i64), details))
            .collect();
        return Ok(Value::Array(matching));
    }
    Ok(errors)
}

/// PHP's `trim()` of a string conversion.
fn trimmed(value: &Value) -> Result<Vec<u8>, NativeError> {
    let bytes = string_of(value)?;
    let blank = |b: &u8| matches!(b, b' ' | b'\t' | b'\n' | b'\r' | b'\0' | b'\x0b');
    let start = bytes.iter().position(|b| !blank(b)).unwrap_or(bytes.len());
    let end = bytes
        .iter()
        .rposition(|b| !blank(b))
        .map_or(start, |e| e + 1);
    Ok(bytes[start..end].to_vec())
}

fn list(items: Vec<Value>) -> Value {
    Value::Array(
        items
            .into_iter()
            .enumerate()
            .map(|(i, v)| (Key::Int(i as i64), v))
            .collect(),
    )
}

/// `settings_errors( $setting = '', $sanitize = false, $hide_on_update = false )`.
pub(crate) fn settings_errors(args: &[Value]) -> Result<Value, NativeError> {
    if truthy(&arg_or(args, 2, Value::Bool(false))) {
        let get_vars = read_global("_GET")?;
        if !empty(get(&get_vars, &Key::Str("settings-updated".into()))) {
            return Ok(Value::Null);
        }
    }
    let errors =
        get_settings_errors(&[arg_or(args, 0, s("")), arg_or(args, 1, Value::Bool(false))])?;
    if !truthy(&errors) {
        return Ok(Value::Null);
    }
    let Value::Array(errors) = errors else {
        return Ok(Value::Null);
    };
    for (_, details) in errors {
        let field = |name: &str| {
            get(&details, &Key::Str(name.into()))
                .cloned()
                .unwrap_or(Value::Null)
        };
        let mut kind = trimmed(&field("type"))?;
        if kind == b"updated" {
            kind = b"success".to_vec();
        }
        let mut classes = vec![s("settings-error")];
        let known: [&[u8]; 4] = [b"error", b"success", b"warning", b"info"];
        if !known.contains(&kind.as_slice()) {
            classes.extend(kind.split(|b| *b == b' ').map(|c| string_value(c.to_vec())));
            kind = Vec::new();
        }
        let code = field("code");
        let css_id = [b"setting-error-".as_slice(), &string_of(&code)?].concat();
        let message = [
            b"<strong>".as_slice(),
            &string_of(&field("message"))?,
            b"</strong>",
        ]
        .concat();
        let notice = Value::Array(vec![
            (Key::Str("type".into()), string_value(kind)),
            (Key::Str("code".into()), code),
            (Key::Str("id".into()), string_value(css_id)),
            (Key::Str("paragraph_wrap".into()), Value::Bool(true)),
            (Key::Str("dismissible".into()), Value::Bool(true)),
            (Key::Str("additional_classes".into()), list(classes)),
        ]);
        call("wp_admin_notice", &[string_value(message), notice])?;
    }
    Ok(Value::Null)
}

/// `option_update_filter( $options )`.
pub(crate) fn option_update_filter(
    allowed: &WpAllowedOptions,
    args: &[Value],
) -> Result<Value, NativeError> {
    require_args("option_update_filter", args, 1, true)?;
    Ok(allowed.option_update_filter(args[0].clone()))
}

/// `add_allowed_options( $new_options, $options = '' )`.
pub(crate) fn add_allowed_options(
    allowed: &WpAllowedOptions,
    args: &[Value],
) -> Result<Value, NativeError> {
    require_args("add_allowed_options", args, 1, false)?;
    Ok(allowed.add_allowed_options(&args[0], arg_or(args, 1, s(""))))
}

/// `wp_get_allowed_options()`.
pub(crate) fn wp_get_allowed_options(allowed: &WpAllowedOptions) -> Result<Value, NativeError> {
    allowed.allowed_options_value().map_err(native_error)
}

/// `settings_fields( $option_group )`.
pub(crate) fn settings_fields(args: &[Value]) -> Result<Value, NativeError> {
    require_args("settings_fields", args, 1, true)?;
    let group = args[0].clone();
    let escaped = string_of(&call("esc_attr", std::slice::from_ref(&group))?)?;
    echo(
        [
            b"<input type='hidden' name='option_page' value='".as_slice(),
            &escaped,
            b"' />",
        ]
        .concat(),
    )?;
    echo(b"<input type=\"hidden\" name=\"action\" value=\"update\" />".to_vec())?;
    let action = [string_of(&group)?, b"-options".to_vec()].concat();
    call("wp_nonce_field", &[string_value(action)])?;
    Ok(Value::Null)
}

/// `do_settings_sections( $page )`.
pub(crate) fn do_settings_sections(args: &[Value]) -> Result<Value, NativeError> {
    require_args("do_settings_sections", args, 1, true)?;
    crate::render::do_settings_sections(&args[0]).map(|()| Value::Null)
}

/// `do_settings_fields( $page, $section )`.
pub(crate) fn do_settings_fields(args: &[Value]) -> Result<Value, NativeError> {
    require_args("do_settings_fields", args, 2, true)?;
    crate::render::do_settings_fields(&args[0], &args[1]).map(|()| Value::Null)
}

/// The site, through WordPress's helpers in PHP.
#[derive(Clone, Copy, Default)]
pub struct PhpAllowedOptionsSite;

impl AllowedOptionsSite for PhpAllowedOptionsSite {
    fn multisite(&self) -> bool {
        exists("is_multisite") && call("is_multisite", &[]).is_ok_and(|v| truthy(&v))
    }

    fn constant_defined(&self, name: &str) -> bool {
        call("defined", &[s(name)]).is_ok_and(|v| truthy(&v))
    }

    fn option(&self, name: &str) -> Result<HookValue, HookError> {
        call_hook("get_option", &[s(name)])
    }

    fn site_option(&self, name: &str) -> Result<HookValue, HookError> {
        call_hook("get_site_option", &[s(name)])
    }

    /// `is_utf8_charset()`; a release without it (before WordPress 6.6) is taken as UTF-8.
    fn is_utf8_charset(&self) -> Result<bool, HookError> {
        if !exists("is_utf8_charset") {
            return Ok(true);
        }
        call_hook("is_utf8_charset", &[]).map(|v| truthy(&v))
    }
}

/// `apply_filters_deprecated()` over the runtime's Hook API, which reports through WordPress's `_deprecated_hook()`;
/// the message is translated first, as WordPress's arguments are evaluated before the call.
pub struct PhpDeprecatedHook {
    pub hooks: Rc<WpHookApi>,
}

impl DeprecatedHook for PhpDeprecatedHook {
    fn apply(
        &self,
        hook: &str,
        value: HookValue,
        since: &str,
        replacement: &str,
        message: &str,
    ) -> Result<HookValue, HookError> {
        let message = if exists("__") {
            call_hook("__", &[s(message)])?
        } else {
            s(message)
        };
        self.hooks.apply_filters_deprecated(
            &HookName::from(hook),
            vec![value],
            &s(since),
            &s(replacement),
            &message,
        )
    }
}

//! WordPress's text domain loading functions as natives under WordPress's names (Adapter over
//! `speedyspec_wp_i18n::loading`): `load_textdomain()`, `unload_textdomain()`, `load_default_textdomain()`, the plugin,
//! mu-plugin, theme and child theme loaders, `_load_textdomain_just_in_time()`, `get_translations_for_domain()`,
//! `is_textdomain_loaded()`, `has_translation()`, `get_available_languages()`, `wp_get_installed_translations()`,
//! `wp_get_pomo_file_data()` and `wp_get_l10n_php_file_data()`.
//!
//! Each runs RC2's body in its order: hooks through the native Hook API with WordPress's arguments; the text domain
//! registry, the theme directories, the load conditions and the notices through their ports, resolved from the
//! container on every call (the registry's adapter calls `$wp_textdomain_registry`'s methods by dispatch);
//! `determine_locale()`, `WP_Translation_Controller`, `WP_Translations`, `NOOP_Translations`, `MO`,
//! `get_file_data()` and the file system functions by name. `$l10n` and `$l10n_unloaded` stay PHP globals, changed
//! in place as WordPress's statements change them; `get_translations_for_domain()`'s `static $noop_translations` is
//! one PHP reference per request that every domain without translations is bound to.

use std::cell::Cell;
use std::rc::Rc;

use speedyspec_hooks::{Key, Value};
use speedyspec_php::ext_php_rs::builders::FunctionBuilder;
use speedyspec_php::ext_php_rs::ffi::zend_reference;
use speedyspec_php::native::{self, NativeError, Param};
use speedyspec_wp_hooks_contracts::HookName;
use speedyspec_wp_i18n::loading::{
    available_language, installed_translation, jit_mofile, pomo_header_value,
    translation_candidates,
};
use speedyspec_wp_i18n_contracts::keys::{
    LOAD_CONTEXT, NOTICES, TEXT_DOMAIN_REGISTRY, THEME_DIRECTORIES,
};
use speedyspec_wp_i18n_contracts::{
    LoadContext, Notices, TextDomainRegistry, ThemeDirectories, TranslationFileData,
};

use crate::adapters::truthy;
use crate::effects::{call, call_method, native_error, php_string, port_error};
use crate::registry::key_of;
use crate::state::{Shared, shared};
use crate::zv::{self, ArrayKey, NewError};

type R = Result<Value, NativeError>;

/// The natives, each declared with RC2's parameter names and defaults so PHP places named arguments as it does for
/// WordPress's functions (`load_plugin_textdomain('x', plugin_rel_path: 'lang')`).
pub(crate) fn functions() -> Vec<FunctionBuilder<'static>> {
    let req = Param::required;
    let opt = Param::optional;
    vec![
        native::function_with_params(
            "load_textdomain",
            &[req("domain"), req("mofile"), opt("locale", "null")],
            load_textdomain,
        ),
        native::function_with_params(
            "unload_textdomain",
            &[req("domain"), opt("reloadable", "false")],
            unload_textdomain,
        ),
        native::function_with_params(
            "load_default_textdomain",
            &[opt("locale", "null")],
            load_default_textdomain,
        ),
        native::function_with_params(
            "load_plugin_textdomain",
            &[
                req("domain"),
                opt("deprecated", "false"),
                opt("plugin_rel_path", "false"),
            ],
            load_plugin_textdomain,
        ),
        native::function_with_params(
            "load_muplugin_textdomain",
            &[req("domain"), opt("mu_plugin_rel_path", "''")],
            load_muplugin_textdomain,
        ),
        native::function_with_params(
            "load_theme_textdomain",
            &[req("domain"), opt("path", "false")],
            load_theme_textdomain,
        ),
        native::function_with_params(
            "load_child_theme_textdomain",
            &[req("domain"), opt("path", "false")],
            load_child_theme_textdomain,
        ),
        native::function_with_params(
            "_load_textdomain_just_in_time",
            &[req("domain")],
            load_textdomain_just_in_time,
        ),
        native::function_with_params(
            crate::loading_fast::GET_TRANSLATIONS,
            &[req("domain")],
            get_translations_for_domain,
        ),
        native::function_with_params(
            crate::loading_fast::IS_LOADED,
            &[req("domain")],
            is_textdomain_loaded,
        ),
        native::function_with_params(
            "has_translation",
            &[
                req("singular"),
                opt("textdomain", "'default'"),
                opt("locale", "null"),
            ],
            has_translation,
        ),
        native::function_with_params(
            "get_available_languages",
            &[opt("dir", "null")],
            get_available_languages,
        ),
        native::function_with_params(
            "wp_get_installed_translations",
            &[req("type")],
            wp_get_installed_translations,
        ),
        native::function_with_params(
            "wp_get_pomo_file_data",
            &[req("po_file")],
            wp_get_pomo_file_data,
        ),
        native::function_with_params(
            "wp_get_l10n_php_file_data",
            &[req("php_file")],
            wp_get_l10n_php_file_data,
        ),
    ]
}

// --- arguments and values -----------------------------------------------------------------------------------------

/// The `i`th argument, or the parameter's default.
fn arg_or(args: &[Value], i: usize, default: Value) -> Value {
    args.get(i).cloned().unwrap_or(default)
}

fn arg(args: &[Value], i: usize) -> Value {
    arg_or(args, i, Value::Null)
}

/// PHP's "Too few arguments" for a function called with fewer than its `required` parameters.
fn required(
    args: &[Value],
    function: &str,
    required: usize,
    total: usize,
) -> Result<(), NativeError> {
    if args.len() >= required {
        return Ok(());
    }
    let bound = if required == total {
        "exactly"
    } else {
        "at least"
    };
    Err(NativeError::throw(
        "ArgumentCountError",
        format!(
            "Too few arguments to function {function}(), {} passed and {bound} {required} expected",
            args.len()
        ),
    ))
}

fn str(s: &str) -> Value {
    Value::Str(s.to_owned())
}

fn is_string(v: &Value) -> bool {
    matches!(v, Value::Str(_) | Value::Bytes(_))
}

/// `true === $v`.
fn is_true(v: &Value) -> bool {
    matches!(v, Value::Bool(true))
}

/// `false !== $v`.
fn not_false(v: &Value) -> bool {
    !matches!(v, Value::Bool(false))
}

/// `(string) $v`: a string stays as it is (bytes included); an array or object goes through PHP's `strval()`.
fn string_cast(v: Value) -> Result<Value, NativeError> {
    match v {
        Value::Str(_) | Value::Bytes(_) => Ok(v),
        Value::Array(_) | Value::Opaque(_) => call("strval", &[v]).map_err(port_error),
        other => Ok(Value::Str(php_string(&other))),
    }
}

/// The array key PHP makes of `$domain` (`$l10n[ $domain ]`).
fn offset(v: &Value) -> Result<ArrayKey, NativeError> {
    Ok(match v {
        Value::Str(s) => ArrayKey::string(s.as_bytes()),
        Value::Bytes(b) => ArrayKey::string(b),
        Value::Int(n) => ArrayKey::Int(*n),
        Value::Bool(b) => ArrayKey::Int(i64::from(*b)),
        Value::Float(f) => ArrayKey::Int(*f as i64),
        Value::Null => ArrayKey::Str(Vec::new()),
        Value::Array(_) | Value::Opaque(_) => {
            return Err(NativeError::throw("TypeError", "Illegal offset type"));
        }
    })
}

/// `$domain` as the key of an `isset( $a[ $domain ] )`: an array or object is PHP 8.3's `TypeError` for an `isset()`
/// offset, which names the value's type (an object's class).
fn isset_offset(v: &Value) -> Result<ArrayKey, NativeError> {
    match v {
        Value::Array(_) => Err(isset_offset_error("array")),
        Value::Opaque(_) => {
            let class = php("get_debug_type", std::slice::from_ref(v))?;
            Err(isset_offset_error(&php_string(&class)))
        }
        other => offset(other),
    }
}

fn isset_offset_error(type_name: &str) -> NativeError {
    NativeError::throw(
        "TypeError",
        format!("Cannot access offset of type {type_name} in isset or empty"),
    )
}

fn state() -> Result<Rc<Shared>, NativeError> {
    shared().ok_or_else(|| NativeError::throw("Error", "the translation area is not installed"))
}

/// A port from the container, resolved on this call (PHP may rebind it).
fn port<P: ?Sized + 'static>(key: &str) -> Result<Rc<P>, NativeError> {
    state()?
        .container
        .make_port::<P>(key)
        .map_err(|e| NativeError::throw("Error", format!("{key}: {e}")))
}

/// `apply_filters()`: the result read (a PHP string or array a callback passed through comes back carried, not
/// converted).
fn filter(hook: &str, value: Value, args: Vec<Value>) -> R {
    let filtered = state()?
        .api
        .filter(hook, value, args)
        .map_err(native_error)?;
    Ok(filtered.read().into_owned())
}

fn action(hook: &str, args: Vec<Value>) -> Result<(), NativeError> {
    state()?.api.action(hook, args).map_err(native_error)
}

fn php(function: &str, args: &[Value]) -> R {
    call(function, args).map_err(port_error)
}

fn method(object: &Value, name: &str, args: &[Value]) -> R {
    call_method(object, name, args).map_err(port_error)
}

/// `$v instanceof $class` for a value read from `$l10n`.
fn instance_of(v: &Value, class: &str) -> Result<bool, NativeError> {
    if !matches!(v, Value::Opaque(_)) {
        return Ok(false);
    }
    php("is_a", &[v.clone(), str(class)]).map(|r| truthy(&r))
}

fn constant(name: &str) -> R {
    php("constant", &[str(name)])
}

/// `WP_Translation_Controller::get_instance()`.
fn controller() -> R {
    php("WP_Translation_Controller::get_instance", &[])
}

fn list(items: impl IntoIterator<Item = Value>) -> Value {
    Value::Array(
        items
            .into_iter()
            .enumerate()
            .map(|(i, v)| (Key::Int(i as i64), v))
            .collect(),
    )
}

// --- the globals --------------------------------------------------------------------------------------------------

/// `$l10n[ $domain ]` when set (`isset()`: not null).
fn l10n_get(key: &ArrayKey) -> Option<Value> {
    speedyspec_php::global_array_get("l10n", &key.bytes()).filter(|v| !matches!(v, Value::Null))
}

fn cannot_use_as_array() -> NativeError {
    NativeError::throw("Error", "Cannot use a scalar value as an array")
}

/// `$l10n_unloaded = (array) $l10n_unloaded;`.
fn cast_unloaded() -> Result<(), NativeError> {
    let current = speedyspec_php::global("l10n_unloaded").unwrap_or(Value::Null);
    let cast = match current {
        Value::Array(_) => return Ok(()),
        Value::Null => Value::Array(Vec::new()),
        Value::Opaque(_) => php("get_mangled_object_vars", &[current])?,
        scalar => list([scalar]),
    };
    speedyspec_php::set_global("l10n_unloaded", &cast)
        .map_err(|e| NativeError::throw("Error", e.to_string()))
}

/// `isset( $l10n_unloaded[ $domain ] )`.
fn is_unloaded(key: &ArrayKey) -> bool {
    speedyspec_php::global_array_get("l10n_unloaded", &key.bytes())
        .is_some_and(|v| !matches!(v, Value::Null))
}

/// `$l10n_unloaded[ $domain ] = true;`.
fn mark_unloaded(key: &ArrayKey) -> Result<(), NativeError> {
    let mut t = speedyspec_php::ext_php_rs::types::Zval::new();
    t.set_bool(true);
    if zv::global_array_set("l10n_unloaded", key, t) {
        Ok(())
    } else {
        Err(cannot_use_as_array())
    }
}

thread_local! {
    /// `get_translations_for_domain()`'s `static $noop_translations`: (request generation, the PHP reference that
    /// holds the `NOOP_Translations` object). Never released: it lives as long as the request's heap.
    static NOOP: Cell<(u64, usize)> = const { Cell::new((0, 0)) };
}

/// The request's `$noop_translations` reference: `if ( null === $noop_translations ) { $noop_translations = new
/// NOOP_Translations(); }`, so a `null` written through a bound `$l10n` entry is replaced, as in WordPress.
fn noop_reference() -> Result<*mut zend_reference, NativeError> {
    let generation = state()?.generation.get();
    let (made_in, r) = NOOP.with(Cell::get);
    if made_in == generation && r != 0 {
        let r = r as *mut zend_reference;
        if zv::reference_is_null(r) {
            zv::reference_assign(r, construct("NOOP_Translations", &mut [])?);
        }
        return Ok(r);
    }
    let object = construct("NOOP_Translations", &mut [])?;
    let r = zv::new_reference(object);
    NOOP.with(|n| n.set((generation, r as usize)));
    Ok(r)
}

/// `new $class( ...$args )`.
fn construct(
    class: &str,
    args: &mut [speedyspec_php::ext_php_rs::types::Zval],
) -> Result<speedyspec_php::ext_php_rs::types::Zval, NativeError> {
    zv::new_object(class, args).map_err(|e| match e {
        NewError::NoClass => NativeError::throw("Error", format!("Class \"{class}\" not found")),
        NewError::Thrown => NativeError::Silent,
    })
}

/// A string as a zval.
fn string_zval(v: &Value) -> speedyspec_php::ext_php_rs::types::Zval {
    match v {
        Value::Bytes(b) => zv::string_zval(b),
        other => zv::string_zval(php_string(other).as_bytes()),
    }
}

// --- the functions ------------------------------------------------------------------------------------------------

/// `load_textdomain( $domain, $mofile, $locale = null )`.
fn load_textdomain(args: &[Value]) -> R {
    required(args, "load_textdomain", 2, 3)?;
    let (domain, mut mofile, mut locale) = (arg(args, 0), arg(args, 1), arg(args, 2));
    cast_unloaded()?;
    if !is_string(&domain) {
        return Ok(Value::Bool(false));
    }
    let key = offset(&domain)?;

    let loaded = filter(
        "pre_load_textdomain",
        Value::Null,
        vec![domain.clone(), mofile.clone(), locale.clone()],
    )?;
    if !matches!(loaded, Value::Null) {
        if is_true(&loaded) {
            zv::global_array_unset("l10n_unloaded", &key);
        }
        return Ok(loaded);
    }

    let plugin_override = filter(
        "override_load_textdomain",
        Value::Bool(false),
        vec![domain.clone(), mofile.clone(), locale.clone()],
    )?;
    if truthy(&plugin_override) {
        zv::global_array_unset("l10n_unloaded", &key);
        return Ok(Value::Bool(true));
    }

    action("load_textdomain", vec![domain.clone(), mofile.clone()])?;
    mofile = filter("load_textdomain_mofile", mofile, vec![domain.clone()])?;

    if !truthy(&locale) {
        locale = php("determine_locale", &[])?;
    }

    let i18n_controller = controller()?;
    method(
        &i18n_controller,
        "set_locale",
        std::slice::from_ref(&locale),
    )?;

    let preferred = filter("translation_file_format", str("php"), vec![domain.clone()])?;
    let format = match &preferred {
        Value::Str(f) if f == "mo" => "mo",
        _ => "php",
    };
    let candidates = translation_candidates(&php_string(&mofile), format);
    let last = candidates.len() - 1;
    let files = candidates.into_iter().enumerate().map(|(i, f)| {
        if i == last {
            mofile.clone()
        } else {
            Value::Str(f)
        }
    });

    for file in files {
        let file = string_cast(filter(
            "load_translation_file",
            file,
            vec![domain.clone(), locale.clone()],
        )?)?;
        let success = method(
            &i18n_controller,
            "load_file",
            &[file.clone(), domain.clone(), locale.clone()],
        )?;
        if !truthy(&success) {
            continue;
        }
        if let Some(entry) = l10n_get(&key)
            && instance_of(&entry, "MO")?
        {
            let filename = method(&entry, "get_filename", &[])?;
            method(
                &i18n_controller,
                "load_file",
                &[filename, domain.clone(), locale.clone()],
            )?;
        }

        // Unset NOOP_Translations reference in get_translations_for_domain().
        zv::global_array_unset("l10n", &key);
        let controller_object = zv::object_of(&i18n_controller).ok_or_else(|| {
            NativeError::throw("TypeError", "the translation controller is not an object")
        })?;
        let translations = construct(
            "WP_Translations",
            &mut [zv::object_zval(controller_object), string_zval(&domain)],
        )?;
        if !zv::global_array_set("l10n", &key, translations) {
            return Err(cannot_use_as_array());
        }

        let directory = php("dirname", &[file])?;
        port::<dyn TextDomainRegistry>(TEXT_DOMAIN_REGISTRY)?
            .set(
                &php_string(&domain),
                &php_string(&locale),
                Some(&php_string(&directory)),
            )
            .map_err(port_error)?;
        return Ok(Value::Bool(true));
    }
    Ok(Value::Bool(false))
}

/// `unload_textdomain( $domain, $reloadable = false )`.
fn unload_textdomain(args: &[Value]) -> R {
    required(args, "unload_textdomain", 1, 2)?;
    let (domain, reloadable) = (arg(args, 0), arg_or(args, 1, Value::Bool(false)));
    cast_unloaded()?;

    let plugin_override = filter(
        "override_unload_textdomain",
        Value::Bool(false),
        vec![domain.clone(), reloadable.clone()],
    )?;
    if truthy(&plugin_override) {
        if !truthy(&reloadable) {
            mark_unloaded(&offset(&domain)?)?;
        }
        return Ok(Value::Bool(true));
    }

    action(
        "unload_textdomain",
        vec![domain.clone(), reloadable.clone()],
    )?;

    // Since multiple locales are supported, reloadable text domains don't actually need to be unloaded.
    if !truthy(&reloadable) {
        method(
            &controller()?,
            "unload_textdomain",
            std::slice::from_ref(&domain),
        )?;
    }

    let key = offset(&domain)?;
    let Some(entry) = l10n_get(&key) else {
        return Ok(Value::Bool(false));
    };
    if instance_of(&entry, "NOOP_Translations")? {
        zv::global_array_unset("l10n", &key);
        return Ok(Value::Bool(false));
    }
    zv::global_array_unset("l10n", &key);
    if !truthy(&reloadable) {
        mark_unloaded(&key)?;
    }
    Ok(Value::Bool(true))
}

/// `load_default_textdomain( $locale = null )`.
fn load_default_textdomain(args: &[Value]) -> R {
    let mut locale = arg(args, 0);
    if matches!(locale, Value::Null) {
        locale = php("determine_locale", &[])?;
    }

    // Unload previously loaded strings so we can switch translations.
    unload_textdomain(&[str("default"), Value::Bool(true)])?;

    let context = port::<dyn LoadContext>(LOAD_CONTEXT)?;
    let lang_dir = context.lang_dir().map_err(port_error)?;
    let code = php_string(&locale);
    let load = |file: String| load_textdomain(&[str("default"), Value::Str(file), locale.clone()]);

    let loaded = load(format!("{lang_dir}/{code}.mo"))?;

    let network = context.is_multisite().map_err(port_error)?
        || context.installing_network().map_err(port_error)?;
    if network
        && !truthy(&php(
            "file_exists",
            &[Value::Str(format!("{lang_dir}/admin-{code}.mo"))],
        )?)
    {
        load(format!("{lang_dir}/ms-{code}.mo"))?;
        return Ok(loaded);
    }

    if context.admin_strings_wanted().map_err(port_error)? {
        load(format!("{lang_dir}/admin-{code}.mo"))?;
    }

    if context.is_network_admin().map_err(port_error)?
        || context.installing_network().map_err(port_error)?
    {
        load(format!("{lang_dir}/admin-network-{code}.mo"))?;
    }

    Ok(loaded)
}

/// What the plugin, mu-plugin and theme loaders end with: the custom path registered, and a just-in-time attempt's
/// `NOOP_Translations` entry reset so it can be tried again.
fn register_custom_path(domain: &Value, path: &Value) -> R {
    port::<dyn TextDomainRegistry>(TEXT_DOMAIN_REGISTRY)?
        .set_custom_path(&php_string(domain), &php_string(path))
        .map_err(port_error)?;
    let key = offset(domain)?;
    if let Some(entry) = l10n_get(&key)
        && instance_of(&entry, "NOOP_Translations")?
    {
        zv::global_array_unset("l10n", &key);
    }
    Ok(Value::Bool(true))
}

/// PHP's `trim( $s, '/' )`, `ltrim( $s, '/' )`.
fn trim_slashes(v: &Value, left_only: bool) -> String {
    let s = php_string(v);
    if left_only {
        s.trim_start_matches('/').to_owned()
    } else {
        s.trim_matches('/').to_owned()
    }
}

/// `load_plugin_textdomain( $domain, $deprecated = false, $plugin_rel_path = false )`.
fn load_plugin_textdomain(args: &[Value]) -> R {
    required(args, "load_plugin_textdomain", 1, 3)?;
    let domain = arg(args, 0);
    let deprecated = arg_or(args, 1, Value::Bool(false));
    let plugin_rel_path = arg_or(args, 2, Value::Bool(false));
    if !is_string(&domain) {
        return Ok(Value::Bool(false));
    }
    let path = if not_false(&plugin_rel_path) {
        format!(
            "{}/{}",
            php_string(&constant("WP_PLUGIN_DIR")?),
            trim_slashes(&plugin_rel_path, false)
        )
    } else if not_false(&deprecated) {
        port::<dyn Notices>(NOTICES)?
            .deprecated_argument("load_plugin_textdomain", "2.7.0")
            .map_err(port_error)?;
        format!(
            "{}{}",
            php_string(&constant("ABSPATH")?),
            trim_slashes(&deprecated, false)
        )
    } else {
        php_string(&constant("WP_PLUGIN_DIR")?)
    };
    register_custom_path(&domain, &Value::Str(path))
}

/// `load_muplugin_textdomain( $domain, $mu_plugin_rel_path = '' )`.
fn load_muplugin_textdomain(args: &[Value]) -> R {
    required(args, "load_muplugin_textdomain", 1, 2)?;
    let domain = arg(args, 0);
    if !is_string(&domain) {
        return Ok(Value::Bool(false));
    }
    let path = format!(
        "{}/{}",
        php_string(&constant("WPMU_PLUGIN_DIR")?),
        trim_slashes(&arg_or(args, 1, str("")), true)
    );
    register_custom_path(&domain, &Value::Str(path))
}

/// `load_theme_textdomain( $domain, $path = false )`.
fn load_theme_textdomain(args: &[Value]) -> R {
    required(args, "load_theme_textdomain", 1, 2)?;
    let domain = arg(args, 0);
    let mut path = arg_or(args, 1, Value::Bool(false));
    if !is_string(&domain) {
        return Ok(Value::Bool(false));
    }
    if !truthy(&path) {
        path = Value::Str(
            port::<dyn ThemeDirectories>(THEME_DIRECTORIES)?
                .template()
                .map_err(port_error)?,
        );
    }
    register_custom_path(&domain, &path)
}

/// `load_child_theme_textdomain( $domain, $path = false )`.
fn load_child_theme_textdomain(args: &[Value]) -> R {
    required(args, "load_child_theme_textdomain", 1, 2)?;
    let domain = arg(args, 0);
    let mut path = arg_or(args, 1, Value::Bool(false));
    if !truthy(&path) {
        path = Value::Str(
            port::<dyn ThemeDirectories>(THEME_DIRECTORIES)?
                .stylesheet()
                .map_err(port_error)?,
        );
    }
    load_theme_textdomain(&[domain, path])
}

/// The just-in-time notice's text (`__()` of WordPress's message, with the domain and `init`).
const TOO_EARLY: &str = "Translation loading for the %1$s domain was triggered too early. This is usually an indicator for some code in the plugin or theme running too early. Translations should be loaded at the %2$s action or later.";

/// `_load_textdomain_just_in_time( $domain )`.
fn load_textdomain_just_in_time(args: &[Value]) -> R {
    required(args, "_load_textdomain_just_in_time", 1, 1)?;
    let domain = arg(args, 0);
    cast_unloaded()?;

    // Short-circuit if domain is 'default' which is reserved for core.
    if matches!(&domain, Value::Str(d) if d == "default") || is_unloaded(&isset_offset(&domain)?) {
        return Ok(Value::Bool(false));
    }

    let registry = port::<dyn TextDomainRegistry>(TEXT_DOMAIN_REGISTRY)?;
    let name = php_string(&domain);
    if !registry.has(&name).map_err(port_error)? {
        return Ok(Value::Bool(false));
    }

    let locale = php("determine_locale", &[])?;
    let code = php_string(&locale);
    let Some(path) = registry
        .get(&name, &code)
        .map_err(port_error)?
        .filter(|p| !p.is_empty() && p != "0")
    else {
        return Ok(Value::Bool(false));
    };

    let hooks = state()?.api.hooks().clone();
    let after_setup_theme = str("after_setup_theme");
    if !hooks.doing_filter(Some(&after_setup_theme))
        && hooks
            .did_action(&HookName::new(after_setup_theme))
            .map_err(|e| native_error(e.into()))?
            == 0
    {
        let message = php(
            "sprintf",
            &[
                php("__", &[str(TOO_EARLY)])?,
                Value::Str(format!("<code>{name}</code>")),
                str("<code>init</code>"),
            ],
        )?;
        port::<dyn Notices>(NOTICES)?
            .doing_it_wrong(
                "_load_textdomain_just_in_time",
                &php_string(&message),
                "6.7.0",
            )
            .map_err(port_error)?;
    }

    // Themes with their language directory outside of WP_LANG_DIR have a different file name.
    let themes = port::<dyn ThemeDirectories>(THEME_DIRECTORIES)?;
    let template = php(
        "trailingslashit",
        &[Value::Str(themes.template().map_err(port_error)?)],
    )?;
    let stylesheet = php(
        "trailingslashit",
        &[Value::Str(themes.stylesheet().map_err(port_error)?)],
    )?;
    let mofile = jit_mofile(
        &path,
        &name,
        &code,
        &php_string(&template),
        &php_string(&stylesheet),
    );
    load_textdomain(&[domain, Value::Str(mofile), locale])
}

/// `get_translations_for_domain( $domain )`.
fn get_translations_for_domain(args: &[Value]) -> R {
    required(args, "get_translations_for_domain", 1, 1)?;
    let domain = arg(args, 0);
    let key = isset_offset(&domain)?;
    if let Some(entry) = l10n_get(&key) {
        return Ok(entry);
    }
    if truthy(&load_textdomain_just_in_time(&[domain])?)
        && let Some(entry) = l10n_get(&key)
    {
        return Ok(entry);
    }

    let noop = noop_reference()?;
    if !zv::global_array_set_reference("l10n", &key, noop) {
        return Err(cannot_use_as_array());
    }
    // `return $noop_translations;`: the value the reference holds, read back through the entry just bound to it.
    l10n_get(&key).ok_or_else(|| NativeError::throw("Error", "the translations entry was not set"))
}

/// `is_textdomain_loaded( $domain )`.
fn is_textdomain_loaded(args: &[Value]) -> R {
    required(args, "is_textdomain_loaded", 1, 1)?;
    let loaded = match l10n_get(&isset_offset(&arg(args, 0))?) {
        Some(entry) => !instance_of(&entry, "NOOP_Translations")?,
        None => false,
    };
    Ok(Value::Bool(loaded))
}

/// A `string` parameter in coercive mode: scalars become strings; anything else is PHP's TypeError.
fn string_param(v: &Value, function: &str, position: usize, name: &str) -> R {
    match v {
        Value::Str(_) | Value::Bytes(_) => Ok(v.clone()),
        Value::Int(_) | Value::Float(_) | Value::Bool(_) => Ok(Value::Str(php_string(v))),
        other => Err(NativeError::throw(
            "TypeError",
            format!(
                "{function}(): Argument #{position} (${name}) must be of type string, {} given",
                type_name(other)
            ),
        )),
    }
}

fn type_name(v: &Value) -> &'static str {
    match v {
        Value::Null => "null",
        Value::Array(_) => "array",
        _ => "object",
    }
}

/// `has_translation( string $singular, string $textdomain = 'default', ?string $locale = null ): bool`.
fn has_translation(args: &[Value]) -> R {
    required(args, "has_translation", 1, 3)?;
    let singular = string_param(&arg(args, 0), "has_translation", 1, "singular")?;
    let textdomain = string_param(
        &arg_or(args, 1, str("default")),
        "has_translation",
        2,
        "textdomain",
    )?;
    let locale = match arg(args, 2) {
        Value::Null => Value::Null,
        other => string_param(&other, "has_translation", 3, "locale")?,
    };
    let found = method(
        &controller()?,
        "has_translation",
        &[singular, textdomain, locale],
    )?;
    Ok(Value::Bool(truthy(&found)))
}

/// `get_available_languages( $dir = null )`.
fn get_available_languages(args: &[Value]) -> R {
    let dir = arg(args, 0);
    let path = match &dir {
        Value::Null => Value::Str(crate::adapters::lang_dir().map_err(port_error)?),
        other => other.clone(),
    };
    let files = port::<dyn TextDomainRegistry>(TEXT_DOMAIN_REGISTRY)?
        .language_files_from_path(&php_string(&path))
        .map_err(port_error)?;

    // array_unique(): the first of each, under the key it had.
    let mut languages: Vec<(Key, Value)> = Vec::new();
    let mut seen: Vec<String> = Vec::new();
    for (i, language) in files
        .iter()
        .filter_map(|f| available_language(f))
        .enumerate()
    {
        if seen.contains(&language) {
            continue;
        }
        seen.push(language.clone());
        languages.push((Key::Int(i as i64), Value::Str(language)));
    }
    filter(
        "get_available_languages",
        Value::Array(languages),
        vec![dir],
    )
}

/// `$array[ $a ][ $b ] = $value` on an ordered PHP array value (keys as PHP makes them).
fn set_nested(array: &mut Vec<(Key, Value)>, a: &str, b: &str, value: Value) {
    let (ka, kb) = (key_of(a), key_of(b));
    let index = match array.iter().position(|(k, _)| *k == ka) {
        Some(i) => i,
        None => {
            array.push((ka, Value::Array(Vec::new())));
            array.len() - 1
        }
    };
    let Value::Array(inner) = &mut array[index].1 else {
        return;
    };
    match inner.iter_mut().find(|(k, _)| *k == kb) {
        Some((_, slot)) => *slot = value,
        None => inner.push((kb, value)),
    }
}

/// PHP's `substr_replace( $s, $with, -$n )`.
fn replace_tail(s: &str, n: usize, with: &str) -> String {
    let keep = s.len().saturating_sub(n);
    let mut out = s.as_bytes()[..keep].to_vec();
    out.extend_from_slice(with.as_bytes());
    String::from_utf8_lossy(&out).into_owned()
}

/// `wp_get_installed_translations( $type )`.
fn wp_get_installed_translations(args: &[Value]) -> R {
    required(args, "wp_get_installed_translations", 1, 1)?;
    let kind = match arg(args, 0) {
        Value::Str(t) if t == "themes" || t == "plugins" || t == "core" => t,
        _ => return Ok(Value::Array(Vec::new())),
    };
    let lang_dir = crate::adapters::lang_dir().map_err(port_error)?;
    let dir = if kind == "core" {
        lang_dir
    } else {
        format!("{lang_dir}/{kind}")
    };
    if !truthy(&php("is_dir", &[Value::Str(dir.clone())])?) {
        return Ok(Value::Array(Vec::new()));
    }
    let files = port::<dyn TextDomainRegistry>(TEXT_DOMAIN_REGISTRY)?
        .language_files_from_path(&dir)
        .map_err(port_error)?;

    let mut language_data: Vec<(Key, Value)> = Vec::new();
    for file in files {
        let Some((textdomain, language)) = installed_translation(&file) else {
            continue;
        };
        let exists = |path: &str| -> Result<bool, NativeError> {
            php("file_exists", &[Value::Str(path.to_owned())]).map(|v| truthy(&v))
        };
        let data = if file.ends_with(".mo") {
            let pofile = replace_tail(&file, ".mo".len(), ".po");
            if !exists(&pofile)? {
                continue;
            }
            wp_get_pomo_file_data(&[Value::Str(pofile)])?
        } else {
            let pofile = replace_tail(&file, ".l10n.php".len(), ".po");
            // If both a PO and a PHP file exist, prefer the PO file.
            if exists(&pofile)? {
                continue;
            }
            wp_get_l10n_php_file_data(&[Value::Str(file)])?
        };
        set_nested(&mut language_data, &textdomain, &language, data);
    }
    Ok(Value::Array(language_data))
}

/// The four headers as WordPress returns them.
fn file_data(data: TranslationFileData) -> Value {
    Value::Array(vec![
        (
            Key::Str("POT-Creation-Date".into()),
            Value::Str(data.pot_creation_date),
        ),
        (
            Key::Str("PO-Revision-Date".into()),
            Value::Str(data.po_revision_date),
        ),
        (
            Key::Str("Project-Id-Version".into()),
            Value::Str(data.project_id_version),
        ),
        (Key::Str("X-Generator".into()), Value::Str(data.x_generator)),
    ])
}

/// The four headers' names, as `wp_get_pomo_file_data()` returns them and as a `.l10n.php` file keys them.
const HEADERS: [(&str, &str); 4] = [
    ("POT-Creation-Date", "pot-creation-date"),
    ("PO-Revision-Date", "po-revision-date"),
    ("Project-Id-Version", "project-id-version"),
    ("X-Generator", "x-generator"),
];

fn with_headers(mut value: impl FnMut(&str, &str) -> String) -> TranslationFileData {
    let [a, b, c, d] = HEADERS.map(|(po, php)| value(po, php));
    TranslationFileData {
        pot_creation_date: a,
        po_revision_date: b,
        project_id_version: c,
        x_generator: d,
    }
}

fn field<'a>(array: &'a Value, name: &str) -> Option<&'a Value> {
    let key = key_of(name);
    match array {
        Value::Array(items) => items.iter().find(|(k, _)| *k == key).map(|(_, v)| v),
        _ => None,
    }
}

/// `wp_get_pomo_file_data( $po_file )`.
fn wp_get_pomo_file_data(args: &[Value]) -> R {
    required(args, "wp_get_pomo_file_data", 1, 1)?;
    let wanted = Value::Array(
        HEADERS
            .iter()
            .map(|(po, _)| (Key::Str((*po).into()), Value::Str(format!("\"{po}"))))
            .collect(),
    );
    let headers = php("get_file_data", &[arg(args, 0), wanted])?;
    Ok(file_data(with_headers(|po, _| {
        pomo_header_value(&field(&headers, po).map(php_string).unwrap_or_default())
    })))
}

/// A PHP single-quoted string literal of `s`.
fn php_literal(s: &str) -> String {
    format!("'{}'", s.replace('\\', "\\\\").replace('\'', "\\'"))
}

/// `wp_get_l10n_php_file_data( $php_file )`: the file `include`d by PHP in a function scope of its own, as
/// WordPress reads it.
fn wp_get_l10n_php_file_data(args: &[Value]) -> R {
    required(args, "wp_get_l10n_php_file_data", 1, 1)?;
    let file = php_string(&string_cast(arg(args, 0))?);
    let included = speedyspec_php::eval(
        "speedyspec://wp-i18n/l10n-php-file-data",
        // A static closure: the file sees only `$php_file`, never the calling function's variables or `$this`.
        &format!(
            "return (static function ($php_file) {{ return include $php_file; }})({});",
            php_literal(&file)
        ),
    )
    .map_err(|e| match e {
        speedyspec_php::PhpError::Exception { class, message, .. } => {
            NativeError::throw(&class, message)
        }
        other => NativeError::throw("Error", other.to_string()),
    })?;
    // (array) include $php_file;
    let data = match included {
        Value::Array(_) => included,
        Value::Null => Value::Array(Vec::new()),
        Value::Opaque(_) => php("get_mangled_object_vars", &[included])?,
        scalar => list([scalar]),
    };
    Ok(file_data(with_headers(|_, php_header| {
        match field(&data, php_header) {
            Some(v @ (Value::Str(_) | Value::Bytes(_))) => php_string(v),
            _ => String::new(),
        }
    })))
}

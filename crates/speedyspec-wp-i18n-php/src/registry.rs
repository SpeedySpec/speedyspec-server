//! `WP_Textdomain_Registry`'s methods as natives (`SpeedySpec\WpI18n\Native\registry_*`), over the rules in
//! `speedyspec_wp_i18n::registry` (Adapter).
//!
//! The PHP object is the state: each native reads the object's protected arrays into a [`RegistryState`], applies
//! one rule, and writes the arrays it changed back onto the object from inside its class scope. Nothing is kept in
//! Rust between calls. Where WordPress calls `$this->...()`, the native calls the object's method through PHP
//! dispatch, so a subclass's override runs; WordPress's own functions (`wp_cache_get()`, `glob()`, `md5()`,
//! `wp_list_pluck()`, `add_action()`) are called by name, and its filters go through the native Hook API.

use speedyspec_hooks::{Key, Value};
use speedyspec_php::ext_php_rs::builders::FunctionBuilder;
use speedyspec_php::ext_php_rs::ffi::{ext_php_rs_executor_globals, zend_class_entry, zend_object};
use speedyspec_php::ext_php_rs::types::{ZendHashTable, ZendObject, Zval};
use speedyspec_php::native::{self, NativeError};
use speedyspec_wp_i18n::{I18nError, RegistryState, language_file_list};

use crate::effects::{call, call_method, native_error, php_string, port_error};
use crate::state::shared;

const NATIVE: &str = "SpeedySpec\\WpI18n\\Native\\";

/// `get_language_files_from_path()`'s cache group.
const CACHE_GROUP: &str = "translation_files";

/// `HOUR_IN_SECONDS`, the cached listing's lifetime.
const CACHE_EXPIRY: i64 = 3600;

type R = Result<Value, NativeError>;

pub(crate) fn functions() -> Vec<FunctionBuilder<'static>> {
    let f =
        |name: &str, body: fn(&[Value]) -> R| native::function(&format!("{NATIVE}{name}"), body);
    vec![
        f("registry_init", init),
        f("registry_get", get),
        f("registry_has", has),
        f("registry_set", set),
        f("registry_set_custom_path", set_custom_path),
        f("registry_language_files", language_files),
        f("registry_invalidate", invalidate),
        f("registry_paths_for_domain", paths_for_domain),
        f("registry_path_from_lang_dir", path_from_lang_dir),
    ]
}

fn arg(args: &[Value], i: usize) -> Value {
    args.get(i).cloned().unwrap_or(Value::Null)
}

fn string(args: &[Value], i: usize) -> String {
    args.get(i).map(php_string).unwrap_or_default()
}

/// `init()`: `add_action( 'upgrader_process_complete', array( $this, 'invalidate_mo_files_cache' ), 10, 2 )`.
fn init(args: &[Value]) -> R {
    call(
        "add_action",
        &[
            Value::Str("upgrader_process_complete".into()),
            method_callable(&arg(args, 0), "invalidate_mo_files_cache"),
            Value::Int(10),
            Value::Int(2),
        ],
    )
    .map_err(port_error)?;
    Ok(Value::Null)
}

/// `get( $domain, $locale )`: the stored directory (`$this->all[ $domain ][ $locale ] ?? ...`), else the one found
/// in the language directories, through the `lang_dir_for_domain` filter.
fn get(args: &[Value]) -> R {
    let object = arg(args, 0);
    let (domain, locale) = (string(args, 1), string(args, 2));
    let vars = Vars::of(&object)?;
    let stored = vars
        .get("all")
        .and_then(|all| entry(all, &domain))
        .and_then(|locales| entry(locales, &locale))
        .filter(|path| !matches!(path, Value::Null))
        .cloned();
    let path = match stored {
        Some(path) => path,
        None => resolve(&object, &domain, &locale)?,
    };
    let api = shared()
        .ok_or_else(|| NativeError::throw("Error", "the translation area is not installed"))?
        .api
        .clone();
    api.filter(
        "lang_dir_for_domain",
        path,
        vec![Value::Str(domain), Value::Str(locale)],
    )
    .map_err(native_error)
}

/// `has( $domain )`.
fn has(args: &[Value]) -> R {
    let state = Vars::of(&arg(args, 0))?.state();
    Ok(Value::Bool(state.has(&string(args, 1))))
}

/// `set( $domain, $locale, $path )`: `$path` as PHP tests it (falsy is a failed lookup).
fn set(args: &[Value]) -> R {
    let object = arg(args, 0);
    let mut state = Vars::of(&object)?.state();
    let path = args.get(3).and_then(path_of);
    state.set(&string(args, 1), &string(args, 2), path.as_deref());
    assign(&object, &state, &[Array::All, Array::Current])?;
    Ok(Value::Null)
}

/// `set_custom_path( $domain, $path )`.
fn set_custom_path(args: &[Value]) -> R {
    let object = arg(args, 0);
    let mut state = Vars::of(&object)?.state();
    state.set_custom_path(&string(args, 1), &string(args, 2));
    assign(
        &object,
        &state,
        &[Array::All, Array::Current, Array::CustomPaths],
    )?;
    Ok(Value::Null)
}

/// `get_paths_for_domain( $domain )`.
fn paths_for_domain(args: &[Value]) -> R {
    let state = Vars::of(&arg(args, 0))?.state();
    let paths = state.paths_for_domain(&string(args, 1), &lang_dir().map_err(port_error)?);
    Ok(list(paths))
}

/// `get_path_from_lang_dir( $domain, $locale )`.
fn path_from_lang_dir(args: &[Value]) -> R {
    resolve(&arg(args, 0), &string(args, 1), &string(args, 2))
}

/// `get_path_from_lang_dir()`: each location listed with `$this->get_language_files_from_path()`, the answer
/// recorded with `$this->set()`, both by dispatch as WordPress calls them.
fn resolve(object: &Value, domain: &str, locale: &str) -> R {
    let mut state = Vars::of(object)?.state();
    let lang_dir = lang_dir().map_err(port_error)?;
    let path = state
        .resolve(domain, locale, &lang_dir, |location| {
            let files = call_method(
                object,
                "get_language_files_from_path",
                &[Value::Str(location.to_owned())],
            )
            .map_err(I18nError::Port)?;
            Ok(strings(&files))
        })
        .map_err(native_error)?;
    let path = path.map_or(Value::Bool(false), Value::Str);
    call_method(
        object,
        "set",
        &[
            Value::Str(domain.to_owned()),
            Value::Str(locale.to_owned()),
            path.clone(),
        ],
    )
    .map_err(port_error)?;
    Ok(path)
}

/// `get_language_files_from_path( $path )`: the `pre_get_language_files_from_path` filter's answer, else the cached
/// listing when it is a list of strings, else the directory's `*.mo` then `*.l10n.php` files (cached for an hour).
fn language_files(args: &[Value]) -> R {
    let path = format!("{}/", string(args, 0).trim_end_matches('/'));
    let api = shared()
        .ok_or_else(|| NativeError::throw("Error", "the translation area is not installed"))?
        .api
        .clone();
    let files = api
        .filter(
            "pre_get_language_files_from_path",
            Value::Null,
            vec![Value::Str(path.clone())],
        )
        .map_err(native_error)?;
    if !matches!(files, Value::Null) {
        return Ok(files);
    }
    let key = call("md5", &[Value::Str(path.clone())]).map_err(port_error)?;
    let group = Value::Str(CACHE_GROUP.into());
    let cached = call("wp_cache_get", &[key.clone(), group.clone()]).map_err(port_error)?;
    if let Value::Array(items) = &cached
        && items
            .iter()
            .all(|(_, v)| matches!(v, Value::Str(_) | Value::Bytes(_)))
    {
        return Ok(cached);
    }
    let globbed = |pattern: &str| -> Result<Option<Vec<String>>, NativeError> {
        match call("glob", &[Value::Str(format!("{path}{pattern}"))]).map_err(port_error)? {
            Value::Array(items) => Ok(Some(items.iter().map(|(_, v)| php_string(v)).collect())),
            _ => Ok(None),
        }
    };
    let mo = globbed("*.mo")?.unwrap_or_default();
    let php = globbed("*.l10n.php")?.unwrap_or_default();
    let files = list(language_file_list(mo, php));
    call(
        "wp_cache_set",
        &[key, files.clone(), group, Value::Int(CACHE_EXPIRY)],
    )
    .map_err(port_error)?;
    Ok(files)
}

/// `invalidate_mo_files_cache( $upgrader, $hook_extra )`: after a translation update, forgets the cached listings
/// of the plugins', themes' or core language directory, by the updated translations' types.
fn invalidate(args: &[Value]) -> R {
    let extra = arg(args, 0);
    let field = |name: &str| match &extra {
        Value::Array(items) => items
            .iter()
            .find(|(k, _)| matches!(k, Key::Str(s) if s == name))
            .map(|(_, v)| v.clone()),
        _ => None,
    };
    let is_translation = matches!(field("type"), Some(Value::Str(t)) if t == "translation");
    let translations = field("translations").unwrap_or(Value::Null);
    if !is_translation || matches!(&translations, Value::Array(items) if items.is_empty()) {
        return Ok(Value::Null);
    }
    let types =
        call("wp_list_pluck", &[translations, Value::Str("type".into())]).map_err(port_error)?;
    let Value::Array(types) = types else {
        return Ok(Value::Null);
    };
    // array_unique(): the first of each value, compared as strings.
    let mut seen: Vec<String> = Vec::new();
    for (_, t) in &types {
        let as_string = php_string(t);
        if seen.contains(&as_string) {
            continue;
        }
        seen.push(as_string);
        // switch: a loose comparison, so `true` is the first case.
        let dir = match t {
            Value::Bool(true) => "/plugins/",
            Value::Str(s) if s == "plugin" => "/plugins/",
            Value::Str(s) if s == "theme" => "/themes/",
            _ => "/",
        };
        let key = call(
            "md5",
            &[Value::Str(format!(
                "{}{dir}",
                lang_dir().map_err(port_error)?
            ))],
        )
        .map_err(port_error)?;
        call("wp_cache_delete", &[key, Value::Str(CACHE_GROUP.into())]).map_err(port_error)?;
    }
    Ok(Value::Null)
}

/// `WP_LANG_DIR`, read as WordPress reads it (an error when it is not defined).
fn lang_dir() -> Result<String, speedyspec_wp_i18n_contracts::PortError> {
    call("constant", &[Value::Str("WP_LANG_DIR".into())]).map(|v| php_string(&v))
}

/// `array( $object, $method )`.
pub(crate) fn method_callable(object: &Value, method: &str) -> Value {
    Value::Array(vec![
        (Key::Int(0), object.clone()),
        (Key::Int(1), Value::Str(method.to_owned())),
    ])
}

/// A PHP list of strings.
fn list(items: Vec<String>) -> Value {
    Value::Array(
        items
            .into_iter()
            .enumerate()
            .map(|(i, s)| (Key::Int(i as i64), Value::Str(s)))
            .collect(),
    )
}

/// The strings of a listing (anything else never equals a file path); nothing for a value that is not an array.
pub(crate) fn strings(files: &Value) -> Vec<String> {
    match files {
        Value::Array(items) => items
            .iter()
            .filter_map(|(_, v)| match v {
                Value::Str(s) => Some(s.clone()),
                Value::Bytes(b) => Some(String::from_utf8_lossy(b).into_owned()),
                _ => None,
            })
            .collect(),
        _ => Vec::new(),
    }
}

/// A path as `set()` tests it: PHP-falsy values are none.
fn path_of(v: &Value) -> Option<String> {
    match v {
        Value::Null | Value::Bool(false) => None,
        Value::Int(0) => None,
        Value::Float(f) if *f == 0.0 => None,
        Value::Array(items) if items.is_empty() => None,
        Value::Array(_) => Some("Array".into()),
        other => Some(php_string(other)),
    }
}

/// The PHP array key a string is (`"12"` is the integer key 12).
fn key_of(s: &str) -> Key {
    let canonical = s == "0"
        || (!s.starts_with('0')
            && !s.starts_with("-0")
            && s.strip_prefix('-')
                .unwrap_or(s)
                .bytes()
                .all(|b| b.is_ascii_digit())
            && !s.strip_prefix('-').unwrap_or(s).is_empty());
    match s.parse::<i64>() {
        Ok(n) if canonical => Key::Int(n),
        _ => Key::Str(s.to_owned()),
    }
}

fn key_text(k: &Key) -> String {
    match k {
        Key::Int(n) => n.to_string(),
        Key::Str(s) => s.clone(),
    }
}

/// `$array[ $key ]` for a PHP array value.
fn entry<'a>(array: &'a Value, key: &str) -> Option<&'a Value> {
    let key = key_of(key);
    match array {
        Value::Array(items) => items.iter().find(|(k, _)| *k == key).map(|(_, v)| v),
        _ => None,
    }
}

/// A stored path: a string, or a failed lookup (`None`) for `false` and anything PHP-falsy.
fn stored_path(v: &Value) -> Option<String> {
    path_of(v)
}

/// The object's properties as seen from inside its class (`get_mangled_object_vars()`).
struct Vars(Vec<(Key, Value)>);

impl Vars {
    fn of(object: &Value) -> Result<Vars, NativeError> {
        match call("get_mangled_object_vars", std::slice::from_ref(object)).map_err(port_error)? {
            Value::Array(items) => Ok(Vars(items)),
            _ => Ok(Vars(Vec::new())),
        }
    }

    /// A protected property (or one a subclass made public).
    fn get(&self, name: &str) -> Option<&Value> {
        let protected = format!("\0*\0{name}");
        self.0
            .iter()
            .find(|(k, _)| matches!(k, Key::Str(s) if *s == protected))
            .or_else(|| {
                self.0
                    .iter()
                    .find(|(k, _)| matches!(k, Key::Str(s) if s == name))
            })
            .map(|(_, v)| v)
    }

    fn state(&self) -> RegistryState {
        let mut state = RegistryState::default();
        if let Some(Value::Array(domains)) = self.get("all") {
            for (domain, locales) in domains {
                let entry = state.all.entry(key_text(domain)).or_default();
                if let Value::Array(locales) = locales {
                    for (locale, path) in locales {
                        entry.insert(key_text(locale), stored_path(path));
                    }
                }
            }
        }
        if let Some(Value::Array(domains)) = self.get("current") {
            for (domain, path) in domains {
                // isset() does not see a null entry.
                if !matches!(path, Value::Null) {
                    state.current.insert(key_text(domain), stored_path(path));
                }
            }
        }
        if let Some(Value::Array(domains)) = self.get("custom_paths") {
            for (domain, path) in domains {
                state
                    .custom_paths
                    .insert(key_text(domain), php_string(path));
            }
        }
        state
    }
}

/// The registry's arrays a rule may change.
#[derive(Clone, Copy)]
enum Array {
    All,
    Current,
    CustomPaths,
}

fn path_zval(path: &Option<String>) -> Zval {
    match path {
        Some(p) => crate::zv::string_zval(p.as_bytes()),
        None => {
            let mut z = Zval::new();
            z.set_bool(false);
            z
        }
    }
}

fn insert(table: &mut ZendHashTable, key: &str, value: Zval) {
    let inserted = match key_of(key) {
        Key::Int(n) => table.insert(n, value),
        Key::Str(s) => table.insert(s.as_str(), value),
    };
    debug_assert!(inserted.is_ok());
}

fn table_zval<'a, V: 'a>(
    entries: impl Iterator<Item = (&'a String, &'a V)>,
    value: impl Fn(&V) -> Zval,
) -> Zval {
    let mut table = ZendHashTable::new();
    for (k, v) in entries {
        insert(&mut table, k, value(v));
    }
    let mut z = Zval::new();
    z.set_hashtable(table);
    z
}

impl Array {
    fn name(self) -> &'static str {
        match self {
            Array::All => "all",
            Array::Current => "current",
            Array::CustomPaths => "custom_paths",
        }
    }

    fn zval(self, state: &RegistryState) -> Zval {
        match self {
            Array::All => table_zval(state.all.iter(), |locales| {
                table_zval(locales.iter(), path_zval)
            }),
            Array::Current => table_zval(state.current.iter(), path_zval),
            Array::CustomPaths => table_zval(state.custom_paths.iter(), |p| {
                crate::zv::string_zval(p.as_bytes())
            }),
        }
    }
}

/// The live object behind a PHP object value.
fn object_of(object: &Value) -> Option<*mut zend_object> {
    let handle = usize::try_from(speedyspec_php::object_id(object)?).ok()?;
    // SAFETY: executor globals are live while a request runs; the value holds a reference to the object, so its
    // bucket is in range and holds it (an invalid bucket has its lowest bit set).
    unsafe {
        let store = &(*ext_php_rs_executor_globals()).objects_store;
        if handle >= store.top as usize {
            return None;
        }
        let obj = *store.object_buckets.add(handle);
        (!obj.is_null() && (obj as usize) & 1 == 0).then_some(obj)
    }
}

/// `EG(fake_scope)` set to a class while the guard lives, and put back when it drops (a panic included).
struct FakeScope(*const zend_class_entry);

impl FakeScope {
    /// # Safety
    ///
    /// A request is open, on the engine's thread.
    unsafe fn enter(scope: *const zend_class_entry) -> FakeScope {
        // SAFETY: forwarded from the caller; executor globals are live.
        unsafe {
            let eg = ext_php_rs_executor_globals();
            let saved = (*eg).fake_scope;
            (*eg).fake_scope = scope;
            FakeScope(saved)
        }
    }
}

impl Drop for FakeScope {
    fn drop(&mut self) {
        // SAFETY: the guard was made while a request was open, on this thread, and lives inside that call.
        unsafe { (*ext_php_rs_executor_globals()).fake_scope = self.0 };
    }
}

/// Writes `arrays` from `state` onto the object's properties, from inside the object's class scope (so protected
/// properties are written as the class's own methods write them).
fn assign(object: &Value, state: &RegistryState, arrays: &[Array]) -> Result<(), NativeError> {
    let obj = object_of(object)
        .ok_or_else(|| NativeError::throw("TypeError", "the registry is not an object"))?;
    for array in arrays {
        let value = array.zval(state);
        // SAFETY: the object is live (the value holds it); fake_scope is the engine's own way of writing a property
        // as a class's code would (zend_update_property), and the guard restores it however the write ends.
        let written = unsafe {
            let _scope = FakeScope::enter((*obj).ce);
            (*obj.cast::<ZendObject>()).set_property(array.name(), value)
        };
        if written.is_err() {
            return Err(NativeError::throw(
                "Error",
                format!("cannot write WP_Textdomain_Registry::${}", array.name()),
            ));
        }
        if crate::zv::exception_pending() {
            return Err(NativeError::Silent);
        }
    }
    Ok(())
}

//! The plugin catalog: `get_plugins()`, `get_plugin_data()`, `get_mu_plugins()`, `get_dropins()`, `_get_dropins()`,
//! `get_plugin_files()`, `wp_get_plugin_file_editable_extensions()` and `wp_clean_plugins_cache()`
//! (wp-admin/includes/plugin.php and file.php, WordPress 7.2-RC2).
//!
//! Cache-Aside: `get_plugins()` reads the `plugins`/`plugins` object cache entry and scans the plugins directory only
//! on a miss, storing back the array WordPress stores (folder => file => header array), so PHP code reading
//! `wp_cache_get( 'plugins', 'plugins' )` sees WordPress's shape.

use std::any::Any;
use std::cell::RefCell;
use std::ffi::OsStr;
use std::fmt;
use std::fs;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use speedyspec_php_serialize::semantics::{
    is_empty, set, to_array, to_php_int, to_php_string, unset,
};
use speedyspec_php_serialize::{PhpKey, PhpValue, from_hook_value, to_hook_value};
use speedyspec_wp_file_header::read_head;
use speedyspec_wp_hooks_contracts::{HookApi, HookError, HookName, HookValue, Key};
use speedyspec_wp_kses_contracts::{Kses, KsesError};
use speedyspec_wp_object_cache_contracts::{ObjectCache, ObjectCacheError};
use speedyspec_wp_plugins_contracts::{
    Dropin, PHP_ERROR_CODE, PHP_EXCEPTION_CODE, PluginCatalog, PluginData, PluginEnvironment,
    PluginError, PluginFile, PluginTextDomains,
};
use speedyspec_wp_text_contracts::{Diagnostics, TextError};

use crate::headers::{PluginHeaders, file_data, string_key, truthy};
use crate::markup::markup_translate;
use crate::paths::{PluginPaths, dirname};
use crate::sort::strnatcasecmp;

/// `get_plugin_files()`'s default `plugin_files_exclusions`.
const FILE_EXCLUSIONS: [&str; 4] = ["CVS", "node_modules", "vendor", "bower_components"];

/// `list_files()`'s depth in `get_plugin_files()`.
const LIST_LEVELS: u32 = 100;

/// `wp_get_plugin_file_editable_extensions()`'s `$default_types`.
const EDITABLE_EXTENSIONS: [&str; 33] = [
    "bash", "conf", "css", "diff", "htm", "html", "http", "inc", "include", "js", "mjs", "json",
    "jsx", "less", "md", "patch", "php", "php3", "php4", "php5", "php7", "phps", "phtml", "sass",
    "scss", "sh", "sql", "svg", "text", "txt", "xml", "yaml", "yml",
];

/// `_get_dropins()`'s rows for every site: file, description (untranslated), constant (`None` for `true`).
const DROPINS: [(&str, &str, Option<&str>); 8] = [
    (
        "advanced-cache.php",
        "Advanced caching plugin.",
        Some("WP_CACHE"),
    ),
    ("db.php", "Custom database class.", None),
    ("db-error.php", "Custom database error message.", None),
    ("install.php", "Custom installation script.", None),
    ("maintenance.php", "Custom maintenance message.", None),
    ("object-cache.php", "External object cache.", None),
    ("php-error.php", "Custom PHP error message.", None),
    (
        "fatal-error-handler.php",
        "Custom PHP fatal error handler.",
        None,
    ),
];

/// `_get_dropins()`'s multisite rows.
const MULTISITE_DROPINS: [(&str, &str, Option<&str>); 4] = [
    (
        "sunrise.php",
        "Executed before Multisite is loaded.",
        Some("SUNRISE"),
    ),
    ("blog-deleted.php", "Custom site deleted message.", None),
    ("blog-inactive.php", "Custom site inactive message.", None),
    ("blog-suspended.php", "Custom site suspended message.", None),
];

/// `plugin_basename()` over the `$wp_plugin_paths` map, wherever that map lives.
///
/// [`PluginPaths`] in a `RefCell` is the plain implementation; the PHP layer implements it over the
/// `$wp_plugin_paths` global so the catalog sees the same map PHP code writes.
pub trait Basenames {
    /// `plugin_basename( $file )`. It sorts the map in place, as `arsort()` does.
    fn basename(&self, file: &str) -> String;
}

impl Basenames for RefCell<PluginPaths> {
    fn basename(&self, file: &str) -> String {
        self.borrow_mut().basename(file)
    }
}

/// How a catalog read failed: what PHP would have thrown, kept so the caller can rethrow it.
#[derive(Debug, Clone)]
pub enum CatalogError {
    /// A hook callback threw (its payload is the PHP exception).
    Hook(HookError),
    /// The object cache refused a key.
    Cache(ObjectCacheError),
    /// `_deprecated_argument()` threw.
    Diagnostics(TextError),
    /// PHP's `TypeError`, with its message.
    Type(String),
    /// A hook answered a value Rust can't read (a live PHP object).
    Foreign(String),
    /// PHP's `Error`, with its message.
    Error(String),
    /// `wp_kses()` failed (a kses hook or callback threw).
    Kses(KsesError),
}

impl fmt::Display for CatalogError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            CatalogError::Hook(e) => write!(f, "{e}"),
            CatalogError::Cache(e) => write!(f, "{e}"),
            CatalogError::Diagnostics(e) => write!(f, "{e}"),
            CatalogError::Type(m) | CatalogError::Foreign(m) | CatalogError::Error(m) => {
                f.write_str(m)
            }
            CatalogError::Kses(e) => write!(f, "{e}"),
        }
    }
}

impl std::error::Error for CatalogError {}

impl From<HookError> for CatalogError {
    fn from(e: HookError) -> Self {
        CatalogError::Hook(e)
    }
}

impl From<ObjectCacheError> for CatalogError {
    fn from(e: ObjectCacheError) -> Self {
        CatalogError::Cache(e)
    }
}

impl From<TextError> for CatalogError {
    fn from(e: TextError) -> Self {
        CatalogError::Diagnostics(e)
    }
}

/// What the catalog reads through.
pub struct CatalogDeps {
    /// The plugin directories, multisite, translation and the update cache.
    pub env: Rc<dyn PluginEnvironment>,
    /// The `plugins`/`plugins` entry.
    pub cache: Rc<dyn ObjectCache>,
    /// `extra_plugin_headers`, `plugin_files_exclusions` and `editable_extensions`.
    pub hooks: Rc<dyn HookApi>,
    /// `_deprecated_argument()` for the `Site Wide Only` header.
    pub diagnostics: Rc<dyn Diagnostics>,
    /// `plugin_basename()`.
    pub paths: Rc<dyn Basenames>,
    /// `wp_kses()` on the header fields, for markup and translation.
    pub kses: Rc<dyn Kses>,
    /// The plugin's own text domain, loaded before its header is translated.
    pub text_domains: Rc<dyn PluginTextDomains>,
    /// Which throwables are PHP `Error`s.
    pub throwables: Rc<dyn Throwables>,
}

/// Tells a PHP `Error` from any other throwable, so [`PluginCatalog`] failures get the right `WP_Error` code. The
/// domain sees thrown objects only as opaque payloads; the PHP layer answers `instanceof Error`.
pub trait Throwables {
    /// Whether `payload` (the thrown object a port's failure carries, as `HookError::payload` holds it: the thrown
    /// value itself, a `HookValue`, for a PHP bridge) is a PHP `Error` (`$thrown instanceof Error`); false for any
    /// other throwable.
    fn is_error(&self, payload: &dyn Any) -> bool;
}

/// A throw as the driving ports report it: a `WP_Error`-shaped [`PluginError`] coded [`PHP_ERROR_CODE`] for a PHP
/// `Error` or [`PHP_EXCEPTION_CODE`] for any other throwable, with the throwable's message and no data. A failure
/// without a thrown object is an engine-level failure, so it is coded as an `Error`.
pub(crate) fn thrown_error(
    throwables: &dyn Throwables,
    payload: Option<&dyn Any>,
    message: String,
) -> PluginError {
    let is_error = payload.is_none_or(|p| throwables.is_error(p));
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

/// The plugin catalog.
pub struct Catalog {
    deps: CatalogDeps,
}

/// The `plugins`/`plugins` cache value as `get_plugins()` holds it after `if ( ! $cache_plugins ) $cache_plugins =
/// array();`: an array, or a truthy value PHP indexes as it is (a string by its offsets; any other scalar refuses
/// the write).
enum CachedPlugins {
    Array(Vec<(Key, HookValue)>),
    /// A truthy string.
    Str(Vec<u8>),
    /// `true`, a non-zero int or float.
    Scalar,
}

impl CachedPlugins {
    fn from_value(value: HookValue) -> Result<Self, CatalogError> {
        Ok(match value {
            HookValue::Array(items) if items.is_empty() => CachedPlugins::Array(Vec::new()),
            HookValue::Array(items) => CachedPlugins::Array(items),
            HookValue::Str(s) => Self::string(s.into_bytes()),
            HookValue::Bytes(b) => Self::string(b),
            HookValue::Null | HookValue::Bool(false) | HookValue::Int(0) => {
                CachedPlugins::Array(Vec::new())
            }
            // 0.0 and -0.0 are falsy (a float pattern compares with ==).
            HookValue::Float(0.0) => CachedPlugins::Array(Vec::new()),
            HookValue::Bool(true) | HookValue::Int(_) | HookValue::Float(_) => {
                CachedPlugins::Scalar
            }
            HookValue::Opaque(_) => {
                return Err(CatalogError::Foreign(
                    "the plugins cache holds an object Rust can't index".to_owned(),
                ));
            }
        })
    }

    fn string(bytes: Vec<u8>) -> Self {
        if bytes.is_empty() || bytes == b"0" {
            CachedPlugins::Array(Vec::new())
        } else {
            CachedPlugins::Str(bytes)
        }
    }

    /// A string offset: an int key from the front, or a negative one from the back; `None` outside the string.
    fn offset(len: usize, i: i64) -> Option<usize> {
        let at = if i < 0 { len as i64 + i } else { i };
        (0..len as i64).contains(&at).then_some(at as usize)
    }

    /// `isset( $cache_plugins[ $key ] )`, answering the value it finds.
    fn isset(&self, key: &Key) -> Option<HookValue> {
        match (self, key) {
            (CachedPlugins::Array(items), key) => items
                .iter()
                .find(|(k, _)| k == key)
                .filter(|(_, v)| !matches!(&*v.read(), HookValue::Null))
                .map(|(_, v)| v.clone()),
            // "abc"[0] is "a"; a string key into a string is never set.
            (CachedPlugins::Str(s), Key::Int(i)) => Self::offset(s.len(), *i).map(|at| {
                let c = vec![s[at]];
                String::from_utf8(c.clone()).map_or(HookValue::Bytes(c), HookValue::Str)
            }),
            _ => None,
        }
    }

    /// `$cache_plugins[ $key ] = $list;`.
    fn assign(&mut self, key: Key, list: HookValue) -> Result<(), CatalogError> {
        match (self, key) {
            (CachedPlugins::Array(items), key) => {
                match items.iter_mut().find(|(k, _)| *k == key) {
                    Some(slot) => slot.1 = list,
                    None => items.push((key, list)),
                }
                Ok(())
            }
            (CachedPlugins::Scalar, _) => Err(CatalogError::Error(
                "Cannot use a scalar value as an array".to_owned(),
            )),
            (CachedPlugins::Str(_), Key::Str(_)) => Err(CatalogError::Type(
                "Cannot access offset of type string on string".to_owned(),
            )),
            (CachedPlugins::Str(s), Key::Int(i)) => {
                // The array becomes "Array" (with a warning) and its first byte is written. Past the end, the
                // string is padded with spaces; before the start, PHP warns and writes nothing.
                if i >= 0 {
                    let at = i as usize;
                    if s.len() <= at {
                        s.resize(at + 1, b' ');
                    }
                    s[at] = b'A';
                } else if let Some(at) = Self::offset(s.len(), i) {
                    s[at] = b'A';
                }
                Ok(())
            }
        }
    }

    fn into_value(self) -> HookValue {
        match self {
            CachedPlugins::Array(items) => HookValue::Array(items),
            CachedPlugins::Str(s) => {
                String::from_utf8(s.clone()).map_or(HookValue::Bytes(s), HookValue::Str)
            }
            CachedPlugins::Scalar => HookValue::Null,
        }
    }
}

/// A path as PHP's bytes.
fn bytes(path: &Path) -> Vec<u8> {
    path.as_os_str().as_bytes().to_vec()
}

/// PHP's bytes as a path.
fn path(bytes: &[u8]) -> PathBuf {
    PathBuf::from(OsStr::from_bytes(bytes))
}

fn join(dir: &[u8], name: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(dir.len() + 1 + name.len());
    out.extend_from_slice(dir);
    out.push(b'/');
    out.extend_from_slice(name);
    out
}

/// `readdir()` over `dir`, every entry but `.` and `..`, in the directory's own order; `None` when `opendir()`
/// fails.
fn read_dir(dir: &[u8]) -> Option<Vec<Vec<u8>>> {
    let entries = fs::read_dir(path(dir)).ok()?;
    Some(
        entries
            .filter_map(Result::ok)
            .map(|e| e.file_name().as_bytes().to_vec())
            .collect(),
    )
}

/// `is_dir()`, following links.
fn is_dir(p: &[u8]) -> bool {
    path(p).is_dir()
}

/// `is_readable()`.
fn is_readable(p: &[u8]) -> bool {
    fs::File::open(path(p)).is_ok()
}

fn lossy(b: &[u8]) -> String {
    String::from_utf8_lossy(b).into_owned()
}

/// `sprintf()` for `%s`, `%N$s` and `%%`, which is all `get_plugin_data()`'s message uses; a missing argument reads
/// as `""`.
pub(crate) fn sprintf(format: &str, args: &[&str]) -> String {
    render(format, args).0
}

/// PHP's `sprintf()` for `%s`, `%d`, their positional forms (`%1$s`, `%2$d`) and `%%`, failing as PHP does when an
/// argument is missing: the `ArgumentCountError` message (`3 arguments are required, 2 given`).
///
/// `%d` reads its argument as `(int)` reads a string (`"12abc"` is 12).
pub(crate) fn try_sprintf(format: &str, args: &[&str]) -> Result<String, String> {
    match render(format, args) {
        (out, None) => Ok(out),
        (_, Some(argnum)) => Err(format!(
            "{} arguments are required, {} given",
            argnum.saturating_add(2),
            args.len() + 1
        )),
    }
}

/// The formatted string, a missing argument as `""`, and the highest missing argument's index.
fn render(format: &str, args: &[&str]) -> (String, Option<usize>) {
    let mut out = String::with_capacity(format.len());
    let mut missing = None;
    let mut next = 0usize;
    let mut rest = format;
    let mut put = |out: &mut String, at: usize, conversion: u8| match args.get(at) {
        Some(arg) if conversion == b'd' => {
            out.push_str(&to_php_int(&PhpValue::Str(arg.as_bytes().to_vec())).to_string());
        }
        Some(arg) => out.push_str(arg),
        None => {
            // PHP counts from the highest argument the format names, not the first missing one.
            missing = Some(missing.map_or(at, |m: usize| m.max(at)));
        }
    };
    while let Some(at) = rest.find('%') {
        out.push_str(&rest[..at]);
        let spec = &rest[at + 1..];
        if let Some(after) = spec.strip_prefix('%') {
            out.push('%');
            rest = after;
        } else if let Some(c @ (b's' | b'd')) = spec.bytes().next() {
            put(&mut out, next, c);
            next += 1;
            rest = &spec[1..];
        } else {
            let digits = spec.bytes().take_while(u8::is_ascii_digit).count();
            let conversion = spec[digits..]
                .strip_prefix('$')
                .and_then(|s| s.bytes().next().filter(|c| matches!(c, b's' | b'd')));
            match conversion {
                Some(c) if digits > 0 => {
                    let n: usize = spec[..digits].parse().unwrap_or(0);
                    put(&mut out, n.wrapping_sub(1), c);
                    rest = &spec[digits + 2..];
                }
                _ => {
                    out.push('%');
                    rest = spec;
                }
            }
        }
    }
    out.push_str(rest);
    (out, missing)
}

/// `uasort( $list, '_sort_uname_callback' )`: stable, by `Name` with `strnatcasecmp()`.
fn sort_by_name(list: &mut [(PhpKey, PhpValue)]) {
    let name = |entry: &PhpValue| match entry {
        PhpValue::Array(items) => speedyspec_php_serialize::semantics::get(items, "Name")
            .map(to_php_string)
            .unwrap_or_default(),
        _ => Vec::new(),
    };
    list.sort_by(|(_, a), (_, b)| strnatcasecmp(name(a), name(b)));
}

fn key_bytes(key: &PhpKey) -> Vec<u8> {
    match key {
        PhpKey::Int(i) => i.to_string().into_bytes(),
        PhpKey::Str(s) => s.clone(),
    }
}

/// A PHP list of strings.
fn php_list(items: &[&str]) -> Vec<(PhpKey, PhpValue)> {
    (0i64..)
        .zip(items)
        .map(|(i, item)| (PhpKey::Int(i), PhpValue::Str(item.as_bytes().to_vec())))
        .collect()
}

/// `$array[ $key ] = $value`, in place or appended.
fn assign(list: &mut Vec<(PhpKey, PhpValue)>, key: PhpKey, value: PhpValue) {
    match list.iter_mut().find(|(k, _)| *k == key) {
        Some(slot) => slot.1 = value,
        None => list.push((key, value)),
    }
}

/// A PHP array key as the Hook API carries it.
fn hook_key(key: &PhpKey) -> Key {
    match key {
        PhpKey::Int(i) => Key::Int(*i),
        PhpKey::Str(s) => Key::Str(lossy(s)),
    }
}

impl Catalog {
    /// A catalog over its ports.
    #[must_use]
    pub fn new(deps: CatalogDeps) -> Self {
        Self { deps }
    }

    /// A catalog failure as the [`PluginCatalog`] port reports it: a `WP_Error`-shaped [`PluginError`] coded
    /// [`PHP_ERROR_CODE`] for a PHP `Error` or [`PHP_EXCEPTION_CODE`] for any other throwable, with the throwable's
    /// message and no data.
    ///
    /// A failure that carries a thrown object is classified by [`Throwables::is_error`]. One without (a TypeError
    /// or `Error` the domain raises itself, a cache key PHP can't use, a value Rust can't read, a Rust-side hook or
    /// kses failure) is an engine-level failure, so it is coded as an `Error`.
    #[must_use]
    pub fn plugin_error(&self, error: &CatalogError) -> PluginError {
        let payload: Option<&dyn Any> = match error {
            CatalogError::Hook(e) => e.payload.as_deref(),
            CatalogError::Diagnostics(e) => e.payload.as_deref(),
            CatalogError::Kses(KsesError::Foreign { payload, .. }) => Some(&*payload.0),
            _ => None,
        };
        let message = match error {
            CatalogError::Hook(e) => e.message.clone(),
            CatalogError::Diagnostics(e) => e.message.clone(),
            CatalogError::Kses(KsesError::Foreign { message, .. }) => message.clone(),
            other => other.to_string(),
        };
        thrown_error(&*self.deps.throwables, payload, message)
    }

    /// `apply_filters( $hook, $value, ...$args )` over PHP values.
    fn filter(
        &self,
        hook: &str,
        value: PhpValue,
        args: &[PhpValue],
    ) -> Result<PhpValue, CatalogError> {
        let answer = self.deps.hooks.apply_filters(
            &HookName::from(hook),
            to_hook_value(&value),
            args.iter().map(to_hook_value).collect(),
        )?;
        from_hook_value(&answer).map_err(|_| {
            CatalogError::Foreign(format!(
                "the {hook} filter answered a value Rust can't read"
            ))
        })
    }

    fn cache_key() -> HookValue {
        HookValue::Str("plugins".to_owned())
    }

    /// `get_plugins( $plugin_folder )`: the plugins in `WP_PLUGIN_DIR . $plugin_folder`, keyed by path relative to
    /// it, as PHP's array (the cached entry as stored, on a hit).
    ///
    /// Hooks inside: `extra_plugin_headers` for each readable `.php` file, on a miss.
    pub fn get_plugins(&self, folder: &str) -> Result<HookValue, CatalogError> {
        let group = Self::cache_key();
        let cached = self.deps.cache.get(&Self::cache_key(), &group, false)?;
        // if ( ! $cache_plugins ) $cache_plugins = array();
        let mut cache_plugins = match cached.map(|v| v.read().into_owned()) {
            Some(value) => CachedPlugins::from_value(value)?,
            None => CachedPlugins::Array(Vec::new()),
        };
        let folder_key = hook_key(&string_key(folder.as_bytes().to_vec()));
        // if ( isset( $cache_plugins[ $plugin_folder ] ) ) return $cache_plugins[ $plugin_folder ];
        if let Some(hit) = cache_plugins.isset(&folder_key) {
            return Ok(hit);
        }

        let mut root = bytes(&self.deps.env.dirs().plugins);
        if !folder.is_empty() && folder != "0" {
            root.extend_from_slice(folder.as_bytes());
        }

        // Files in wp-content/plugins, and .php files one level down; dotfiles skipped.
        let mut plugin_files: Vec<Vec<u8>> = Vec::new();
        for file in read_dir(&root).unwrap_or_default() {
            if file.starts_with(b".") {
                continue;
            }
            let sub = join(&root, &file);
            if is_dir(&sub) {
                for subfile in read_dir(&sub).unwrap_or_default() {
                    if subfile.starts_with(b".") {
                        continue;
                    }
                    if subfile.ends_with(b".php") {
                        plugin_files.push(join(&file, &subfile));
                    }
                }
            } else if file.ends_with(b".php") {
                plugin_files.push(file);
            }
        }
        if plugin_files.is_empty() {
            return Ok(HookValue::Array(Vec::new()));
        }

        let mut wp_plugins: Vec<(PhpKey, PhpValue)> = Vec::new();
        for plugin_file in plugin_files {
            let full = join(&root, &plugin_file);
            if !is_readable(&full) {
                continue;
            }
            // Do not apply markup/translate as it will be cached.
            let data = self.data(&path(&full), false, false)?;
            if data.get("Name").is_none_or(is_empty) {
                continue;
            }
            let key = self.deps.paths.basename(&lossy(&plugin_file));
            assign(
                &mut wp_plugins,
                string_key(key.into_bytes()),
                data.to_value(),
            );
        }
        sort_by_name(&mut wp_plugins);

        let list = to_hook_value(&PhpValue::Array(wp_plugins));
        // $cache_plugins[ $plugin_folder ] = $wp_plugins;
        cache_plugins.assign(folder_key, list.clone())?;
        self.deps
            .cache
            .set(&Self::cache_key(), cache_plugins.into_value(), &group, 0)?;
        Ok(list)
    }

    /// [`Catalog::get_plugins`] as the admin's typed view; entries that aren't header arrays are skipped.
    pub fn plugins(&self, folder: &str) -> Result<Vec<PluginData>, CatalogError> {
        let list = self.get_plugins(folder)?;
        let list = from_hook_value(&list).map_err(|_| {
            CatalogError::Foreign("the plugins cache holds a value Rust can't read".to_owned())
        })?;
        Ok(match list {
            PhpValue::Array(items) => items
                .into_iter()
                .filter_map(|(key, value)| match value {
                    PhpValue::Array(fields) => {
                        Some(PluginHeaders { fields }.to_plugin_data(&lossy(&key_bytes(&key))))
                    }
                    _ => None,
                })
                .collect(),
            _ => Vec::new(),
        })
    }

    /// `get_plugin_data( $plugin_file, $markup, $translate )`.
    ///
    /// With `$markup` or `$translate`, the header goes through `_get_plugin_data_markup_translate()` (see the
    /// `markup` module): the plugin's text domain and `translate()`, `wp_kses()`, `esc_url()`, and with `$markup`
    /// the title and author links, `wptexturize()` and the byline.
    ///
    /// Hooks inside: `extra_plugin_headers`; `_deprecated_argument()`'s for a `Site Wide Only` header; with
    /// `$translate`, the plugin text domain's load and `gettext`; `wp_kses()`'s and `esc_url()`'s own filters.
    pub fn data(
        &self,
        plugin_file: &Path,
        markup: bool,
        translate: bool,
    ) -> Result<PluginHeaders, CatalogError> {
        let head = read_head(plugin_file);
        let extra = self.filter("extra_plugin_headers", PhpValue::Array(Vec::new()), &[])?;
        let mut fields = file_data(&head, &extra)?;
        let field = |fields: &[(PhpKey, PhpValue)], name: &str| {
            speedyspec_php_serialize::semantics::get(fields, name).cloned()
        };

        // Site Wide Only is the old header for Network.
        if !truthy(field(&fields, "Network").as_ref())
            && truthy(field(&fields, "_sitewide").as_ref())
        {
            let message = sprintf(
                &self.deps.env.translate(
                    "The %1$s plugin header is deprecated. Use %2$s instead.",
                    "default",
                ),
                &[
                    "<code>Site Wide Only: true</code>",
                    "<code>Network: true</code>",
                ],
            );
            self.deps
                .diagnostics
                .deprecated_argument("get_plugin_data", "3.0.0", &message)?;
            let sitewide = field(&fields, "_sitewide").unwrap_or(PhpValue::Null);
            set(&mut fields, "Network", sitewide);
        }
        let network = field(&fields, "Network")
            .map(|v| to_php_string(&v).to_ascii_lowercase())
            .unwrap_or_default();
        set(&mut fields, "Network", PhpValue::Bool(network == b"true"));
        unset(&mut fields, "_sitewide");

        // If no text domain is defined fall back to the plugin slug.
        if !truthy(field(&fields, "TextDomain").as_ref()) {
            let slug = dirname(&self.deps.paths.basename(&lossy(&bytes(plugin_file))));
            if slug != "." && !slug.contains('/') {
                set(&mut fields, "TextDomain", PhpValue::Str(slug.into_bytes()));
            }
        }

        if markup || translate {
            fields = markup_translate(
                &self.deps,
                &lossy(&bytes(plugin_file)),
                fields,
                markup,
                translate,
            )?;
        } else {
            let name = field(&fields, "Name").unwrap_or(PhpValue::Null);
            let author = field(&fields, "Author").unwrap_or(PhpValue::Null);
            set(&mut fields, "Title", name);
            set(&mut fields, "AuthorName", author);
        }
        Ok(PluginHeaders { fields })
    }

    /// `_get_plugin_data_markup_translate( $plugin_file, $plugin_data, $markup, $translate )` over a header array
    /// the caller already holds (see [`Catalog::data`] for what it does and the hooks inside).
    pub fn markup_translate(
        &self,
        plugin_file: &str,
        headers: PluginHeaders,
        markup: bool,
        translate: bool,
    ) -> Result<PluginHeaders, CatalogError> {
        let fields = markup_translate(&self.deps, plugin_file, headers.fields, markup, translate)?;
        Ok(PluginHeaders { fields })
    }

    /// Reads each file of `dir` the list names, with `get_plugin_data( $file, false, false )`, a nameless file
    /// named after itself, as `get_mu_plugins()` and `get_dropins()` do.
    fn named_files(
        &self,
        dir: &[u8],
        files: Vec<Vec<u8>>,
    ) -> Result<Vec<(PhpKey, PhpValue)>, CatalogError> {
        let mut out = Vec::new();
        for file in files {
            let full = join(dir, &file);
            if !is_readable(&full) {
                continue;
            }
            let mut data = self.data(&path(&full), false, false)?;
            if data.get("Name").is_none_or(is_empty) {
                set(&mut data.fields, "Name", PhpValue::Str(file.clone()));
            }
            assign(&mut out, string_key(file), data.to_value());
        }
        Ok(out)
    }

    fn headers_list(list: Vec<(PhpKey, PhpValue)>) -> Vec<(String, PluginHeaders)> {
        list.into_iter()
            .map(|(key, value)| {
                let fields = match value {
                    PhpValue::Array(fields) => fields,
                    _ => Vec::new(),
                };
                (lossy(&key_bytes(&key)), PluginHeaders { fields })
            })
            .collect()
    }

    /// `get_mu_plugins()`: every `.php` entry directly in `WPMU_PLUGIN_DIR` (dotfiles included, as RC2 reads them),
    /// a nameless one named after its file, a short `index.php` (30 bytes or less) dropped, sorted by name.
    ///
    /// Hooks inside: `extra_plugin_headers` for each readable file.
    pub fn get_mu_plugins(&self) -> Result<Vec<(String, PluginHeaders)>, CatalogError> {
        let dir = bytes(&self.deps.env.dirs().must_use);
        if !is_dir(&dir) {
            return Ok(Vec::new());
        }
        let Some(entries) = read_dir(&dir) else {
            return Ok(Vec::new());
        };
        let files: Vec<Vec<u8>> = entries
            .into_iter()
            .filter(|f| f.ends_with(b".php"))
            .collect();
        if files.is_empty() {
            return Ok(Vec::new());
        }
        let mut list = self.named_files(&dir, files)?;
        let index = PhpKey::Str(b"index.php".to_vec());
        if list
            .iter()
            .any(|(k, v)| *k == index && !matches!(v, PhpValue::Null))
        {
            // filesize() answers false on failure, and false <= 30.
            let size = fs::metadata(path(&join(&dir, b"index.php")))
                .map(|m| m.len())
                .unwrap_or(0);
            if size <= 30 {
                // Silence is golden.
                list.retain(|(k, _)| *k != index);
            }
        }
        sort_by_name(&mut list);
        Ok(Self::headers_list(list))
    }

    /// `get_dropins()`: the files in `WP_CONTENT_DIR` that `_get_dropins()` names, a nameless one named after its
    /// file, sorted by file name with `strnatcasecmp()`.
    ///
    /// Hooks inside: `extra_plugin_headers` for each readable file.
    pub fn get_dropins(&self) -> Result<Vec<(String, PluginHeaders)>, CatalogError> {
        let known = self.dropin_table();
        let dir = bytes(&self.deps.env.dirs().content);
        let Some(entries) = read_dir(&dir) else {
            return Ok(Vec::new());
        };
        let files: Vec<Vec<u8>> = entries
            .into_iter()
            .filter(|f| known.iter().any(|d| d.file.as_bytes() == f.as_slice()))
            .collect();
        if files.is_empty() {
            return Ok(Vec::new());
        }
        let mut list = self.named_files(&dir, files)?;
        list.sort_by(|(a, _), (b, _)| strnatcasecmp(key_bytes(a), key_bytes(b)));
        Ok(Self::headers_list(list))
    }

    /// `get_plugin_files( $plugin )`: the plugin's own file, then, for a plugin in a folder, every file under that
    /// folder (`list_files()`, 100 levels, hidden files skipped, `plugin_files_exclusions` applied at the top level
    /// only, an empty or unreadable folder listed with a trailing slash), each through `plugin_basename()`, with
    /// duplicates dropped.
    ///
    /// Hooks inside: `plugin_files_exclusions`, for a plugin in a folder.
    pub fn files(&self, plugin: &PluginFile) -> Result<Vec<String>, CatalogError> {
        let plugin_dir = bytes(&self.deps.env.dirs().plugins);
        let plugin_file = join(&plugin_dir, plugin.as_str().as_bytes());
        let dir = dirname(&lossy(&plugin_file)).into_bytes();
        let mut files = vec![self.deps.paths.basename(&lossy(&plugin_file))];

        if is_dir(&dir) && plugin_dir != dir {
            let defaults = php_list(&FILE_EXCLUSIONS);
            let exclusions: Vec<Vec<u8>> =
                to_array(self.filter("plugin_files_exclusions", PhpValue::Array(defaults), &[])?)
                    .into_iter()
                    // in_array( $file, $exclusions, true ): only strings ever match a file name.
                    .filter_map(|(_, v)| match v {
                        PhpValue::Str(s) => Some(s),
                        _ => None,
                    })
                    .collect();
            for listed in list_files(&dir, LIST_LEVELS, &exclusions).unwrap_or_default() {
                let base = self.deps.paths.basename(&lossy(&listed));
                if !files.contains(&base) {
                    files.push(base);
                }
            }
        }
        Ok(files)
    }

    /// `wp_get_plugin_file_editable_extensions( $plugin )`: RC2's 33 default extensions through the
    /// `editable_extensions` filter, cast to an array.
    ///
    /// Hooks inside: `editable_extensions`, with the plugin's path.
    pub fn editable_extensions(
        &self,
        plugin: &PluginFile,
    ) -> Result<Vec<(PhpKey, PhpValue)>, CatalogError> {
        let defaults = php_list(&EDITABLE_EXTENSIONS);
        let types = self.filter(
            "editable_extensions",
            PhpValue::Array(defaults),
            &[PhpValue::Str(plugin.as_str().as_bytes().to_vec())],
        )?;
        Ok(to_array(types))
    }

    /// `wp_clean_plugins_cache( $clear_update_cache )`: deletes the `update_plugins` site transient when asked,
    /// then the `plugins`/`plugins` cache entry.
    pub fn clean_cache(&self, clear_update_cache: bool) -> Result<(), CatalogError> {
        if clear_update_cache {
            self.deps.env.clear_update_cache();
        }
        self.deps
            .cache
            .delete(&Self::cache_key(), &Self::cache_key())?;
        Ok(())
    }
}

/// `list_files( $folder, $levels, $exclusions )` with `$include_hidden = false`; `None` for its `false`.
fn list_files(folder: &[u8], levels: u32, exclusions: &[Vec<u8>]) -> Option<Vec<Vec<u8>>> {
    if folder.is_empty() || folder == b"0" {
        return None;
    }
    // trailingslashit(): untrailingslashit() strips `/` and `\`, then one `/`.
    let end = folder
        .iter()
        .rposition(|c| *c != b'/' && *c != b'\\')
        .map_or(0, |i| i + 1);
    let mut folder = folder[..end].to_vec();
    folder.push(b'/');
    if levels == 0 {
        return None;
    }
    let mut files = Vec::new();
    for file in read_dir(&folder).unwrap_or_default() {
        // Skip hidden and excluded files.
        if file.first() == Some(&b'.') || exclusions.contains(&file) {
            continue;
        }
        let mut full = folder.clone();
        full.extend_from_slice(&file);
        if is_dir(&full) {
            match list_files(&full, levels - 1, &[]) {
                Some(inner) if !inner.is_empty() => files.extend(inner),
                _ => {
                    full.push(b'/');
                    files.push(full);
                }
            }
        } else {
            files.push(full);
        }
    }
    Some(files)
}

impl PluginCatalog for Catalog {
    fn must_use(&self) -> Result<Vec<PluginData>, PluginError> {
        self.get_mu_plugins()
            .map(|list| {
                list.into_iter()
                    .map(|(file, headers)| headers.to_plugin_data(&file))
                    .collect()
            })
            .map_err(|e| self.plugin_error(&e))
    }

    fn dropins(&self) -> Result<Vec<PluginData>, PluginError> {
        self.get_dropins()
            .map(|list| {
                list.into_iter()
                    .map(|(file, headers)| headers.to_plugin_data(&file))
                    .collect()
            })
            .map_err(|e| self.plugin_error(&e))
    }

    fn dropin_table(&self) -> Vec<Dropin> {
        let multisite = self.deps.env.is_multisite();
        DROPINS
            .iter()
            .chain(if multisite {
                MULTISITE_DROPINS.iter()
            } else {
                [].iter()
            })
            .map(|(file, description, constant)| Dropin {
                file: (*file).to_owned(),
                description: (*description).to_owned(),
                constant: constant.map(str::to_owned),
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::{sprintf, try_sprintf};

    #[test]
    fn sprintf_formats_as_php_does() {
        assert_eq!(
            try_sprintf(
                "%1$s requires %2$d plugins: %3$s. 100%%",
                &["A", "2", "B, C"]
            )
            .unwrap(),
            "A requires 2 plugins: B, C. 100%"
        );
        // %d reads a string as (int) does.
        assert_eq!(try_sprintf("%d|%s", &["12abc", "x"]).unwrap(), "12|x");
        // A missing argument is PHP's ArgumentCountError.
        assert_eq!(
            try_sprintf("%2$d|%1$s", &["a"]).unwrap_err(),
            "3 arguments are required, 2 given"
        );
        assert_eq!(
            try_sprintf("%s %s", &["a"]).unwrap_err(),
            "3 arguments are required, 2 given"
        );
        // PHP counts from the highest argument the format names (checked against PHP 8.5.12).
        assert_eq!(
            try_sprintf("%s %s %s", &["a"]).unwrap_err(),
            "4 arguments are required, 2 given"
        );
        assert_eq!(
            try_sprintf("%3$s %s", &["a"]).unwrap_err(),
            "4 arguments are required, 2 given"
        );
        assert_eq!(
            try_sprintf("%s %1$s %5$s", &["a"]).unwrap_err(),
            "6 arguments are required, 2 given"
        );
        assert_eq!(
            try_sprintf("%s %s %s", &[]).unwrap_err(),
            "4 arguments are required, 1 given"
        );
        // The catalog's lenient form reads a missing argument as "".
        assert_eq!(sprintf("%s-%s", &["a"]), "a-");
    }
}

//! Plugin state: `is_plugin_active()`, `is_plugin_inactive()`, `is_plugin_active_for_network()`,
//! `is_network_only_plugin()`, `validate_plugin()`, `validate_active_plugins()`, `is_plugin_paused()` and
//! `wp_get_plugin_error()` (wp-admin/includes/plugin.php, WordPress 7.2-RC2). `validate_plugin_requirements()` is in
//! the `requirements` module; `deactivate_plugins()`, which `validate_active_plugins()` calls silently, is in the
//! `activation` module.
//!
//! The active plugins live in two options: the site's `active_plugins` list and the network's
//! `active_sitewide_plugins` map (file => activation time). [`ActiveList`] is the Strategy over the two
//! ([`SiteList`], [`NetworkMap`]), each with the reads, additions and removals WordPress does on it, PHP quirks
//! included.
//!
//! Each method returns `Err(StateError)` when PHP would have thrown (a hook callback, an option filter, a type
//! error), keeping what was thrown so the caller can rethrow it; WordPress's own `WP_Error` returns are the inner
//! `Err(PluginError)`.

use std::any::Any;
use std::fmt;
use std::path::PathBuf;
use std::rc::Rc;

use speedyspec_php_serialize::semantics::{
    array_merge, is_integer_key, key_to_string, to_array, to_array_key, to_php_string,
};
use speedyspec_php_serialize::{PhpKey, PhpValue, from_hook_value, to_hook_value};
use speedyspec_wp_hooks_contracts::{HookApi, HookError, HookValue};
use speedyspec_wp_options_contracts::{NetworkOptions, Options, OptionsError};
use speedyspec_wp_plugins_contracts::{
    PausedPlugins, PluginDependencies, PluginEnvironment, PluginError, PluginFile, PluginState,
};

use crate::catalog::{Basenames, Catalog, CatalogError, Throwables, thrown_error};
use crate::headers::{string_key, type_name};
use crate::paths::normalize_path;
use crate::requirements::Requirements;
use crate::sort::{php_compare, zend_sort};
use crate::version::php_trim;

pub(crate) const ACTIVE_PLUGINS: &str = "active_plugins";
pub(crate) const ACTIVE_SITEWIDE_PLUGINS: &str = "active_sitewide_plugins";

/// How a state read failed: what PHP would have thrown, kept so the caller can rethrow it.
#[derive(Debug, Clone)]
pub enum StateError {
    /// A catalog read (`get_plugins()`, `get_plugin_data()`) threw.
    Catalog(CatalogError),
    /// An option read or write failed (an option hook threw, or the store failed).
    Options(Rc<OptionsError>),
    /// A hook callback threw (its payload is the PHP exception).
    Hook(HookError),
    /// PHP's `TypeError`, with its message.
    Type(String),
    /// PHP's `Error`, with its message.
    Error(String),
    /// PHP's `ArgumentCountError` (a translation asked `sprintf()` for more arguments than it was given).
    ArgumentCount(String),
    /// A value Rust can't read (a live PHP object).
    Foreign(String),
    /// A driven port (`PausedPlugins::delete`, `PluginDependencies::unmet`) reported a throw, already as the driving ports report
    /// it.
    Port(PluginError),
}

impl fmt::Display for StateError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            StateError::Catalog(e) => write!(f, "{e}"),
            StateError::Options(e) => write!(f, "{e}"),
            StateError::Hook(e) => write!(f, "{e}"),
            StateError::Type(m)
            | StateError::Error(m)
            | StateError::ArgumentCount(m)
            | StateError::Foreign(m) => f.write_str(m),
            StateError::Port(e) => f.write_str(&e.message),
        }
    }
}

impl std::error::Error for StateError {}

impl From<CatalogError> for StateError {
    fn from(e: CatalogError) -> Self {
        StateError::Catalog(e)
    }
}

impl From<OptionsError> for StateError {
    fn from(e: OptionsError) -> Self {
        StateError::Options(Rc::new(e))
    }
}

impl From<HookError> for StateError {
    fn from(e: HookError) -> Self {
        StateError::Hook(e)
    }
}

/// What plugin state reads and writes through.
pub struct StateDeps {
    /// The plugin directory, multisite, the current user's network capability, the versions and translation.
    pub env: Rc<dyn PluginEnvironment>,
    /// `get_option()` and `update_option()` for `active_plugins`.
    pub options: Rc<dyn Options>,
    /// `get_site_option()` and `update_site_option()` for `active_sitewide_plugins`.
    pub network: Rc<dyn NetworkOptions>,
    /// The `validate_plugin_requirements` filter.
    pub hooks: Rc<dyn HookApi>,
    /// Recovery mode and the `_paused_plugins` global.
    pub paused: Rc<dyn PausedPlugins>,
    /// `WP_Plugin_Dependencies`.
    pub dependencies: Rc<dyn PluginDependencies>,
    /// `plugin_basename()`.
    pub paths: Rc<dyn Basenames>,
    /// Which throwables are PHP `Error`s.
    pub throwables: Rc<dyn Throwables>,
    /// `is_wp_error()` on what the `validate_plugin_requirements` filter answers.
    pub wp_errors: Rc<dyn WpErrors>,
    /// `get_plugins()` and `get_plugin_data()`.
    pub catalog: Rc<Catalog>,
}

/// Reads a `WP_Error` that a hook answered, so the driving port can report it (a domain-local port, as
/// [`Throwables`] is). The domain sees PHP objects only as opaque payloads; the PHP layer answers `is_wp_error()`.
pub trait WpErrors {
    /// The `WP_Error`'s first code, its message and its data when `value` (the `HookValue::Opaque` the filter
    /// answered, whole, so a bridge can hand the object back to its language) is a `WP_Error`; `None` for any other
    /// object.
    fn wp_error(&self, value: &dyn Any) -> Option<PluginError>;

    /// `new WP_Error( $code, $message[, $data] )`, as an opaque handle the caller hands back to its language whole.
    /// `data` is `None` for WordPress's two-argument calls (PHP's `''` default applies); it may hold other handles.
    ///
    /// Hooks inside: `wp_error_added` (through `WP_Error::add()`). A throw from a callback comes back as `Err`, coded
    /// as the driving ports report it.
    fn build(
        &self,
        code: &str,
        message: &str,
        data: Option<HookValue>,
    ) -> Result<HookValue, PluginError>;

    /// `is_wp_error( $thing )`: whether `value` is a `WP_Error`.
    ///
    /// Hooks inside: `is_wp_error_instance` with `( $thing )` when it is one. A throw from a callback comes back as
    /// `Err`, coded as the driving ports report it.
    fn is_wp_error(&self, value: &HookValue) -> Result<bool, PluginError>;
}

/// A plugin `validate_active_plugins()` deactivated: its `WP_Error`, as data and as the object RC2 built.
#[derive(Debug, Clone)]
pub struct InvalidPlugin {
    /// What `validate_plugin()` refused it with.
    pub error: PluginError,
    /// The `WP_Error` object, built where `validate_plugin()` constructs it ([`WpErrors::build`]).
    pub object: HookValue,
}

/// The plugins' state: which are active, valid, able to run, and paused.
pub struct State {
    pub(crate) deps: StateDeps,
}

/// One of the two active-plugin options, with the reads, additions and removals WordPress does on it (Strategy: the
/// site list or the network map, chosen where `activate_plugin()` branches on `$network_wide`).
pub trait ActiveList {
    /// Whether the plugin is in the list: `in_array( $plugin, $list, true )` for the site list (a `TypeError` when
    /// the list isn't an array), `isset( $map[ $plugin ] )` for the network map.
    fn contains(&self, plugin: &[u8]) -> Result<bool, StateError>;

    /// Adds the plugin as `activate_plugin()` does: `$list[] = $plugin; sort( $list );` for the site list,
    /// `$map[ $plugin ] = time();` (`now`) for the network map.
    fn add(&mut self, plugin: &[u8], now: i64) -> Result<(), StateError>;

    /// Removes the plugin as `deactivate_plugins()` does, answering whether an entry went: the first match of
    /// `array_search( $plugin, $list, true )` unset for the site list, `unset( $map[ $plugin ] )` for the network
    /// map. Either keeps the other keys as they are.
    fn remove(&mut self, plugin: &[u8]) -> Result<bool, StateError>;

    /// The option's value, as it would be written back.
    fn value(&self) -> &PhpValue;
}

/// The site's `active_plugins` option, as `get_option()` answered it (a list of plugin paths, or whatever a filter
/// or a broken write left there).
#[derive(Debug, Clone, PartialEq)]
pub struct SiteList(PhpValue);

impl SiteList {
    /// The list over the option's value.
    #[must_use]
    pub fn new(value: PhpValue) -> Self {
        Self(value)
    }
}

/// What PHP throws for `$value[ … ] = …` on a value that can't become an array (`[]` on a string, a key on a
/// string, a scalar).
fn write_error(value: &PhpValue, append: bool) -> StateError {
    match value {
        PhpValue::Str(_) if append => {
            StateError::Error("[] operator not supported for strings".to_owned())
        }
        PhpValue::Str(_) => {
            StateError::Type("Cannot access offset of type string on string".to_owned())
        }
        PhpValue::Bool(true) | PhpValue::Int(_) | PhpValue::Float(_) => {
            StateError::Error("Cannot use a scalar value as an array".to_owned())
        }
        other => foreign_object(other),
    }
}

impl ActiveList for SiteList {
    fn contains(&self, plugin: &[u8]) -> Result<bool, StateError> {
        let PhpValue::Array(items) = &self.0 else {
            return Err(StateError::Type(format!(
                "in_array(): Argument #2 ($haystack) must be of type array, {} given",
                type_name(&self.0)
            )));
        };
        Ok(items
            .iter()
            .any(|(_, v)| matches!(v, PhpValue::Str(s) if s.as_slice() == plugin)))
    }

    fn add(&mut self, plugin: &[u8], _now: i64) -> Result<(), StateError> {
        // `$list[] = $plugin`: null and false become an array (false with a deprecation notice).
        let mut items = match std::mem::replace(&mut self.0, PhpValue::Null) {
            PhpValue::Array(items) => items,
            PhpValue::Null | PhpValue::Bool(false) => Vec::new(),
            other => {
                let error = write_error(&other, true);
                self.0 = other;
                return Err(error);
            }
        };
        // sort() compares objects through their handlers, which Rust can't reach.
        if let Some((_, object)) = items.iter().find(|(_, v)| php_compare(v, v).is_none()) {
            let error = foreign_object(object);
            self.0 = PhpValue::Array(items);
            return Err(error);
        }
        items.push((PhpKey::Int(0), PhpValue::Str(plugin.to_vec())));
        // sort(): zend_sort() with SORT_REGULAR, made stable by the original position (PHP 8.0+), keys renumbered.
        let mut items: Vec<(usize, PhpValue)> =
            items.into_iter().map(|(_, v)| v).enumerate().collect();
        zend_sort(&mut items, &mut |(i, a), (j, b)| {
            php_compare(a, b)
                .unwrap_or(std::cmp::Ordering::Equal)
                .then(i.cmp(j))
        });
        self.0 = PhpValue::Array(
            (0i64..)
                .zip(items)
                .map(|(i, (_, v))| (PhpKey::Int(i), v))
                .collect(),
        );
        Ok(())
    }

    fn remove(&mut self, plugin: &[u8]) -> Result<bool, StateError> {
        let PhpValue::Array(items) = &mut self.0 else {
            return Err(StateError::Type(format!(
                "array_search(): Argument #2 ($haystack) must be of type array, {} given",
                type_name(&self.0)
            )));
        };
        match items
            .iter()
            .position(|(_, v)| matches!(v, PhpValue::Str(s) if s.as_slice() == plugin))
        {
            Some(at) => {
                items.remove(at);
                Ok(true)
            }
            None => Ok(false),
        }
    }

    fn value(&self) -> &PhpValue {
        &self.0
    }
}

/// The network's `active_sitewide_plugins` option, as `get_site_option()` answered it (plugin path => activation
/// time, or whatever a filter or a broken write left there).
#[derive(Debug, Clone, PartialEq)]
pub struct NetworkMap(PhpValue);

impl NetworkMap {
    /// The map over the option's value.
    #[must_use]
    pub fn new(value: PhpValue) -> Self {
        Self(value)
    }
}

/// A string offset as PHP reads an integer-like key: from the front, or from the back when negative.
fn string_offset(len: usize, key: &[u8]) -> Option<usize> {
    if !is_integer_key(key) {
        return None;
    }
    let i: i64 = std::str::from_utf8(key).ok()?.parse().ok()?;
    let at = if i < 0 { len as i64 + i } else { i };
    (0..len as i64).contains(&at).then_some(at as usize)
}

impl ActiveList for NetworkMap {
    fn contains(&self, plugin: &[u8]) -> Result<bool, StateError> {
        Ok(match &self.0 {
            PhpValue::Array(items) => {
                let key = string_key(plugin.to_vec());
                items
                    .iter()
                    .any(|(k, v)| *k == key && !matches!(v, PhpValue::Null))
            }
            // isset( "abc"[ "1" ] ): only an integer-like key inside the string is set.
            PhpValue::Str(s) => string_offset(s.len(), plugin).is_some(),
            PhpValue::Null | PhpValue::Bool(_) | PhpValue::Int(_) | PhpValue::Float(_) => false,
            other => return Err(foreign_object(other)),
        })
    }

    fn add(&mut self, plugin: &[u8], now: i64) -> Result<(), StateError> {
        let key = string_key(plugin.to_vec());
        match &mut self.0 {
            PhpValue::Array(items) => {
                match items.iter_mut().find(|(k, _)| *k == key) {
                    Some(slot) => slot.1 = PhpValue::Int(now),
                    None => items.push((key, PhpValue::Int(now))),
                }
                Ok(())
            }
            // null and false become an array (false with a deprecation notice).
            PhpValue::Null | PhpValue::Bool(false) => {
                self.0 = PhpValue::Array(vec![(key, PhpValue::Int(now))]);
                Ok(())
            }
            // `$string[ '3' ] = 123`: an integer-like key writes the first byte of the value at that offset.
            PhpValue::Str(s) => {
                let PhpKey::Int(at) = key else {
                    return Err(StateError::Type(
                        "Cannot access offset of type string on string".to_owned(),
                    ));
                };
                let byte = now.to_string().as_bytes()[0];
                let at = if at < 0 { s.len() as i64 + at } else { at };
                // A negative offset before the start only warns ("Illegal string offset") and writes nothing.
                if at >= 0 {
                    let at = at as usize;
                    if at >= s.len() {
                        s.resize(at + 1, b' ');
                    }
                    s[at] = byte;
                }
                Ok(())
            }
            other => Err(write_error(other, false)),
        }
    }

    fn remove(&mut self, plugin: &[u8]) -> Result<bool, StateError> {
        match &mut self.0 {
            PhpValue::Array(items) => {
                let key = string_key(plugin.to_vec());
                let before = items.len();
                items.retain(|(k, _)| *k != key);
                Ok(items.len() != before)
            }
            // unset() through null or false changes nothing (false only warns that it is deprecated).
            PhpValue::Null | PhpValue::Bool(false) => Ok(false),
            PhpValue::Str(_) => Err(StateError::Error("Cannot unset string offsets".to_owned())),
            PhpValue::Bool(true) | PhpValue::Int(_) | PhpValue::Float(_) => Err(StateError::Error(
                "Cannot unset offset in a non-array variable".to_owned(),
            )),
            other => Err(foreign_object(other)),
        }
    }

    fn value(&self) -> &PhpValue {
        &self.0
    }
}

fn foreign_object(value: &PhpValue) -> StateError {
    StateError::Foreign(format!(
        "the active plugins option holds {}, which Rust can't index",
        type_name(value)
    ))
}

/// A hook value as PHP's, failing for an object Rust can't read.
fn php_value(value: &HookValue, what: &str) -> Result<PhpValue, StateError> {
    from_hook_value(value)
        .map_err(|_| StateError::Foreign(format!("{what} holds a value Rust can't read")))
}

/// `list( $slug ) = explode( '/', $plugin )`.
pub(crate) fn slug(plugin: &str) -> &str {
    plugin.split('/').next().unwrap_or(plugin)
}

/// `validate_file( $file )`'s result with no allowed files: 0 valid, 1 a `../` it refuses, 2 an absolute Windows or
/// network path.
fn validate_file(file: &PhpValue) -> u8 {
    // if ( ! is_scalar( $file ) || '' === $file ) return 0;
    let text = match file {
        PhpValue::Bool(_) | PhpValue::Int(_) | PhpValue::Float(_) => to_php_string(file),
        PhpValue::Str(s) if !s.is_empty() => s.clone(),
        _ => return 0,
    };
    let file = normalize_path(&String::from_utf8_lossy(&text));
    if file == "../" {
        return 1;
    }
    // More than one `../`, or one that isn't at the end ('../' !== mb_substr( $file, -3, 3 )).
    let count = file.matches("../").count();
    if count > 1 || (count == 1 && !file.ends_with("../")) {
        return 1;
    }
    if file.as_bytes().get(1) == Some(&b':') || file.starts_with("//") {
        return 2;
    }
    0
}

impl State {
    /// Plugin state over its ports.
    #[must_use]
    pub fn new(deps: StateDeps) -> Self {
        Self { deps }
    }

    /// A state failure as the driving ports report it: coded [`PHP_ERROR_CODE`](speedyspec_wp_plugins_contracts::PHP_ERROR_CODE)
    /// for a PHP `Error` (or a failure that carries no thrown object) and
    /// [`PHP_EXCEPTION_CODE`](speedyspec_wp_plugins_contracts::PHP_EXCEPTION_CODE) for any other throwable, classified
    /// by [`Throwables`], with the throwable's message and no data.
    #[must_use]
    pub fn plugin_error(&self, error: &StateError) -> PluginError {
        match error {
            StateError::Catalog(e) => return self.deps.catalog.plugin_error(e),
            StateError::Port(e) => return e.clone(),
            _ => {}
        }
        let (payload, message): (Option<&dyn Any>, String) = match error {
            StateError::Hook(e) => (e.payload.as_deref(), e.message.clone()),
            StateError::Options(e) => match &**e {
                OptionsError::Hook(h) => (h.payload.as_deref(), h.message.clone()),
                // The thrown value itself, as `HookError::payload` carries one.
                OptionsError::Php(thrown @ HookValue::Opaque(_)) => {
                    (Some(thrown as &dyn Any), e.to_string())
                }
                other => (None, other.to_string()),
            },
            other => (None, other.to_string()),
        };
        thrown_error(&*self.deps.throwables, payload, message)
    }

    /// `translate( $text )` in the default domain, as `__()` does.
    pub(crate) fn translate(&self, text: &str) -> String {
        self.deps.env.translate(text, "default")
    }

    /// `WP_PLUGIN_DIR . '/' . $plugin`.
    pub(crate) fn plugin_path(&self, plugin: &[u8]) -> PathBuf {
        use std::os::unix::ffi::{OsStrExt, OsStringExt};
        let mut path = self.deps.env.dirs().plugins.into_os_string().into_vec();
        path.push(b'/');
        path.extend_from_slice(plugin);
        PathBuf::from(std::ffi::OsStr::from_bytes(&path))
    }

    /// `get_option( 'active_plugins', array() )`.
    pub(crate) fn site_list(&self) -> Result<SiteList, StateError> {
        let value = self
            .deps
            .options
            .get_option(ACTIVE_PLUGINS, Some(HookValue::Array(Vec::new())))?;
        Ok(SiteList::new(php_value(&value, "active_plugins")?))
    }

    /// `get_site_option( 'active_sitewide_plugins' )`, with `array()` as the default when `with_default`, or PHP's
    /// `false` default without one.
    pub(crate) fn network_map(&self, with_default: bool) -> Result<NetworkMap, StateError> {
        let default = with_default.then(|| HookValue::Array(Vec::new()));
        let value = self
            .deps
            .network
            .get_network_option(None, ACTIVE_SITEWIDE_PLUGINS, default)?;
        Ok(NetworkMap::new(php_value(
            &value,
            "active_sitewide_plugins",
        )?))
    }

    /// `is_plugin_active( $plugin )`: in the site list (strictly), or active for the network.
    pub fn is_active(&self, plugin: &str) -> Result<bool, StateError> {
        let site = SiteList::new(PhpValue::Array(to_array(self.site_list()?.0)));
        Ok(site.contains(plugin.as_bytes())? || self.is_active_for_network(plugin)?)
    }

    /// `is_plugin_inactive( $plugin )`.
    pub fn is_inactive(&self, plugin: &str) -> Result<bool, StateError> {
        Ok(!self.is_active(plugin)?)
    }

    /// `is_plugin_active_for_network( $plugin )`: on a multisite, `isset()` in the network map. A single site never
    /// reads the option.
    pub fn is_active_for_network(&self, plugin: &str) -> Result<bool, StateError> {
        if !self.deps.env.is_multisite() {
            return Ok(false);
        }
        self.network_map(false)?.contains(plugin.as_bytes())
    }

    /// `is_network_only_plugin( $plugin )`: the `Network` header of `get_plugin_data()` (markup and translation on,
    /// as its defaults are), after `plugin_basename( trim( $plugin ) )`.
    ///
    /// Hooks inside: `get_plugin_data()`'s (`extra_plugin_headers`, the text domain load, `gettext`, kses).
    pub fn is_network_only(&self, plugin: &str) -> Result<bool, StateError> {
        let plugin = self.deps.paths.basename(php_trim(plugin));
        let data = self
            .deps
            .catalog
            .data(&self.plugin_path(plugin.as_bytes()), true, true)?;
        Ok(matches!(data.get("Network"), Some(PhpValue::Bool(true))))
    }

    /// `validate_plugin( $plugin )`: `validate_file()` accepts the path, the file exists under `WP_PLUGIN_DIR`, and
    /// `get_plugins()` has it. The inner `Err` is WordPress's `WP_Error` (`plugin_invalid`, `plugin_not_found`,
    /// `no_plugin_header`).
    ///
    /// Hooks inside: `get_plugins()`'s (`extra_plugin_headers` for each plugin, on a cache miss).
    pub fn validate(&self, plugin: &str) -> Result<Result<PluginFile, PluginError>, StateError> {
        let value = PhpValue::Str(plugin.as_bytes().to_vec());
        Ok(self
            .validate_value(&value)?
            .map(|()| PluginFile::from_validated(plugin.to_owned())))
    }

    /// `validate_plugin( $plugin )` for any value PHP passes it, as `validate_active_plugins()` does with each entry
    /// of the options.
    fn validate_value(&self, plugin: &PhpValue) -> Result<Result<(), PluginError>, StateError> {
        if validate_file(plugin) != 0 {
            return Ok(Err(self.wp_error("plugin_invalid", "Invalid plugin path.")));
        }
        let text = match plugin {
            PhpValue::Object { .. } | PhpValue::Custom { .. } | PhpValue::Enum { .. } => {
                return Err(foreign_object(plugin));
            }
            // WP_PLUGIN_DIR . '/' . $plugin: an array is "Array", null "".
            other => to_php_string(other),
        };
        if !self.plugin_path(&text).exists() {
            return Ok(Err(
                self.wp_error("plugin_not_found", "Plugin file does not exist.")
            ));
        }
        let installed = php_value(&self.deps.catalog.get_plugins("")?, "the plugins cache")?;
        let Some(key) = to_array_key(plugin) else {
            return Err(StateError::Type(format!(
                "Cannot access offset of type {} in isset or empty",
                type_name(plugin)
            )));
        };
        let isset = match &installed {
            PhpValue::Array(items) => items
                .iter()
                .any(|(k, v)| *k == key && !matches!(v, PhpValue::Null)),
            PhpValue::Str(s) => string_offset(s.len(), key_to_string(&key).as_bytes()).is_some(),
            _ => false,
        };
        if !isset {
            return Ok(Err(self.wp_error(
                "no_plugin_header",
                "The plugin does not have a valid header.",
            )));
        }
        Ok(Ok(()))
    }

    /// `new WP_Error( $code, __( $message ) )`.
    pub(crate) fn wp_error(&self, code: &str, message: &str) -> PluginError {
        PluginError {
            code: code.to_owned(),
            message: self.translate(message),
            data: PhpValue::Null,
        }
    }

    /// `validate_active_plugins()`: every active plugin (the site list, and on a multisite for a user who can manage
    /// network plugins, the network map's keys too) that `validate_plugin()` refuses is deactivated silently and
    /// answered with its error, keyed as PHP keys it. A site list that isn't an array is reset to `array()` first.
    ///
    /// Hooks inside: the option hooks of the reads and writes, and `get_plugins()`'s; for each refusal,
    /// `wp_error_added` (`validate_plugin()` constructs the `WP_Error`) then `is_wp_error_instance` (line 1100's
    /// `is_wp_error( $result )`), before its silent deactivation. No deactivation action fires.
    pub fn validate_active(&self) -> Result<Vec<(PhpKey, InvalidPlugin)>, StateError> {
        let plugins = match self.site_list()?.0 {
            PhpValue::Array(items) => items,
            _ => {
                self.deps.options.update_option(
                    ACTIVE_PLUGINS,
                    HookValue::Array(Vec::new()),
                    HookValue::Null,
                )?;
                Vec::new()
            }
        };
        let plugins = if self.deps.env.is_multisite() && self.deps.env.can_manage_network_plugins()
        {
            let network = to_array(self.network_map(true)?.0);
            let keys = (0i64..)
                .zip(network)
                .map(|(i, (key, _))| {
                    let value = match key {
                        PhpKey::Int(n) => PhpValue::Int(n),
                        PhpKey::Str(s) => PhpValue::Str(s),
                    };
                    (PhpKey::Int(i), value)
                })
                .collect();
            array_merge(plugins, keys)
        } else {
            plugins
        };

        let mut invalid: Vec<(PhpKey, InvalidPlugin)> = Vec::new();
        for (_, plugin) in plugins {
            if let Err(error) = self.validate_value(&plugin)? {
                let object = self.build_wp_error(&error)?;
                if !self.is_wp_error(&object)? {
                    continue;
                }
                let error = InvalidPlugin { error, object };
                let Some(key) = to_array_key(&plugin) else {
                    return Err(StateError::Type(format!(
                        "Cannot access offset of type {} on array",
                        type_name(&plugin)
                    )));
                };
                match invalid.iter_mut().find(|(k, _)| *k == key) {
                    Some(slot) => slot.1 = error,
                    None => invalid.push((key, error)),
                }
                self.deactivate(&plugin, true, None)?;
            }
        }
        Ok(invalid)
    }

    /// `new WP_Error( $code, $message[, $data] )` for an error the domain describes: `null` data is left out, as
    /// WordPress's two-argument calls do.
    pub(crate) fn build_wp_error(&self, error: &PluginError) -> Result<HookValue, StateError> {
        let data = (!matches!(error.data, PhpValue::Null)).then(|| to_hook_value(&error.data));
        self.deps
            .wp_errors
            .build(&error.code, &error.message, data)
            .map_err(StateError::Port)
    }

    /// `is_wp_error( $thing )`, which fires `is_wp_error_instance` for a `WP_Error`.
    pub(crate) fn is_wp_error(&self, value: &HookValue) -> Result<bool, StateError> {
        self.deps
            .wp_errors
            .is_wp_error(value)
            .map_err(StateError::Port)
    }

    /// `is_wp_error( validate_plugin_requirements( $plugin ) )`, as `activate_plugin()` tests it: an unmet core
    /// check is its `WP_Error`, and the filter's answer is one only when it is a `WP_Error` object ([`WpErrors`]).
    pub(crate) fn requirements_error(
        &self,
        plugin: &str,
    ) -> Result<Option<PluginError>, StateError> {
        Ok(match self.validate_requirements(plugin)? {
            Requirements::Unmet(error) => Some(error),
            Requirements::Filtered(object @ HookValue::Opaque(_)) => {
                self.deps.wp_errors.wp_error(&object)
            }
            Requirements::Filtered(_) => None,
        })
    }

    /// `is_plugin_paused( $plugin )`: the `_paused_plugins` global is set, the plugin is active, and its slug (the
    /// path up to the first `/`) is a key of the global.
    ///
    /// Hooks inside: the option hooks of `is_plugin_active()`'s reads (`active_plugins`, and on a multisite
    /// `active_sitewide_plugins` when the site list doesn't have it), once the global is set.
    pub fn is_paused(&self, plugin: &str) -> Result<bool, StateError> {
        let Some(paused) = self.deps.paused.paused() else {
            return Ok(false);
        };
        if !self.is_active(plugin)? {
            return Ok(false);
        }
        let slug = slug(plugin);
        Ok(paused.iter().any(|(s, _)| s == slug))
    }

    /// `wp_get_plugin_error( $plugin )`: the error the `_paused_plugins` global holds under the plugin's slug, or
    /// `None` (`false`). Fires no hook: the global is a plain read.
    #[must_use]
    pub fn error(&self, plugin: &str) -> Option<PhpValue> {
        let paused = self.deps.paused.paused()?;
        let slug = slug(plugin);
        paused
            .into_iter()
            .find(|(s, _)| s == slug)
            .map(|(_, error)| error)
    }
}

impl PluginState for State {
    /// [`State::validate_requirements`]: an unmet core check is its `WP_Error`; the filter's answer is `Err` only when
    /// it is a `WP_Error` ([`WpErrors`]), as `activate_plugin()` tests `is_wp_error()` alone; a throw is coded by
    /// [`State::plugin_error`].
    fn validate_requirements(&self, file: &PluginFile) -> Result<(), PluginError> {
        match self.requirements_error(file.as_str()) {
            Err(thrown) => Err(self.plugin_error(&thrown)),
            Ok(Some(error)) => Err(error),
            Ok(None) => Ok(()),
        }
    }

    /// [`State::validate_active`], each key as PHP prints it (an int key in decimal).
    fn validate_active(&self) -> Result<Vec<(String, PluginError)>, PluginError> {
        State::validate_active(self)
            .map(|invalid| {
                invalid
                    .into_iter()
                    .map(|(key, invalid)| (key_to_string(&key), invalid.error))
                    .collect()
            })
            .map_err(|thrown| self.plugin_error(&thrown))
    }

    fn is_paused(&self, file: &str) -> Result<bool, PluginError> {
        State::is_paused(self, file).map_err(|thrown| self.plugin_error(&thrown))
    }

    fn error(&self, file: &str) -> Option<PhpValue> {
        State::error(self, file)
    }
}

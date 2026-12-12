//! Plugin state (`is_plugin_active()` and its kin, `validate_plugin()`, `validate_plugin_requirements()`,
//! `validate_active_plugins()`, `is_plugin_paused()`, `wp_get_plugin_error()`) and PHP's `version_compare()`, over
//! the contracts' fakes and a temporary directory of fixture plugins.

use std::cell::RefCell;
use std::cmp::Ordering;
use std::fs;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::atomic::{AtomicUsize, Ordering as AtomicOrdering};

use speedyspec_php_serialize::{PhpKey, PhpValue, from_hook_value, to_hook_value};
use speedyspec_wp_hooks_contracts::{
    Callback, CallbackId, Count, HasFilterResult, HookApi, HookError, HookName, HookValue, Key,
};
use speedyspec_wp_kses_contracts::{AllowedSpec, Kses, KsesError, Protocols};
use speedyspec_wp_object_cache_contracts::{ObjectCache, ObjectCacheError};
use speedyspec_wp_options_contracts::{NetworkOptions, Options, OptionsError};
use speedyspec_wp_plugins::{
    ActiveList, Catalog, CatalogDeps, NetworkMap, PluginPaths, Requirements, SiteList, State,
    StateDeps, Throwables, is_php_version_compatible, is_wp_version_compatible, version_compare,
};
use speedyspec_wp_plugins_contracts::testing::{
    FakeDependencies, FakeEnvironment, FakePausedPlugins, FakeTextDomains,
};
use speedyspec_wp_plugins_contracts::{
    Dependency, Dirs, MessageContext, PHP_ERROR_CODE, PHP_EXCEPTION_CODE, PluginError,
};
use speedyspec_wp_text_contracts::{Diagnostics, ErrorLevel, TextError};

// ---------------------------------------------------------------------------------------------------------------
// Fakes the contracts' `testing` module doesn't have.
// ---------------------------------------------------------------------------------------------------------------

fn text(value: &HookValue) -> String {
    match value {
        HookValue::Str(s) => s.clone(),
        HookValue::Bytes(b) => String::from_utf8_lossy(b).into_owned(),
        HookValue::Int(i) => i.to_string(),
        _ => String::new(),
    }
}

/// `wp_cache_*` over a list.
#[derive(Default)]
struct FakeCache {
    entries: RefCell<Vec<(String, HookValue)>>,
}

impl FakeCache {
    fn held(&self, key: &HookValue, group: &HookValue) -> Option<HookValue> {
        let slot = format!("{}/{}", text(group), text(key));
        self.entries
            .borrow()
            .iter()
            .find(|(k, _)| *k == slot)
            .map(|(_, v)| v.clone())
    }
}

impl ObjectCache for FakeCache {
    fn get(
        &self,
        key: &HookValue,
        group: &HookValue,
        _force: bool,
    ) -> Result<Option<HookValue>, ObjectCacheError> {
        Ok(self.held(key, group))
    }
    fn read_with(
        &self,
        key: &HookValue,
        group: &HookValue,
        _force: bool,
        reader: &mut dyn FnMut(Option<&HookValue>),
    ) -> Result<(), ObjectCacheError> {
        reader(self.held(key, group).as_ref());
        Ok(())
    }
    fn get_multiple(
        &self,
        _keys: &[HookValue],
        _group: &HookValue,
        _force: bool,
    ) -> Result<Vec<(Key, HookValue)>, ObjectCacheError> {
        unimplemented!()
    }
    fn peek(&self, key: &HookValue, group: &HookValue) -> Option<HookValue> {
        self.held(key, group)
    }
    fn add(
        &self,
        _: &HookValue,
        _: HookValue,
        _: &HookValue,
        _: i64,
    ) -> Result<bool, ObjectCacheError> {
        unimplemented!()
    }
    fn add_multiple(
        &self,
        _: Vec<(Key, HookValue)>,
        _: &HookValue,
        _: i64,
    ) -> Result<Vec<(Key, bool)>, ObjectCacheError> {
        unimplemented!()
    }
    fn set(
        &self,
        key: &HookValue,
        data: HookValue,
        group: &HookValue,
        _expire: i64,
    ) -> Result<bool, ObjectCacheError> {
        let slot = format!("{}/{}", text(group), text(key));
        let mut entries = self.entries.borrow_mut();
        entries.retain(|(k, _)| *k != slot);
        entries.push((slot, data));
        Ok(true)
    }
    fn set_multiple(
        &self,
        _: Vec<(Key, HookValue)>,
        _: &HookValue,
        _: i64,
    ) -> Result<Vec<(Key, bool)>, ObjectCacheError> {
        unimplemented!()
    }
    fn delete(&self, key: &HookValue, group: &HookValue) -> Result<bool, ObjectCacheError> {
        let slot = format!("{}/{}", text(group), text(key));
        self.entries.borrow_mut().retain(|(k, _)| *k != slot);
        Ok(true)
    }
    fn delete_multiple(
        &self,
        _: &[HookValue],
        _: &HookValue,
    ) -> Result<Vec<(Key, bool)>, ObjectCacheError> {
        unimplemented!()
    }
    fn add_global_groups(&self, _groups: &[HookValue]) {}
    fn is_persistent(&self) -> bool {
        false
    }
}

type Filter = Rc<dyn Fn(HookValue, &[HookValue]) -> HookValue>;

/// A PHP throwable as the fakes carry it: whether it is an `Error` or any other throwable.
#[derive(Debug, Clone, Copy)]
struct Thrown {
    error: bool,
}

/// `$thrown instanceof Error`, over [`Thrown`] payloads.
struct FakeThrowables;

impl Throwables for FakeThrowables {
    fn is_error(&self, payload: &dyn std::any::Any) -> bool {
        payload.downcast_ref::<Thrown>().is_some_and(|t| t.error)
    }
}

/// The Hook API with one Rust filter per hook, recording every filter and action in one log, in order.
#[derive(Default)]
struct FakeHooks {
    filters: RefCell<Vec<(String, Filter)>>,
    log: RefCell<Vec<String>>,
    throws: RefCell<Vec<(String, HookError)>>,
}

impl FakeHooks {
    fn on(&self, hook: &str, filter: impl Fn(HookValue, &[HookValue]) -> HookValue + 'static) {
        self.filters
            .borrow_mut()
            .push((hook.to_owned(), Rc::new(filter)));
    }

    fn throw_on(&self, hook: &str, error: bool, message: &str) {
        self.throws.borrow_mut().push((
            hook.to_owned(),
            HookError {
                message: message.to_owned(),
                payload: Some(Rc::new(Thrown { error })),
            },
        ));
    }

    fn fired(&self, hook: &str) -> usize {
        self.log.borrow().iter().filter(|h| *h == hook).count()
    }

    fn actions(&self) -> Vec<String> {
        self.log
            .borrow()
            .iter()
            .filter_map(|h| h.strip_prefix("action ").map(str::to_owned))
            .collect()
    }
}

impl HookApi for FakeHooks {
    fn skip_if_empty(&self, _hook: &HookName, _count: Count) -> Result<bool, HookError> {
        Ok(false)
    }
    fn add_filter(
        &self,
        _: &HookName,
        _: Callback,
        _: &HookValue,
        _: i64,
    ) -> Result<bool, HookError> {
        unimplemented!()
    }
    fn has_filter(
        &self,
        _: &HookName,
        _: Option<&CallbackId>,
        _: Option<i64>,
    ) -> Result<HasFilterResult, HookError> {
        Ok(HasFilterResult::No)
    }
    fn remove_filter(&self, _: &HookName, _: CallbackId, _: &HookValue) -> Result<bool, HookError> {
        unimplemented!()
    }
    fn apply_filters(
        &self,
        hook: &HookName,
        value: HookValue,
        args: Vec<HookValue>,
    ) -> Result<HookValue, HookError> {
        let name = text(hook.value());
        self.log.borrow_mut().push(name.clone());
        if let Some((_, thrown)) = self.throws.borrow().iter().find(|(h, _)| *h == name) {
            return Err(thrown.clone());
        }
        let filter = self
            .filters
            .borrow()
            .iter()
            .find(|(h, _)| *h == name)
            .map(|(_, f)| f.clone());
        Ok(match filter {
            Some(f) => f(value, &args),
            None => value,
        })
    }
    fn do_action(&self, hook: &HookName, _args: Vec<HookValue>) -> Result<(), HookError> {
        self.log
            .borrow_mut()
            .push(format!("action {}", text(hook.value())));
        Ok(())
    }
    fn do_action_ref_array(&self, hook: &HookName, args: Vec<HookValue>) -> Result<(), HookError> {
        self.do_action(hook, args)
    }
    fn do_action_deprecated(
        &self,
        hook: &HookName,
        args: Vec<HookValue>,
        _: &HookValue,
        _: &HookValue,
        _: &HookValue,
    ) -> Result<(), HookError> {
        self.do_action(hook, args)
    }
}

struct NoDiagnostics;

impl Diagnostics for NoDiagnostics {
    fn deprecated_function(&self, _: &str, _: &str, _: &str) -> Result<(), TextError> {
        Ok(())
    }
    fn deprecated_argument(&self, _: &str, _: &str, _: &str) -> Result<(), TextError> {
        Ok(())
    }
    fn trigger_error(&self, _: &str, _: &str, _: ErrorLevel) -> Result<(), TextError> {
        Ok(())
    }
}

/// `wp_kses()` that keeps its input.
struct KeepKses;

impl Kses for KeepKses {
    fn kses(
        &self,
        content: &[u8],
        _: &AllowedSpec,
        _: Option<&Protocols>,
    ) -> Result<Vec<u8>, KsesError> {
        Ok(content.to_vec())
    }
    fn one_attr(&self, _: &[u8], _: &[u8]) -> Result<Vec<u8>, KsesError> {
        unimplemented!()
    }
    fn post(&self, _: &[u8]) -> Result<Vec<u8>, KsesError> {
        unimplemented!()
    }
    fn data(&self, _: &[u8]) -> Result<Vec<u8>, KsesError> {
        unimplemented!()
    }
}

/// Site and network options over lists, logging each call (`get active_plugins`, `update active_plugins`,
/// `get_network active_sitewide_plugins`, …) in the hooks' log so their order shows.
struct FakeOptions {
    site: RefCell<Vec<(String, HookValue)>>,
    network: RefCell<Vec<(String, HookValue)>>,
    hooks: Rc<FakeHooks>,
}

impl FakeOptions {
    fn site(&self, name: &str) -> Option<PhpValue> {
        self.site
            .borrow()
            .iter()
            .find(|(n, _)| n == name)
            .map(|(_, v)| from_hook_value(v).unwrap())
    }

    fn network(&self, name: &str) -> Option<PhpValue> {
        self.network
            .borrow()
            .iter()
            .find(|(n, _)| n == name)
            .map(|(_, v)| from_hook_value(v).unwrap())
    }

    fn log(&self, entry: String) {
        self.hooks.log.borrow_mut().push(entry);
    }

    fn put(list: &RefCell<Vec<(String, HookValue)>>, name: &str, value: HookValue) {
        let mut list = list.borrow_mut();
        list.retain(|(n, _)| n != name);
        list.push((name.to_owned(), value));
    }
}

impl Options for FakeOptions {
    fn get_option(
        &self,
        name: &str,
        default: Option<HookValue>,
    ) -> Result<HookValue, OptionsError> {
        self.log(format!("get {name}"));
        self.hooks
            .apply_filters(
                &HookName::from(format!("option_{name}").as_str()),
                HookValue::Null,
                vec![],
            )
            .map_err(OptionsError::Hook)?;
        self.hooks.log.borrow_mut().pop();
        Ok(self
            .site
            .borrow()
            .iter()
            .find(|(n, _)| n == name)
            .map(|(_, v)| v.clone())
            .or(default)
            .unwrap_or(HookValue::Bool(false)))
    }
    fn add_option(
        &self,
        _: &str,
        _: HookValue,
        _: HookValue,
        _: HookValue,
    ) -> Result<bool, OptionsError> {
        unimplemented!()
    }
    fn update_option(
        &self,
        name: &str,
        value: HookValue,
        _: HookValue,
    ) -> Result<bool, OptionsError> {
        self.log(format!("update {name}"));
        Self::put(&self.site, name, value);
        Ok(true)
    }
    fn delete_option(&self, _: &str) -> Result<bool, OptionsError> {
        unimplemented!()
    }
}

impl NetworkOptions for FakeOptions {
    fn get_network_option(
        &self,
        network_id: Option<u64>,
        name: &str,
        default: Option<HookValue>,
    ) -> Result<HookValue, OptionsError> {
        assert_eq!(
            network_id, None,
            "get_site_option() reads the current network"
        );
        let with_default = if default.is_some() { " (default)" } else { "" };
        self.log(format!("get_network {name}{with_default}"));
        Ok(self
            .network
            .borrow()
            .iter()
            .find(|(n, _)| n == name)
            .map(|(_, v)| v.clone())
            .or(default)
            .unwrap_or(HookValue::Bool(false)))
    }
    fn add_network_option(
        &self,
        _: Option<u64>,
        _: &str,
        _: HookValue,
    ) -> Result<bool, OptionsError> {
        unimplemented!()
    }
    fn update_network_option(
        &self,
        network_id: Option<u64>,
        name: &str,
        value: HookValue,
    ) -> Result<bool, OptionsError> {
        assert_eq!(network_id, None);
        self.log(format!("update_network {name}"));
        Self::put(&self.network, name, value);
        Ok(true)
    }
    fn delete_network_option(&self, _: Option<u64>, _: &str) -> Result<bool, OptionsError> {
        unimplemented!()
    }
}

// ---------------------------------------------------------------------------------------------------------------
// Fixtures.
// ---------------------------------------------------------------------------------------------------------------

struct Site {
    root: PathBuf,
}

impl Site {
    fn new() -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let root = std::env::temp_dir().join(format!(
            "speedyspec-wp-plugins-state-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, AtomicOrdering::Relaxed)
        ));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join("plugins")).unwrap();
        fs::create_dir_all(root.join("mu-plugins")).unwrap();
        Self { root }
    }

    fn write(&self, relative: &str, contents: &str) {
        let path = self.root.join("plugins").join(relative);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, contents).unwrap();
    }

    fn dirs(&self) -> Dirs {
        Dirs {
            plugins: self.root.join("plugins"),
            must_use: self.root.join("mu-plugins"),
            content: self.root.clone(),
        }
    }
}

impl Drop for Site {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

fn plugin(name: &str, extra: &str) -> String {
    format!("<?php\n/**\n * Plugin Name: {name}\n * Version: 1.0\n{extra} */\n")
}

const UPDATE_PHP: &str = "https://wordpress.org/support/update-php/";
const ADMIN: &str = "http://example.org/wp-admin/plugins.php";
const NETWORK_ADMIN: &str = "http://example.org/wp-admin/network/plugins.php";

struct World {
    _site: Site,
    hooks: Rc<FakeHooks>,
    options: Rc<FakeOptions>,
    paused: Rc<FakePausedPlugins>,
    state: State,
}

/// Each plugin path's unmet dependencies: slug, name and why.
type Unmet = Vec<(String, Vec<(String, String, Dependency)>)>;

#[derive(Default)]
struct Setup {
    multisite: bool,
    can_manage_network: bool,
    annotation: Option<String>,
    unmet: Unmet,
    paused: Option<Vec<(String, PhpValue)>>,
    recovery_mode: bool,
}

fn world(site: Site, setup: Setup) -> World {
    let env = Rc::new(FakeEnvironment {
        dirs: site.dirs(),
        multisite: setup.multisite,
        can_manage_network_plugins: setup.can_manage_network,
        wp_version: "7.2-RC2".to_owned(),
        php_version: "8.5.12".to_owned(),
        messages: MessageContext {
            update_php_url: UPDATE_PHP.to_owned(),
            update_php_annotation: setup.annotation.clone(),
            plugins_admin_url: ADMIN.to_owned(),
            network_plugins_admin_url: NETWORK_ADMIN.to_owned(),
            list_item_separator: ", ".to_owned(),
        },
        ..FakeEnvironment::default()
    });
    let hooks = Rc::new(FakeHooks::default());
    let paths = Rc::new(RefCell::new(PluginPaths::new(
        site.dirs().plugins,
        site.dirs().must_use,
    )));
    let catalog = Rc::new(Catalog::new(CatalogDeps {
        env: env.clone(),
        cache: Rc::new(FakeCache::default()),
        hooks: hooks.clone(),
        diagnostics: Rc::new(NoDiagnostics),
        paths: paths.clone(),
        kses: Rc::new(KeepKses),
        text_domains: Rc::new(FakeTextDomains::default()),
        throwables: Rc::new(FakeThrowables),
    }));
    let options = Rc::new(FakeOptions {
        site: RefCell::default(),
        network: RefCell::default(),
        hooks: hooks.clone(),
    });
    let paused = Rc::new(FakePausedPlugins {
        recovery_mode: setup.recovery_mode,
        paused: RefCell::new(setup.paused),
    });
    let state = State::new(StateDeps {
        env,
        options: options.clone(),
        network: options.clone(),
        hooks: hooks.clone(),
        paused: paused.clone(),
        dependencies: Rc::new(FakeDependencies { unmet: setup.unmet }),
        paths,
        throwables: Rc::new(FakeThrowables),
        catalog,
    });
    World {
        _site: site,
        hooks,
        options,
        paused,
        state,
    }
}

fn site_with_plugins() -> Site {
    let site = Site::new();
    site.write("hello/hello.php", &plugin("Hello", ""));
    site.write("dep/dep.php", &plugin("Dep", ""));
    site.write("headerless/headerless.php", "<?php\n// No header.\n");
    site
}

fn list(items: &[&str]) -> HookValue {
    HookValue::Array(
        items
            .iter()
            .enumerate()
            .map(|(i, s)| (Key::Int(i as i64), HookValue::Str((*s).to_owned())))
            .collect(),
    )
}

fn map(items: &[(&str, i64)]) -> HookValue {
    HookValue::Array(
        items
            .iter()
            .map(|(k, v)| (Key::Str((*k).to_owned()), HookValue::Int(*v)))
            .collect(),
    )
}

fn str_list(items: &[(i64, &str)]) -> PhpValue {
    PhpValue::Array(
        items
            .iter()
            .map(|(k, s)| (PhpKey::Int(*k), PhpValue::Str(s.as_bytes().to_vec())))
            .collect(),
    )
}

fn error(code: &str, message: &str) -> PluginError {
    PluginError {
        code: code.to_owned(),
        message: message.to_owned(),
        data: PhpValue::Null,
    }
}

fn unmet(result: Requirements) -> PluginError {
    match result {
        Requirements::Unmet(e) => e,
        Requirements::Filtered(v) => panic!("requirements were met: {v:?}"),
    }
}

// ---------------------------------------------------------------------------------------------------------------
// validate_plugin()
// ---------------------------------------------------------------------------------------------------------------

#[test]
fn validate_refuses_a_path_outside_the_plugins_directory() {
    let w = world(site_with_plugins(), Setup::default());
    for path in [
        "../evil.php",
        "..\\evil.php",
        "a/../../b.php",
        "../",
        "C:/evil.php",
        "//server/share.php",
    ] {
        assert_eq!(
            w.state.validate(path).unwrap().unwrap_err(),
            error("plugin_invalid", "Invalid plugin path."),
            "{path}"
        );
    }
    // `../` at the very end passes validate_file(); the path is the plugins directory, which exists, but
    // get_plugins() has no entry under it.
    assert_eq!(
        w.state.validate("hello/../").unwrap().unwrap_err().code,
        "no_plugin_header"
    );
}

#[test]
fn validate_reports_a_missing_file() {
    let w = world(site_with_plugins(), Setup::default());
    assert_eq!(
        w.state
            .validate("missing/missing.php")
            .unwrap()
            .unwrap_err(),
        error("plugin_not_found", "Plugin file does not exist.")
    );
}

#[test]
fn validate_reports_a_file_without_a_header() {
    let w = world(site_with_plugins(), Setup::default());
    assert_eq!(
        w.state
            .validate("headerless/headerless.php")
            .unwrap()
            .unwrap_err(),
        error(
            "no_plugin_header",
            "The plugin does not have a valid header."
        )
    );
}

#[test]
fn validate_accepts_an_installed_plugin() {
    let w = world(site_with_plugins(), Setup::default());
    let file = w.state.validate("hello/hello.php").unwrap().unwrap();
    assert_eq!(file.as_str(), "hello/hello.php");
    // An empty path passes validate_file(), and the plugins directory itself exists, but get_plugins() has no
    // entry under "".
    assert_eq!(
        w.state.validate("").unwrap().unwrap_err().code,
        "no_plugin_header"
    );
}

#[test]
fn validate_returns_a_hook_throw_from_get_plugins() {
    let w = world(site_with_plugins(), Setup::default());
    w.hooks.throw_on("extra_plugin_headers", false, "boom");
    let thrown = w.state.validate("hello/hello.php").unwrap_err();
    let mapped = w.state.plugin_error(&thrown);
    assert_eq!(mapped.code, PHP_EXCEPTION_CODE);
    assert_eq!(mapped.message, "boom");
}

// ---------------------------------------------------------------------------------------------------------------
// is_plugin_active() and its kin
// ---------------------------------------------------------------------------------------------------------------

#[test]
fn is_active_reads_the_site_list_strictly() {
    let w = world(site_with_plugins(), Setup::default());
    FakeOptions::put(
        &w.options.site,
        "active_plugins",
        list(&["hello/hello.php"]),
    );
    assert!(w.state.is_active("hello/hello.php").unwrap());
    assert!(!w.state.is_active("dep/dep.php").unwrap());
    assert!(w.state.is_inactive("dep/dep.php").unwrap());
    // (array) "hello/hello.php" is a one-element list.
    FakeOptions::put(
        &w.options.site,
        "active_plugins",
        HookValue::Str("hello/hello.php".to_owned()),
    );
    assert!(w.state.is_active("hello/hello.php").unwrap());
    // in_array( …, true ): an int never equals a string.
    FakeOptions::put(
        &w.options.site,
        "active_plugins",
        HookValue::Array(vec![(Key::Int(0), HookValue::Int(5))]),
    );
    assert!(!w.state.is_active("5").unwrap());
}

#[test]
fn is_active_is_true_for_a_network_active_plugin_on_multisite() {
    let w = world(
        site_with_plugins(),
        Setup {
            multisite: true,
            ..Setup::default()
        },
    );
    FakeOptions::put(
        &w.options.network,
        "active_sitewide_plugins",
        map(&[("hello/hello.php", 1_700_000_000)]),
    );
    assert!(w.state.is_active("hello/hello.php").unwrap());
    assert!(w.state.is_active_for_network("hello/hello.php").unwrap());
    assert!(!w.state.is_active_for_network("dep/dep.php").unwrap());
    // The site list is read first; the network map without a default.
    let log = w.hooks.log.borrow().clone();
    assert_eq!(
        log,
        vec![
            "get active_plugins",
            "get_network active_sitewide_plugins",
            "get_network active_sitewide_plugins",
            "get_network active_sitewide_plugins",
        ]
    );
}

#[test]
fn is_active_ignores_the_network_map_on_a_single_site() {
    let w = world(site_with_plugins(), Setup::default());
    FakeOptions::put(
        &w.options.network,
        "active_sitewide_plugins",
        map(&[("hello/hello.php", 1)]),
    );
    assert!(!w.state.is_active("hello/hello.php").unwrap());
    assert!(!w.state.is_active_for_network("hello/hello.php").unwrap());
    assert!(
        !w.hooks
            .log
            .borrow()
            .iter()
            .any(|h| h.starts_with("get_network"))
    );
}

#[test]
fn is_active_returns_an_option_hook_throw() {
    let w = world(site_with_plugins(), Setup::default());
    w.hooks.throw_on("option_active_plugins", true, "bad");
    let thrown = w.state.is_active("hello/hello.php").unwrap_err();
    assert_eq!(w.state.plugin_error(&thrown), error(PHP_ERROR_CODE, "bad"));
}

#[test]
fn is_network_only_reads_the_network_header() {
    let site = site_with_plugins();
    site.write("net/net.php", &plugin("Net", " * Network: true\n"));
    let w = world(site, Setup::default());
    assert!(w.state.is_network_only(" net/net.php ").unwrap());
    assert!(!w.state.is_network_only("hello/hello.php").unwrap());
}

// ---------------------------------------------------------------------------------------------------------------
// ActiveList
// ---------------------------------------------------------------------------------------------------------------

#[test]
fn active_lists_find_and_remove_as_wordpress_does() {
    let mut site = SiteList::new(str_list(&[(0, "a.php"), (1, "b.php")]));
    assert!(site.contains(b"b.php").unwrap());
    assert!(site.remove(b"a.php").unwrap());
    // unset() keeps the other keys.
    assert_eq!(site.value(), &str_list(&[(1, "b.php")]));
    // array_search() needs an array.
    let mut bad = SiteList::new(PhpValue::Bool(false));
    assert_eq!(
        bad.remove(b"a.php").unwrap_err().to_string(),
        "array_search(): Argument #2 ($haystack) must be of type array, false given"
    );

    let mut network =
        NetworkMap::new(from_hook_value(&map(&[("a.php", 1), ("b.php", 2)])).unwrap());
    assert!(network.contains(b"a.php").unwrap());
    assert!(!network.contains(b"c.php").unwrap());
    assert!(network.remove(b"a.php").unwrap());
    assert!(!network.contains(b"a.php").unwrap());
    // isset() on a string reads integer offsets only.
    let string = NetworkMap::new(PhpValue::Str(b"abc".to_vec()));
    assert!(string.contains(b"1").unwrap());
    assert!(!string.contains(b"a.php").unwrap());
    let mut string = string;
    assert_eq!(
        string.remove(b"a.php").unwrap_err().to_string(),
        "Cannot unset string offsets"
    );
}

// ---------------------------------------------------------------------------------------------------------------
// validate_plugin_requirements()
// ---------------------------------------------------------------------------------------------------------------

const LEARN_MORE: &str = "</p><p><a href=\"https://wordpress.org/support/update-php/\">Learn more about updating PHP</a>.";

#[test]
fn requirements_report_an_incompatible_php() {
    let site = site_with_plugins();
    site.write("php/php.php", &plugin("Needs PHP", " * Requires PHP: 99\n"));
    let w = world(site, Setup::default());
    let e = unmet(w.state.validate_requirements("php/php.php").unwrap());
    assert_eq!(e.code, "plugin_php_incompatible");
    assert_eq!(
        e.message,
        format!(
            "<p><strong>Error:</strong> Current PHP version (8.5.12) does not meet minimum requirements for Needs PHP. \
             The plugin requires PHP 99.{LEARN_MORE}</p>"
        )
    );
    assert_eq!(e.data, PhpValue::Null);
    // A core check failed, so the filter never ran.
    assert_eq!(w.hooks.fired("validate_plugin_requirements"), 0);
}

#[test]
fn requirements_carry_the_update_php_annotation() {
    let site = site_with_plugins();
    site.write("php/php.php", &plugin("Needs PHP", " * Requires PHP: 99\n"));
    let w = world(
        site,
        Setup {
            annotation: Some("Ask your host.".to_owned()),
            ..Setup::default()
        },
    );
    let e = unmet(w.state.validate_requirements("php/php.php").unwrap());
    assert!(
        e.message
            .ends_with(&format!("{LEARN_MORE}</p><p><em>Ask your host.</em></p>")),
        "{}",
        e.message
    );
}

#[test]
fn requirements_report_an_incompatible_wordpress() {
    let site = site_with_plugins();
    site.write(
        "wp/wp.php",
        &plugin("Needs WP", " * Requires at least: 99.0\n"),
    );
    let w = world(site, Setup::default());
    let e = unmet(w.state.validate_requirements("wp/wp.php").unwrap());
    assert_eq!(e.code, "plugin_wp_incompatible");
    assert_eq!(
        e.message,
        "<p><strong>Error:</strong> Current WordPress version (7.2-RC2) does not meet minimum requirements for \
         Needs WP. The plugin requires WordPress 99.0.</p>"
    );
}

#[test]
fn requirements_report_both_versions() {
    let site = site_with_plugins();
    site.write(
        "both/both.php",
        &plugin(
            "Needs Both",
            " * Requires at least: 99\n * Requires PHP: 98\n",
        ),
    );
    let w = world(site, Setup::default());
    let e = unmet(w.state.validate_requirements("both/both.php").unwrap());
    assert_eq!(e.code, "plugin_wp_php_incompatible");
    assert_eq!(
        e.message,
        format!(
            "<p><strong>Error:</strong> Current versions of WordPress (7.2-RC2) and PHP (8.5.12) do not meet minimum \
             requirements for Needs Both. The plugin requires WordPress 99 and PHP 98.{LEARN_MORE}</p>"
        )
    );
}

#[test]
fn requirements_name_one_inactive_dependency() {
    let site = site_with_plugins();
    site.write(
        "needy/needy.php",
        &plugin("Needy", " * Requires Plugins: dep\n"),
    );
    let w = world(
        site,
        Setup {
            unmet: vec![(
                "needy/needy.php".to_owned(),
                vec![("dep".to_owned(), "Dep".to_owned(), Dependency::Inactive)],
            )],
            ..Setup::default()
        },
    );
    let e = unmet(w.state.validate_requirements("needy/needy.php").unwrap());
    assert_eq!(e.code, "plugin_missing_dependencies");
    assert_eq!(
        e.message,
        format!(
            "<p><strong>Error:</strong> Needy requires 1 plugin to be installed and activated: Dep. \
             <a href=\"{ADMIN}\">Manage plugins</a>.</p>"
        )
    );
    assert_eq!(
        e.data,
        PhpValue::Array(vec![(
            PhpKey::Str(b"inactive".to_vec()),
            PhpValue::Array(vec![(
                PhpKey::Str(b"dep".to_vec()),
                PhpValue::Str(b"Dep".to_vec())
            )]),
        )])
    );
}

#[test]
fn requirements_name_several_dependencies_in_order() {
    let site = site_with_plugins();
    site.write("needy/needy.php", &plugin("Needy", ""));
    let deps = vec![
        ("dep".to_owned(), "Dep".to_owned(), Dependency::Inactive),
        (
            "gone".to_owned(),
            "Gone".to_owned(),
            Dependency::NotInstalled,
        ),
        (
            "123".to_owned(),
            "Numbered".to_owned(),
            Dependency::Inactive,
        ),
    ];
    let w = world(
        site,
        Setup {
            multisite: true,
            can_manage_network: true,
            unmet: vec![("needy/needy.php".to_owned(), deps)],
            ..Setup::default()
        },
    );
    let e = unmet(w.state.validate_requirements("needy/needy.php").unwrap());
    assert_eq!(
        e.message,
        format!(
            "<p><strong>Error:</strong> Needy requires 3 plugins to be installed and activated: Dep, Gone, Numbered. \
             <a href=\"{NETWORK_ADMIN}\">Manage plugins</a>.</p>"
        )
    );
    // 'inactive' comes first because the first unmet dependency is inactive; "123" keys as an int.
    assert_eq!(
        e.data,
        PhpValue::Array(vec![
            (
                PhpKey::Str(b"inactive".to_vec()),
                PhpValue::Array(vec![
                    (PhpKey::Str(b"dep".to_vec()), PhpValue::Str(b"Dep".to_vec())),
                    (PhpKey::Int(123), PhpValue::Str(b"Numbered".to_vec())),
                ]),
            ),
            (
                PhpKey::Str(b"not_installed".to_vec()),
                PhpValue::Array(vec![(
                    PhpKey::Str(b"gone".to_vec()),
                    PhpValue::Str(b"Gone".to_vec())
                )]),
            ),
        ])
    );
}

#[test]
fn requirements_ask_for_the_network_administrator_without_the_capability() {
    let site = site_with_plugins();
    site.write("needy/needy.php", &plugin("Needy", ""));
    let w = world(
        site,
        Setup {
            multisite: true,
            unmet: vec![(
                "needy/needy.php".to_owned(),
                vec![(
                    "gone".to_owned(),
                    "Gone".to_owned(),
                    Dependency::NotInstalled,
                )],
            )],
            ..Setup::default()
        },
    );
    let e = unmet(w.state.validate_requirements("needy/needy.php").unwrap());
    assert_eq!(
        e.message,
        "<p><strong>Error:</strong> Needy requires 1 plugin to be installed and activated: Gone. \
         Please contact your network administrator.</p>"
    );
}

#[test]
fn requirements_met_answer_the_filter() {
    let site = site_with_plugins();
    site.write(
        "ok/ok.php",
        &plugin("Ok", " * Requires at least: 7.2.0\n * Requires PHP: 8.1\n"),
    );
    let w = world(site, Setup::default());
    match w.state.validate_requirements("ok/ok.php").unwrap() {
        Requirements::Filtered(v) => assert_eq!(v, HookValue::Bool(true)),
        Requirements::Unmet(e) => panic!("{e:?}"),
    }
    assert_eq!(w.hooks.fired("validate_plugin_requirements"), 1);

    // The filter's answer comes back as it is, even a value that is neither true nor a WP_Error.
    w.hooks.on("validate_plugin_requirements", |_, args| {
        assert_eq!(args, &[HookValue::Str("ok/ok.php".to_owned())]);
        HookValue::Bool(false)
    });
    match w.state.validate_requirements("ok/ok.php").unwrap() {
        Requirements::Filtered(v) => assert_eq!(v, HookValue::Bool(false)),
        Requirements::Unmet(e) => panic!("{e:?}"),
    }
}

#[test]
fn requirements_return_a_filter_throw() {
    let site = site_with_plugins();
    site.write("ok/ok.php", &plugin("Ok", ""));
    let w = world(site, Setup::default());
    w.hooks
        .throw_on("validate_plugin_requirements", false, "nope");
    let thrown = w.state.validate_requirements("ok/ok.php").unwrap_err();
    assert_eq!(
        w.state.plugin_error(&thrown),
        error(PHP_EXCEPTION_CODE, "nope")
    );
}

// ---------------------------------------------------------------------------------------------------------------
// validate_active_plugins()
// ---------------------------------------------------------------------------------------------------------------

#[test]
fn validate_active_deactivates_a_removed_plugin_silently() {
    let w = world(site_with_plugins(), Setup::default());
    FakeOptions::put(
        &w.options.site,
        "active_plugins",
        list(&["gone/gone.php", "hello/hello.php"]),
    );
    let invalid = w.state.validate_active().unwrap();
    assert_eq!(
        invalid,
        vec![(
            PhpKey::Str(b"gone/gone.php".to_vec()),
            error("plugin_not_found", "Plugin file does not exist."),
        )]
    );
    // unset() keeps hello's key.
    assert_eq!(
        w.options.site("active_plugins"),
        Some(str_list(&[(1, "hello/hello.php")]))
    );
    assert!(
        w.hooks.actions().is_empty(),
        "a silent deactivation fires no action"
    );
}

#[test]
fn validate_active_resets_a_list_that_is_not_an_array() {
    let w = world(site_with_plugins(), Setup::default());
    FakeOptions::put(
        &w.options.site,
        "active_plugins",
        HookValue::Str("hello/hello.php".to_owned()),
    );
    assert!(w.state.validate_active().unwrap().is_empty());
    assert_eq!(
        w.options.site("active_plugins"),
        Some(PhpValue::Array(Vec::new()))
    );
}

#[test]
fn validate_active_checks_network_plugins_for_a_network_administrator() {
    let w = world(
        site_with_plugins(),
        Setup {
            multisite: true,
            can_manage_network: true,
            ..Setup::default()
        },
    );
    FakeOptions::put(
        &w.options.site,
        "active_plugins",
        list(&["hello/hello.php"]),
    );
    FakeOptions::put(
        &w.options.network,
        "active_sitewide_plugins",
        map(&[("headerless/headerless.php", 10), ("dep/dep.php", 11)]),
    );
    let invalid = w.state.validate_active().unwrap();
    assert_eq!(
        invalid,
        vec![(
            PhpKey::Str(b"headerless/headerless.php".to_vec()),
            error(
                "no_plugin_header",
                "The plugin does not have a valid header."
            ),
        )]
    );
    assert_eq!(
        w.options.network("active_sitewide_plugins"),
        Some(from_hook_value(&map(&[("dep/dep.php", 11)])).unwrap())
    );
    assert_eq!(
        w.options.site("active_plugins"),
        Some(str_list(&[(0, "hello/hello.php")]))
    );
}

#[test]
fn validate_active_leaves_network_plugins_to_network_administrators() {
    let w = world(
        site_with_plugins(),
        Setup {
            multisite: true,
            ..Setup::default()
        },
    );
    FakeOptions::put(
        &w.options.network,
        "active_sitewide_plugins",
        map(&[("gone/gone.php", 10)]),
    );
    assert!(w.state.validate_active().unwrap().is_empty());
}

#[test]
fn validate_active_clears_a_paused_plugin_in_recovery_mode() {
    let w = world(
        site_with_plugins(),
        Setup {
            recovery_mode: true,
            paused: Some(vec![("gone".to_owned(), PhpValue::Str(b"fatal".to_vec()))]),
            ..Setup::default()
        },
    );
    FakeOptions::put(&w.options.site, "active_plugins", list(&["gone/gone.php"]));
    assert_eq!(w.state.validate_active().unwrap().len(), 1);
    assert_eq!(*w.paused.paused.borrow(), Some(Vec::new()));
}

// ---------------------------------------------------------------------------------------------------------------
// is_plugin_paused() and wp_get_plugin_error()
// ---------------------------------------------------------------------------------------------------------------

#[test]
fn paused_plugins_are_read_by_slug() {
    let fatal = PhpValue::Str(b"fatal".to_vec());
    let w = world(
        site_with_plugins(),
        Setup {
            paused: Some(vec![("hello".to_owned(), fatal.clone())]),
            ..Setup::default()
        },
    );
    FakeOptions::put(
        &w.options.site,
        "active_plugins",
        list(&["hello/hello.php"]),
    );
    assert!(w.state.is_paused("hello/hello.php").unwrap());
    assert!(!w.state.is_paused("dep/dep.php").unwrap());
    assert_eq!(w.state.error("hello/other.php"), Some(fatal));
    assert_eq!(w.state.error("dep/dep.php"), None);

    // Inactive: not paused, though the error is still there.
    FakeOptions::put(&w.options.site, "active_plugins", list(&[]));
    assert!(!w.state.is_paused("hello/hello.php").unwrap());
    assert!(w.state.error("hello/hello.php").is_some());
}

#[test]
fn nothing_is_paused_without_the_global() {
    let w = world(site_with_plugins(), Setup::default());
    FakeOptions::put(
        &w.options.site,
        "active_plugins",
        list(&["hello/hello.php"]),
    );
    assert!(!w.state.is_paused("hello/hello.php").unwrap());
    assert_eq!(w.state.error("hello/hello.php"), None);
    // The global is checked before the option is read.
    assert!(w.hooks.log.borrow().is_empty());
}

// ---------------------------------------------------------------------------------------------------------------
// version_compare() and the compatibility checks
// ---------------------------------------------------------------------------------------------------------------

#[test]
fn version_compare_orders_as_php_does() {
    assert_eq!(version_compare("6.9", "6.10"), Ordering::Less);
    assert_eq!(version_compare("1.0-RC1", "1.0"), Ordering::Less);
    let corpus = include_str!("fixtures/version_compare.tsv");
    let mut checked = 0;
    // The first line is the header; versions may start with `#`.
    for line in corpus.lines().skip(1) {
        let mut parts = line.split('\t');
        let (a, b, expected) = (
            parts.next().unwrap(),
            parts.next().unwrap(),
            parts.next().unwrap(),
        );
        let expected = match expected {
            "-1" => Ordering::Less,
            "0" => Ordering::Equal,
            "1" => Ordering::Greater,
            other => panic!("{other}"),
        };
        assert_eq!(
            version_compare(a, b),
            expected,
            "version_compare({a:?}, {b:?})"
        );
        checked += 1;
    }
    assert_eq!(checked, 47 * 47);
}

#[test]
fn compatibility_follows_wordpress() {
    // The WordPress version loses its suffix; a requirement ending in a third `.0` loses it.
    assert!(is_wp_version_compatible("7.2", "7.2-RC2"));
    assert!(is_wp_version_compatible("7.2.0", "7.2-RC2"));
    assert!(is_wp_version_compatible(" 7.2.0 ", "7.2"));
    assert!(!is_wp_version_compatible("7.2.1", "7.2-RC2"));
    assert!(!is_wp_version_compatible("7.3", "7.2"));
    // empty(): '' and '0' are always met.
    assert!(is_wp_version_compatible("", "1.0"));
    assert!(is_wp_version_compatible("0", "1.0"));
    // "0.0.0" becomes "0.0", which is not empty.
    assert!(is_wp_version_compatible("0.0.0", "1.0"));
    assert!(is_php_version_compatible("8.1", "8.5.12"));
    assert!(!is_php_version_compatible("99", "8.5.12"));
    assert!(is_php_version_compatible("0", "8.5.12"));
}

#[test]
fn state_values_convert_back_to_hooks() {
    // The PHP layer reads the network map back as the hook value it stored.
    let value = from_hook_value(&map(&[("a.php", 1)])).unwrap();
    assert_eq!(
        to_hook_value(NetworkMap::new(value).value()),
        map(&[("a.php", 1)])
    );
}

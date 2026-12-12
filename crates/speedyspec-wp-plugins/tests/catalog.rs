//! The plugin catalog (`get_plugins()`, `get_plugin_data()`, `get_mu_plugins()`, `get_dropins()`, `_get_dropins()`,
//! `get_plugin_files()`, `wp_get_plugin_file_editable_extensions()`, `wp_clean_plugins_cache()`) over the contracts'
//! fakes and a temporary directory of fixture plugins.

use std::cell::{Cell, RefCell};
use std::cmp::Ordering;
use std::fs;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::atomic::{AtomicUsize, Ordering as AtomicOrdering};

use speedyspec_php_serialize::semantics::to_php_string;
use speedyspec_php_serialize::{PhpKey, PhpValue};
use speedyspec_wp_hooks_contracts::{
    Callback, CallbackId, Count, HasFilterResult, HookApi, HookError, HookName, HookValue, Key,
};
use speedyspec_wp_kses_contracts::{AllowedAttrs, AllowedSpec, Kses, KsesError, Protocols};
use speedyspec_wp_object_cache_contracts::{ObjectCache, ObjectCacheError};
use speedyspec_wp_plugins::{
    Catalog, CatalogDeps, CatalogError, PluginHeaders, PluginPaths, Throwables, strnatcasecmp,
};
use speedyspec_wp_plugins_contracts::testing::{FakeEnvironment, FakeTextDomains};
use speedyspec_wp_plugins_contracts::{
    Dirs, PHP_ERROR_CODE, PHP_EXCEPTION_CODE, PluginCatalog, PluginEnvironment, PluginFile,
};
use speedyspec_wp_text_contracts::{Diagnostics, ErrorLevel, TextError};

// ---------------------------------------------------------------------------------------------------------------
// Fakes the contracts' `testing` module doesn't have: the object cache, the Hook API and the diagnostics port.
// ---------------------------------------------------------------------------------------------------------------

fn text(value: &HookValue) -> String {
    match value {
        HookValue::Str(s) => s.clone(),
        HookValue::Bytes(b) => String::from_utf8_lossy(b).into_owned(),
        HookValue::Int(i) => i.to_string(),
        _ => String::new(),
    }
}

/// `wp_cache_*` over a list, recording each `set` and `delete` by `group/key`.
#[derive(Default)]
struct FakeCache {
    entries: RefCell<Vec<(String, HookValue)>>,
    sets: RefCell<Vec<String>>,
    deletes: RefCell<Vec<String>>,
}

impl FakeCache {
    fn slot(key: &HookValue, group: &HookValue) -> String {
        format!("{}/{}", text(group), text(key))
    }

    fn held(&self, key: &str, group: &str) -> Option<HookValue> {
        let slot = format!("{group}/{key}");
        self.entries
            .borrow()
            .iter()
            .find(|(k, _)| *k == slot)
            .map(|(_, v)| v.clone())
    }

    fn put(&self, key: &str, group: &str, value: HookValue) {
        let slot = format!("{group}/{key}");
        let mut entries = self.entries.borrow_mut();
        entries.retain(|(k, _)| *k != slot);
        entries.push((slot, value));
    }
}

impl ObjectCache for FakeCache {
    fn get(
        &self,
        key: &HookValue,
        group: &HookValue,
        _force: bool,
    ) -> Result<Option<HookValue>, ObjectCacheError> {
        Ok(self.held(&text(key), &text(group)))
    }
    fn read_with(
        &self,
        key: &HookValue,
        group: &HookValue,
        _force: bool,
        reader: &mut dyn FnMut(Option<&HookValue>),
    ) -> Result<(), ObjectCacheError> {
        reader(self.held(&text(key), &text(group)).as_ref());
        Ok(())
    }
    fn get_multiple(
        &self,
        _keys: &[HookValue],
        _group: &HookValue,
        _force: bool,
    ) -> Result<Vec<(Key, HookValue)>, ObjectCacheError> {
        unimplemented!("the catalog never reads several keys")
    }
    fn peek(&self, key: &HookValue, group: &HookValue) -> Option<HookValue> {
        self.held(&text(key), &text(group))
    }
    fn add(
        &self,
        _key: &HookValue,
        _data: HookValue,
        _group: &HookValue,
        _expire: i64,
    ) -> Result<bool, ObjectCacheError> {
        unimplemented!("the catalog never adds")
    }
    fn add_multiple(
        &self,
        _data: Vec<(Key, HookValue)>,
        _group: &HookValue,
        _expire: i64,
    ) -> Result<Vec<(Key, bool)>, ObjectCacheError> {
        unimplemented!("the catalog never adds")
    }
    fn set(
        &self,
        key: &HookValue,
        data: HookValue,
        group: &HookValue,
        _expire: i64,
    ) -> Result<bool, ObjectCacheError> {
        self.sets.borrow_mut().push(Self::slot(key, group));
        self.put(&text(key), &text(group), data);
        Ok(true)
    }
    fn set_multiple(
        &self,
        _data: Vec<(Key, HookValue)>,
        _group: &HookValue,
        _expire: i64,
    ) -> Result<Vec<(Key, bool)>, ObjectCacheError> {
        unimplemented!("the catalog never sets several keys")
    }
    fn delete(&self, key: &HookValue, group: &HookValue) -> Result<bool, ObjectCacheError> {
        let slot = Self::slot(key, group);
        self.deletes.borrow_mut().push(slot.clone());
        let mut entries = self.entries.borrow_mut();
        let before = entries.len();
        entries.retain(|(k, _)| *k != slot);
        Ok(entries.len() != before)
    }
    fn delete_multiple(
        &self,
        _keys: &[HookValue],
        _group: &HookValue,
    ) -> Result<Vec<(Key, bool)>, ObjectCacheError> {
        unimplemented!("the catalog never deletes several keys")
    }
    fn add_global_groups(&self, _groups: &[HookValue]) {}
    fn is_persistent(&self) -> bool {
        false
    }
}

type Filter = Rc<dyn Fn(HookValue, &[HookValue]) -> HookValue>;

/// The Hook API with one Rust filter per hook, recording every `apply_filters` call and its arguments.
#[derive(Default)]
struct FakeHooks {
    filters: RefCell<Vec<(String, Filter)>>,
    applied: RefCell<Vec<(String, Vec<HookValue>)>>,
    /// Hooks whose callback throws, and what it throws.
    throws: RefCell<Vec<(String, HookError)>>,
}

impl FakeHooks {
    fn on(&self, hook: &str, filter: impl Fn(HookValue, &[HookValue]) -> HookValue + 'static) {
        self.filters
            .borrow_mut()
            .push((hook.to_owned(), Rc::new(filter)));
    }

    /// Makes the hook's callback throw `thrown` (a [`Thrown`] payload) until [`FakeHooks::stop_throwing`].
    fn throw_on(&self, hook: &str, thrown: Thrown, message: &str) {
        self.throws.borrow_mut().push((
            hook.to_owned(),
            HookError {
                message: message.to_owned(),
                payload: Some(Rc::new(thrown)),
            },
        ));
    }

    fn stop_throwing(&self) {
        self.throws.borrow_mut().clear();
    }

    fn applied(&self, hook: &str) -> usize {
        self.applied
            .borrow()
            .iter()
            .filter(|(h, _)| h == hook)
            .count()
    }
}

impl HookApi for FakeHooks {
    fn skip_if_empty(&self, _hook: &HookName, _count: Count) -> Result<bool, HookError> {
        Ok(false)
    }
    fn add_filter(
        &self,
        _hook: &HookName,
        _callback: Callback,
        _priority: &HookValue,
        _accepted_args: i64,
    ) -> Result<bool, HookError> {
        unimplemented!("the catalog adds no filter")
    }
    fn has_filter(
        &self,
        _hook: &HookName,
        _callback: Option<&CallbackId>,
        _priority: Option<i64>,
    ) -> Result<HasFilterResult, HookError> {
        Ok(HasFilterResult::No)
    }
    fn remove_filter(
        &self,
        _hook: &HookName,
        _callback: CallbackId,
        _priority: &HookValue,
    ) -> Result<bool, HookError> {
        unimplemented!("the catalog removes no filter")
    }
    fn apply_filters(
        &self,
        hook: &HookName,
        value: HookValue,
        args: Vec<HookValue>,
    ) -> Result<HookValue, HookError> {
        let name = text(hook.value());
        self.applied.borrow_mut().push((name.clone(), args.clone()));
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
    fn do_action(&self, _hook: &HookName, _args: Vec<HookValue>) -> Result<(), HookError> {
        Ok(())
    }
    fn do_action_ref_array(
        &self,
        _hook: &HookName,
        _args: Vec<HookValue>,
    ) -> Result<(), HookError> {
        Ok(())
    }
    fn do_action_deprecated(
        &self,
        _hook: &HookName,
        _args: Vec<HookValue>,
        _version: &HookValue,
        _replacement: &HookValue,
        _message: &HookValue,
    ) -> Result<(), HookError> {
        Ok(())
    }
}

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

/// `_deprecated_argument()` and friends, recorded.
#[derive(Default)]
struct FakeDiagnostics {
    deprecated_arguments: RefCell<Vec<(String, String, String)>>,
}

impl Diagnostics for FakeDiagnostics {
    fn deprecated_function(&self, _: &str, _: &str, _: &str) -> Result<(), TextError> {
        Ok(())
    }
    fn deprecated_argument(
        &self,
        function: &str,
        version: &str,
        message: &str,
    ) -> Result<(), TextError> {
        self.deprecated_arguments.borrow_mut().push((
            function.to_owned(),
            version.to_owned(),
            message.to_owned(),
        ));
        Ok(())
    }
    fn trigger_error(&self, _: &str, _: &str, _: ErrorLevel) -> Result<(), TextError> {
        Ok(())
    }
}

// ---------------------------------------------------------------------------------------------------------------
// Fixtures.
// ---------------------------------------------------------------------------------------------------------------

/// A fresh `wp-content` with `plugins` and `mu-plugins`, removed when dropped.
struct Site {
    root: PathBuf,
}

impl Site {
    fn new() -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let root = std::env::temp_dir().join(format!(
            "speedyspec-wp-plugins-catalog-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, AtomicOrdering::Relaxed)
        ));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join("plugins")).unwrap();
        fs::create_dir_all(root.join("mu-plugins")).unwrap();
        Self { root }
    }

    fn plugins(&self) -> PathBuf {
        self.root.join("plugins")
    }

    fn write(&self, relative: &str, contents: &str) {
        let path = self.root.join(relative);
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

fn header(name: &str) -> String {
    format!("<?php\n/**\n * Plugin Name: {name}\n * Version: 1.0\n */\n")
}

/// The calls the markup path makes, in order, shared by [`TaggingEnv`] and [`TaggingKses`].
type Log = Rc<RefCell<Vec<String>>>;

/// [`FakeEnvironment`], with `translate`, `esc_url` and `texturize` tagging their output and logging the call once
/// `tag` is set, so a test sees which field went through which step, and in what order.
struct TaggingEnv {
    inner: FakeEnvironment,
    tag: Cell<bool>,
    log: Log,
}

impl TaggingEnv {
    fn step(&self, name: &str, input: &str, output: String) -> String {
        if !self.tag.get() {
            return input.to_owned();
        }
        self.log.borrow_mut().push(format!("{name} {input}"));
        // Like WordPress's own, each step answers "" for "".
        if input.is_empty() {
            String::new()
        } else {
            output
        }
    }
}

impl PluginEnvironment for TaggingEnv {
    fn dirs(&self) -> Dirs {
        self.inner.dirs()
    }
    fn is_multisite(&self) -> bool {
        self.inner.is_multisite()
    }
    fn can_manage_network_plugins(&self) -> bool {
        self.inner.can_manage_network_plugins()
    }
    fn wp_version(&self) -> String {
        self.inner.wp_version()
    }
    fn php_version(&self) -> String {
        self.inner.php_version()
    }
    fn redirect_on_error(&self, redirect: &str, nonce_action: &str) {
        self.inner.redirect_on_error(redirect, nonce_action);
    }
    fn mark_network_request(&self) {
        self.inner.mark_network_request();
    }
    fn now(&self) -> i64 {
        self.inner.now()
    }
    fn translate(&self, text: &str, domain: &str) -> String {
        self.step("translate", text, format!("T({domain})[{text}]"))
    }
    fn translate_with_context(&self, text: &str, context: &str, domain: &str) -> String {
        self.inner.translate_with_context(text, context, domain)
    }
    fn translate_plural(&self, single: &str, plural: &str, n: i64, domain: &str) -> String {
        self.inner.translate_plural(single, plural, n, domain)
    }
    fn esc_url(&self, url: &str) -> String {
        self.step("esc_url", url, format!("U[{url}]"))
    }
    fn texturize(&self, text: &str) -> String {
        self.step("texturize", text, format!("X[{text}]"))
    }
    fn clear_update_cache(&self) {
        self.inner.clear_update_cache();
    }
    fn update_php_url(&self) -> String {
        self.inner.update_php_url()
    }
    fn update_php_annotation(&self) -> Option<String> {
        self.inner.update_php_annotation()
    }
    fn plugins_admin_url(&self) -> String {
        self.inner.plugins_admin_url()
    }
    fn network_plugins_admin_url(&self) -> String {
        self.inner.network_plugins_admin_url()
    }
    fn list_item_separator(&self) -> String {
        self.inner.list_item_separator()
    }
}

/// One allowlist as tags with their attribute names, in order.
type Allowlist = Vec<(String, Vec<String>)>;

/// `wp_kses()` that tags its input (`""` stays `""`) `K(links)[…]` for the allowlist without `<a>` and `K(all)[…]` for the one with
/// it, logging each call and recording each allowlist's tags and attributes.
struct TaggingKses {
    log: Log,
    allowlists: RefCell<Vec<Allowlist>>,
}

impl Kses for TaggingKses {
    fn kses(
        &self,
        content: &[u8],
        allowed: &AllowedSpec,
        protocols: Option<&Protocols>,
    ) -> Result<Vec<u8>, KsesError> {
        assert!(protocols.is_none(), "wp_kses() is called without protocols");
        let AllowedSpec::Explicit(html) = allowed else {
            panic!("wp_kses() gets an explicit allowlist");
        };
        let tags: Vec<(String, Vec<String>)> = html
            .tags
            .iter()
            .map(|(tag, attrs)| {
                let attrs = match attrs {
                    AllowedAttrs::Empty => Vec::new(),
                    AllowedAttrs::Attrs(map) => map
                        .keys()
                        .map(|a| String::from_utf8_lossy(a).into_owned())
                        .collect(),
                };
                (String::from_utf8_lossy(tag).into_owned(), attrs)
            })
            .collect();
        let kind = if tags.iter().any(|(t, _)| t == "a") {
            "all"
        } else {
            "links"
        };
        self.allowlists.borrow_mut().push(tags);
        let content = String::from_utf8_lossy(content).into_owned();
        self.log.borrow_mut().push(format!("kses {content}"));
        if content.is_empty() {
            return Ok(Vec::new());
        }
        Ok(format!("K({kind})[{content}]").into_bytes())
    }
    fn one_attr(&self, _: &[u8], _: &[u8]) -> Result<Vec<u8>, KsesError> {
        unimplemented!("the catalog calls wp_kses() only")
    }
    fn post(&self, _: &[u8]) -> Result<Vec<u8>, KsesError> {
        unimplemented!("the catalog calls wp_kses() only")
    }
    fn data(&self, _: &[u8]) -> Result<Vec<u8>, KsesError> {
        unimplemented!("the catalog calls wp_kses() only")
    }
}

struct World {
    site: Site,
    env: Rc<TaggingEnv>,
    cache: Rc<FakeCache>,
    hooks: Rc<FakeHooks>,
    diagnostics: Rc<FakeDiagnostics>,
    kses: Rc<TaggingKses>,
    text_domains: Rc<FakeTextDomains>,
    log: Log,
    catalog: Catalog,
}

fn world_with(site: Site, multisite: bool) -> World {
    let log: Log = Rc::default();
    let env = Rc::new(TaggingEnv {
        inner: FakeEnvironment {
            dirs: site.dirs(),
            multisite,
            ..FakeEnvironment::default()
        },
        tag: Cell::new(false),
        log: log.clone(),
    });
    let kses = Rc::new(TaggingKses {
        log: log.clone(),
        allowlists: RefCell::default(),
    });
    let text_domains = Rc::new(FakeTextDomains::default());
    let cache = Rc::new(FakeCache::default());
    let hooks = Rc::new(FakeHooks::default());
    let diagnostics = Rc::new(FakeDiagnostics::default());
    let paths = Rc::new(RefCell::new(PluginPaths::new(
        site.dirs().plugins,
        site.dirs().must_use,
    )));
    let catalog = Catalog::new(CatalogDeps {
        env: env.clone(),
        cache: cache.clone(),
        hooks: hooks.clone(),
        diagnostics: diagnostics.clone(),
        paths,
        kses: kses.clone(),
        text_domains: text_domains.clone(),
        throwables: Rc::new(FakeThrowables),
    });
    World {
        site,
        env,
        cache,
        hooks,
        diagnostics,
        kses,
        text_domains,
        log,
        catalog,
    }
}

/// The fixture plugins directory the read tests share.
fn world() -> World {
    let site = Site::new();
    site.write("plugins/hello.php", &header("A 10"));
    site.write("plugins/zeta/zeta.php", &header("a 2"));
    site.write("plugins/zeta/helper.php", "<?php\n// no header\n");
    site.write("plugins/foo/foo.php", &header("Foo"));
    site.write("plugins/.hidden.php", &header("Hidden"));
    site.write("plugins/.git/x.php", &header("Inside a dot folder"));
    site.write("plugins/zeta/.dot.php", &header("Dot inside a folder"));
    site.write("plugins/index.php", "<?php\n// Silence is golden.\n");
    site.write("plugins/readme.txt", "Plugin Name: Not PHP\n");
    site.write("plugins/deep/sub/too-deep.php", &header("Too deep"));
    world_with(site, false)
}

fn keys(list: &HookValue) -> Vec<String> {
    match list {
        HookValue::Array(items) => items
            .iter()
            .map(|(k, _)| match k {
                Key::Str(s) => s.clone(),
                Key::Int(i) => i.to_string(),
            })
            .collect(),
        other => panic!("not an array: {}", text(other)),
    }
}

fn field<'a>(entry: &'a HookValue, name: &str) -> &'a HookValue {
    match entry {
        HookValue::Array(items) => items
            .iter()
            .find(|(k, _)| *k == Key::Str(name.to_owned()))
            .map(|(_, v)| v)
            .unwrap_or_else(|| panic!("no {name}")),
        _ => panic!("not an array"),
    }
}

fn entry<'a>(list: &'a HookValue, key: &str) -> &'a HookValue {
    field(list, key)
}

// ---------------------------------------------------------------------------------------------------------------
// strnatcasecmp().
// ---------------------------------------------------------------------------------------------------------------

#[test]
fn catalog_strnatcasecmp_matches_php() {
    // Each answer is what PHP 8.5's strnatcasecmp() returned for the pair.
    let cases: [(&str, &str, Ordering); 20] = [
        ("a 2", "A 10", Ordering::Less),
        ("Plugin 2", "plugin 10", Ordering::Less),
        ("abc", "ABC", Ordering::Equal),
        ("a09", "a9", Ordering::Less),
        ("a1", "a01", Ordering::Greater),
        ("x 1", "x1", Ordering::Equal),
        ("0", "00", Ordering::Equal),
        ("", "", Ordering::Equal),
        ("", "a", Ordering::Less),
        ("img12", "img10", Ordering::Greater),
        ("1.010", "1.02", Ordering::Less),
        ("a  b", "a b", Ordering::Equal),
        ("007", "7", Ordering::Equal),
        ("a\0b", "a", Ordering::Greater),
        ("Z", "a", Ordering::Greater),
        ("_", "a", Ordering::Greater),
        ("10", "9", Ordering::Greater),
        ("a ", "a", Ordering::Greater),
        (" a", "a", Ordering::Equal),
        ("0.5", "0.10", Ordering::Less),
    ];
    for (a, b, want) in cases {
        assert_eq!(strnatcasecmp(a, b), want, "strnatcasecmp({a:?}, {b:?})");
    }
}

// ---------------------------------------------------------------------------------------------------------------
// get_plugins().
// ---------------------------------------------------------------------------------------------------------------

#[test]
fn catalog_lists_root_and_folder_plugins_sorted_by_name() {
    let w = world();
    let all = w.catalog.get_plugins("").unwrap();
    // No Name: zeta/helper.php and index.php. Dotfiles and dot folders: skipped. Two levels deep: not scanned.
    // Sorted by Name with strnatcasecmp: "a 2" < "A 10" < "Foo".
    assert_eq!(keys(&all), ["zeta/zeta.php", "hello.php", "foo/foo.php"]);
}

#[test]
fn catalog_header_array_has_rc2_keys_in_order() {
    let w = world();
    let all = w.catalog.get_plugins("").unwrap();
    let hello = entry(&all, "hello.php");
    assert_eq!(
        keys(hello),
        [
            "Name",
            "PluginURI",
            "Version",
            "Description",
            "Author",
            "AuthorURI",
            "TextDomain",
            "DomainPath",
            "Network",
            "RequiresWP",
            "RequiresPHP",
            "UpdateURI",
            "RequiresPlugins",
            "Title",
            "AuthorName",
        ]
    );
    assert_eq!(text(field(hello, "Name")), "A 10");
    assert_eq!(text(field(hello, "Title")), "A 10");
    assert!(matches!(field(hello, "Network"), HookValue::Bool(false)));
    // A single-file plugin keeps an empty text domain; a folder plugin falls back to its folder.
    assert_eq!(text(field(hello, "TextDomain")), "");
    assert_eq!(
        text(field(entry(&all, "zeta/zeta.php"), "TextDomain")),
        "zeta"
    );
}

#[test]
fn catalog_second_call_is_served_from_the_cache() {
    let w = world();
    let first = w.catalog.get_plugins("").unwrap();
    // A plugin added after the first read stays unseen until the cache is cleaned.
    w.site.write("plugins/later.php", &header("Later"));
    let second = w.catalog.get_plugins("").unwrap();
    assert_eq!(keys(&first), keys(&second));
    assert_eq!(*w.cache.sets.borrow(), ["plugins/plugins"]);
    // Five readable .php files were read once each: the three plugins, zeta/helper.php and index.php.
    assert_eq!(w.hooks.applied("extra_plugin_headers"), 5);

    // The cache entry has WordPress's shape: folder => file => header array.
    let held = w.cache.held("plugins", "plugins").unwrap();
    assert_eq!(keys(&held), [""]);
    assert_eq!(keys(entry(&held, "")), keys(&first));

    w.catalog.clean_cache(false).unwrap();
    assert_eq!(w.env.inner.update_cache_clears.get(), 0);
    assert_eq!(*w.cache.deletes.borrow(), ["plugins/plugins"]);
    let third = w.catalog.get_plugins("").unwrap();
    assert!(keys(&third).contains(&"later.php".to_owned()));
}

#[test]
fn catalog_clean_cache_true_also_clears_the_update_cache() {
    let w = world();
    w.catalog.get_plugins("").unwrap();
    w.catalog.clean_cache(true).unwrap();
    assert_eq!(w.env.inner.update_cache_clears.get(), 1);
    assert!(w.cache.held("plugins", "plugins").is_none());
}

#[test]
fn catalog_cached_folder_is_returned_as_stored() {
    let w = world();
    let stored = HookValue::Array(vec![(
        Key::Str("x.php".to_owned()),
        HookValue::Array(vec![(
            Key::Str("Name".to_owned()),
            HookValue::Str("Stored".to_owned()),
        )]),
    )]);
    w.cache.put(
        "plugins",
        "plugins",
        HookValue::Array(vec![(Key::Str(String::new()), stored)]),
    );
    let all = w.catalog.get_plugins("").unwrap();
    assert_eq!(keys(&all), ["x.php"]);
    assert!(w.cache.sets.borrow().is_empty());
}

#[test]
fn catalog_folder_keys_are_relative_to_the_folder() {
    let w = world();
    let inside = w.catalog.get_plugins("/foo").unwrap();
    assert_eq!(keys(&inside), ["foo.php"]);
    // Each folder gets its own entry beside the others.
    w.catalog.get_plugins("").unwrap();
    let held = w.cache.held("plugins", "plugins").unwrap();
    assert_eq!(keys(&held), ["/foo", ""]);
}

#[test]
fn catalog_empty_folder_is_not_cached() {
    let w = world();
    let none = w.catalog.get_plugins("/missing").unwrap();
    assert_eq!(keys(&none), Vec::<String>::new());
    assert!(w.cache.sets.borrow().is_empty());
}

#[test]
fn catalog_plugins_maps_to_plugin_data() {
    let w = world();
    let all = w.catalog.plugins("").unwrap();
    let files: Vec<&str> = all.iter().map(|p| p.file.as_str()).collect();
    assert_eq!(files, ["zeta/zeta.php", "hello.php", "foo/foo.php"]);
    assert_eq!(all[0].name, "a 2");
    assert_eq!(all[0].version, "1.0");
    assert_eq!(all[0].title, "a 2");
    assert_eq!(all[0].text_domain, "zeta");
}

// ---------------------------------------------------------------------------------------------------------------
// get_plugin_data().
// ---------------------------------------------------------------------------------------------------------------

#[test]
fn catalog_data_reads_every_header() {
    let w = world();
    w.site.write(
        "plugins/full/full.php",
        "<?php\n/*\nPlugin Name: Full\nPlugin URI: https://example.org/full\nVersion: 2.1\nDescription: Does it all.\n\
         Author: Ann\nAuthor URI: https://example.org/ann\nText Domain: full-td\nDomain Path: /languages\nNetwork: TRUE\n\
         Requires at least: 6.0\nRequires PHP: 8.1\nUpdate URI: false\nRequires Plugins: hello, zeta\n*/\n",
    );
    let data = w
        .catalog
        .data(&w.site.plugins().join("full/full.php"), false, false)
        .unwrap();
    let get = |name: &str| data.get(name).cloned();
    assert_eq!(get("Name"), Some(PhpValue::Str(b"Full".to_vec())));
    assert_eq!(
        get("PluginURI"),
        Some(PhpValue::Str(b"https://example.org/full".to_vec()))
    );
    assert_eq!(get("TextDomain"), Some(PhpValue::Str(b"full-td".to_vec())));
    assert_eq!(get("Network"), Some(PhpValue::Bool(true)));
    assert_eq!(
        get("RequiresPlugins"),
        Some(PhpValue::Str(b"hello, zeta".to_vec()))
    );
    assert_eq!(get("Title"), Some(PhpValue::Str(b"Full".to_vec())));
    assert_eq!(get("AuthorName"), Some(PhpValue::Str(b"Ann".to_vec())));
    assert_eq!(get("_sitewide"), None);
    assert!(w.diagnostics.deprecated_arguments.borrow().is_empty());

    let typed = data.to_plugin_data("full/full.php");
    assert!(typed.network);
    assert_eq!(typed.requires_plugins, ["hello", "zeta"]);
    assert_eq!(typed.author_name, "Ann");
}

#[test]
fn catalog_site_wide_only_is_deprecated_for_network() {
    let w = world();
    w.site.write(
        "plugins/old/old.php",
        "<?php\n/*\nPlugin Name: Old\nSite Wide Only: true\n*/\n",
    );
    let data = w
        .catalog
        .data(&w.site.plugins().join("old/old.php"), false, false)
        .unwrap();
    assert_eq!(data.get("Network"), Some(&PhpValue::Bool(true)));
    assert_eq!(
        *w.diagnostics.deprecated_arguments.borrow(),
        [(
            "get_plugin_data".to_owned(),
            "3.0.0".to_owned(),
            "The <code>Site Wide Only: true</code> plugin header is deprecated. Use <code>Network: true</code> instead."
                .to_owned()
        )]
    );
}

#[test]
fn catalog_extra_plugin_headers_come_first() {
    let w = world();
    w.hooks.on("extra_plugin_headers", |_, _| {
        HookValue::Array(vec![(Key::Int(0), HookValue::Str("Funding".to_owned()))])
    });
    w.site.write(
        "plugins/fund/fund.php",
        "<?php\n/*\nPlugin Name: Fund\nFunding: https://x.test\n*/\n",
    );
    let data = w
        .catalog
        .data(&w.site.plugins().join("fund/fund.php"), false, false)
        .unwrap();
    assert_eq!(data.fields[0].0, PhpKey::Str(b"Funding".to_vec()));
    assert_eq!(
        data.get("Funding"),
        Some(&PhpValue::Str(b"https://x.test".to_vec()))
    );
    assert_eq!(data.get("Name"), Some(&PhpValue::Str(b"Fund".to_vec())));
}

#[test]
fn catalog_extra_headers_that_are_not_an_array_throw_a_type_error() {
    let w = world();
    w.hooks.on("extra_plugin_headers", |_, _| {
        HookValue::Str("Funding".to_owned())
    });
    let failed = w
        .catalog
        .data(&w.site.plugins().join("hello.php"), false, false)
        .unwrap_err();
    assert!(
        matches!(&failed, CatalogError::Type(m) if m == "array_combine(): Argument #1 ($keys) must be of type array, string given"),
        "{failed:?}"
    );
}

const FULL: &str = "<?php\n/*\nPlugin Name: Full\nPlugin URI: https://example.org/full\nVersion: 2.1\n\
Description: Does it all.\nAuthor: Ann\nAuthor URI: https://example.org/ann\nText Domain: full-td\n\
Domain Path: /languages\n*/\n";

/// `get_plugin_data( $file, $markup, $translate )` on `relative` under the plugins directory, with tagging on.
fn marked(w: &World, relative: &str, markup: bool, translate: bool) -> PluginHeaders {
    w.env.tag.set(true);
    w.catalog
        .data(&w.site.plugins().join(relative), markup, translate)
        .unwrap()
}

fn s(headers: &PluginHeaders, name: &str) -> String {
    headers.text(name)
}

#[test]
fn catalog_markup_and_translation_follow_rc2_step_by_step() {
    let w = world();
    w.site.write("plugins/full/full.php", FULL);
    let data = marked(&w, "full/full.php", true, true);

    // The plugin's own text domain is loaded from its folder and Domain Path.
    assert_eq!(
        *w.text_domains.loaded.borrow(),
        [(
            "full-td".to_owned(),
            "full/full.php".to_owned(),
            "/languages".to_owned()
        )]
    );
    // Translate six fields, kses four, esc_url two, texturize the description, then translate "By %s.".
    assert_eq!(
        *w.log.borrow(),
        [
            "translate Full",
            "translate https://example.org/full",
            "translate Does it all.",
            "translate Ann",
            "translate https://example.org/ann",
            "translate 2.1",
            "kses T(full-td)[Full]",
            "kses T(full-td)[Ann]",
            "kses T(full-td)[Does it all.]",
            "kses T(full-td)[2.1]",
            "esc_url T(full-td)[https://example.org/full]",
            "esc_url T(full-td)[https://example.org/ann]",
            "texturize K(all)[T(full-td)[Does it all.]]",
            "translate By %s.",
        ]
    );
    let plugin_uri = "U[T(full-td)[https://example.org/full]]";
    let author_uri = "U[T(full-td)[https://example.org/ann]]";
    let author_link = format!("<a href=\"{author_uri}\">K(all)[T(full-td)[Ann]]</a>");
    assert_eq!(s(&data, "Name"), "K(links)[T(full-td)[Full]]");
    assert_eq!(s(&data, "PluginURI"), plugin_uri);
    assert_eq!(s(&data, "AuthorURI"), author_uri);
    assert_eq!(s(&data, "Version"), "K(all)[T(full-td)[2.1]]");
    assert_eq!(
        s(&data, "Title"),
        format!("<a href=\"{plugin_uri}\">K(links)[T(full-td)[Full]]</a>")
    );
    assert_eq!(s(&data, "Author"), author_link);
    // AuthorName is the sanitized author, taken before the link.
    assert_eq!(s(&data, "AuthorName"), "K(all)[T(full-td)[Ann]]");
    assert_eq!(
        s(&data, "Description"),
        format!("X[K(all)[T(full-td)[Does it all.]]] <cite>T(default)[By {author_link}.]</cite>")
    );
    // Keys keep RC2's order; markup adds nothing new.
    let keys: Vec<String> = data
        .fields
        .iter()
        .map(|(k, _)| match k {
            PhpKey::Str(b) => String::from_utf8_lossy(b).into_owned(),
            PhpKey::Int(i) => i.to_string(),
        })
        .collect();
    assert_eq!(keys.last().map(String::as_str), Some("AuthorName"));
    assert_eq!(keys.len(), 15);
}

#[test]
fn catalog_kses_gets_rc2_allowlists() {
    let w = world();
    w.site.write("plugins/full/full.php", FULL);
    marked(&w, "full/full.php", true, false);
    let in_links = vec![
        ("abbr".to_owned(), vec!["title".to_owned()]),
        ("acronym".to_owned(), vec!["title".to_owned()]),
        ("code".to_owned(), vec![]),
        ("em".to_owned(), vec![]),
        ("strong".to_owned(), vec![]),
    ];
    let mut all = in_links.clone();
    all.push(("a".to_owned(), vec!["href".to_owned(), "title".to_owned()]));
    // Name gets the link-safe list; Author, Description and Version the one with <a>.
    assert_eq!(
        *w.kses.allowlists.borrow(),
        [in_links, all.clone(), all.clone(), all]
    );
}

#[test]
fn catalog_translate_without_markup_sanitizes_but_links_nothing() {
    let w = world();
    w.site.write("plugins/full/full.php", FULL);
    let data = marked(&w, "full/full.php", false, true);
    assert_eq!(s(&data, "Title"), "K(links)[T(full-td)[Full]]");
    assert_eq!(s(&data, "Author"), "K(all)[T(full-td)[Ann]]");
    assert_eq!(s(&data, "Description"), "K(all)[T(full-td)[Does it all.]]");
    assert_eq!(
        s(&data, "PluginURI"),
        "U[T(full-td)[https://example.org/full]]"
    );
    assert!(!w.log.borrow().iter().any(|c| c.starts_with("texturize")));
    assert!(!w.log.borrow().iter().any(|c| c == "translate By %s."));
}

#[test]
fn catalog_markup_without_translate_loads_and_translates_no_header() {
    let w = world();
    w.site.write("plugins/full/full.php", FULL);
    let data = marked(&w, "full/full.php", true, false);
    assert!(w.text_domains.loaded.borrow().is_empty());
    assert_eq!(s(&data, "Name"), "K(links)[Full]");
    assert_eq!(
        s(&data, "Title"),
        "<a href=\"U[https://example.org/full]\">K(links)[Full]</a>"
    );
    let translated: Vec<String> = w
        .log
        .borrow()
        .iter()
        .filter(|c| c.starts_with("translate"))
        .cloned()
        .collect();
    assert_eq!(translated, ["translate By %s."]);
}

#[test]
fn catalog_hello_dolly_translates_with_the_default_domain() {
    let w = world();
    // hello.php has no Text Domain, and a root file gets no folder fallback.
    let data = marked(&w, "hello.php", false, true);
    assert!(w.text_domains.loaded.borrow().is_empty());
    assert_eq!(s(&data, "Name"), "K(links)[T(default)[A 10]]");
    assert_eq!(s(&data, "Version"), "K(all)[T(default)[1.0]]");
}

#[test]
fn catalog_root_file_without_domain_is_not_translated() {
    let w = world();
    w.site.write("plugins/lone.php", &header("Lone"));
    let data = marked(&w, "lone.php", true, true);
    assert!(w.text_domains.loaded.borrow().is_empty());
    assert_eq!(s(&data, "Name"), "K(links)[Lone]");
    // No URI: no title link. No author: no byline. Empty fields still pass through kses, esc_url and texturize.
    assert_eq!(s(&data, "Title"), "K(links)[Lone]");
    assert_eq!(s(&data, "Author"), "");
    assert_eq!(s(&data, "Description"), "");
    let log = w.log.borrow();
    assert!(log.iter().any(|c| c == "esc_url "));
    assert!(log.iter().any(|c| c == "texturize "));
    assert!(!w.log.borrow().iter().any(|c| c == "translate By %s."));
}

// ---------------------------------------------------------------------------------------------------------------
// get_mu_plugins(), get_dropins(), _get_dropins().
// ---------------------------------------------------------------------------------------------------------------

#[test]
fn catalog_must_use_lists_every_php_file_named_or_not() {
    let w = world();
    w.site
        .write("mu-plugins/b-loader.php", &header("Loader 10"));
    w.site
        .write("mu-plugins/a-nameless.php", "<?php\n// nothing\n");
    w.site.write("mu-plugins/.dot.php", &header("Loader 2"));
    w.site
        .write("mu-plugins/index.php", "<?php // Silence is golden.");
    w.site.write("mu-plugins/notes.txt", "Plugin Name: Not PHP");
    w.site.write("mu-plugins/sub/inner.php", &header("Inner"));
    let mu = w.catalog.get_mu_plugins().unwrap();
    let files: Vec<&str> = mu.iter().map(|(f, _)| f.as_str()).collect();
    // A nameless file is named after itself; index.php of 30 bytes or less is dropped; dotfiles are kept; "Loader 2"
    // sorts before "Loader 10".
    assert_eq!(files, ["a-nameless.php", ".dot.php", "b-loader.php"]);
    assert_eq!(
        mu[0].1.get("Name"),
        Some(&PhpValue::Str(b"a-nameless.php".to_vec()))
    );

    let typed = w.catalog.must_use().unwrap();
    assert_eq!(typed[1].name, "Loader 2");
    assert_eq!(typed[1].file, ".dot.php");
}

#[test]
fn catalog_must_use_keeps_a_long_index() {
    let w = world();
    w.site.write(
        "mu-plugins/index.php",
        "<?php\n// This file is longer than thirty bytes.\n",
    );
    let mu = w.catalog.get_mu_plugins().unwrap();
    assert_eq!(mu.len(), 1);
    assert_eq!(mu[0].0, "index.php");
}

#[test]
fn catalog_dropins_lists_known_files_sorted_by_file() {
    let w = world();
    w.site.write("object-cache.php", &header("Object Cache"));
    w.site.write("db.php", "<?php\n");
    w.site.write("advanced-cache.php", &header("Advanced"));
    w.site.write("sunrise.php", &header("Sunrise"));
    w.site.write("random.php", &header("Random"));
    let dropins = w.catalog.get_dropins().unwrap();
    let files: Vec<&str> = dropins.iter().map(|(f, _)| f.as_str()).collect();
    // sunrise.php is only a drop-in on a multisite.
    assert_eq!(files, ["advanced-cache.php", "db.php", "object-cache.php"]);
    assert_eq!(
        dropins[1].1.get("Name"),
        Some(&PhpValue::Str(b"db.php".to_vec()))
    );
    assert_eq!(w.catalog.dropins().unwrap().len(), 3);
}

#[test]
fn catalog_dropin_table_follows_rc2() {
    let single = world();
    let table = single.catalog.dropin_table();
    let files: Vec<&str> = table.iter().map(|d| d.file.as_str()).collect();
    assert_eq!(
        files,
        [
            "advanced-cache.php",
            "db.php",
            "db-error.php",
            "install.php",
            "maintenance.php",
            "object-cache.php",
            "php-error.php",
            "fatal-error-handler.php",
        ]
    );
    assert_eq!(table[0].description, "Advanced caching plugin.");
    assert_eq!(table[0].constant.as_deref(), Some("WP_CACHE"));
    assert_eq!(table[1].constant, None);

    let multi = world_with(Site::new(), true);
    let table = multi.catalog.dropin_table();
    assert_eq!(table.len(), 12);
    assert_eq!(table[8].file, "sunrise.php");
    assert_eq!(table[8].constant.as_deref(), Some("SUNRISE"));
    assert_eq!(table[11].file, "blog-suspended.php");
}

// ---------------------------------------------------------------------------------------------------------------
// get_plugin_files(), wp_get_plugin_file_editable_extensions().
// ---------------------------------------------------------------------------------------------------------------

fn sorted(mut list: Vec<String>) -> Vec<String> {
    list.sort();
    list
}

#[test]
fn catalog_files_lists_the_folder_minus_exclusions() {
    let w = world();
    w.site.write("plugins/zeta/js/app.js", "");
    w.site.write("plugins/zeta/node_modules/dep/index.js", "");
    w.site.write("plugins/zeta/vendor/autoload.php", "");
    w.site.write("plugins/zeta/CVS/Root", "");
    w.site.write("plugins/zeta/bower_components/x.js", "");
    w.site.write("plugins/zeta/lib/vendor/kept.php", "");
    fs::create_dir_all(w.site.plugins().join("zeta/empty")).unwrap();
    let files = w
        .catalog
        .files(&PluginFile::for_tests("zeta/zeta.php"))
        .unwrap();
    // The plugin's own file first; hidden files skipped; exclusions apply at the top level only; an empty folder
    // is listed (list_files() gives it a trailing slash, which plugin_basename() trims).
    assert_eq!(files[0], "zeta/zeta.php");
    assert_eq!(
        sorted(files),
        [
            "zeta/empty",
            "zeta/helper.php",
            "zeta/js/app.js",
            "zeta/lib/vendor/kept.php",
            "zeta/zeta.php",
        ]
    );
    let (_, args) = w
        .hooks
        .applied
        .borrow()
        .iter()
        .find(|(h, _)| h == "plugin_files_exclusions")
        .cloned()
        .expect("plugin_files_exclusions fired");
    assert!(args.is_empty());
}

#[test]
fn catalog_files_follow_the_exclusions_filter() {
    let w = world();
    w.site.write("plugins/zeta/vendor/autoload.php", "");
    w.site.write("plugins/zeta/docs/a.md", "");
    w.hooks.on("plugin_files_exclusions", |_, _| {
        HookValue::Str("docs".to_owned())
    });
    let files = w
        .catalog
        .files(&PluginFile::for_tests("zeta/zeta.php"))
        .unwrap();
    assert_eq!(
        sorted(files),
        [
            "zeta/helper.php",
            "zeta/vendor/autoload.php",
            "zeta/zeta.php"
        ]
    );
}

#[test]
fn catalog_files_of_a_single_file_plugin_is_itself() {
    let w = world();
    let files = w
        .catalog
        .files(&PluginFile::for_tests("hello.php"))
        .unwrap();
    assert_eq!(files, ["hello.php"]);
    assert_eq!(w.hooks.applied("plugin_files_exclusions"), 0);
}

#[test]
fn catalog_editable_extensions_are_rc2_defaults_through_the_filter() {
    let w = world();
    let seen = Rc::new(Cell::new(false));
    let saw = seen.clone();
    w.hooks.on("editable_extensions", move |value, args| {
        saw.set(matches!(args, [HookValue::Str(p)] if p == "zeta/zeta.php"));
        value
    });
    let list = w
        .catalog
        .editable_extensions(&PluginFile::for_tests("zeta/zeta.php"))
        .unwrap();
    assert!(seen.get());
    let list: Vec<String> = list
        .iter()
        .map(|(_, v)| String::from_utf8_lossy(&to_php_string(v)).into_owned())
        .collect();
    assert_eq!(list.len(), 33);
    assert_eq!(list[0], "bash");
    assert_eq!(list[10], "mjs");
    assert_eq!(list[32], "yml");
}

// ---------------------------------------------------------------------------------------------------------------
// Fix round 1: throws, a corrupted cache, stable sorting, messages.
// ---------------------------------------------------------------------------------------------------------------

#[test]
fn catalog_must_use_and_dropins_return_hook_throws_then_recover() {
    let w = world();
    w.site.write("mu-plugins/loader.php", &header("Loader"));
    w.site.write("db.php", &header("DB"));

    // A PHP Error thrown by an extra_plugin_headers callback.
    w.hooks.throw_on(
        "extra_plugin_headers",
        Thrown { error: true },
        "Call to undefined function x()",
    );
    let failed = w.catalog.must_use().unwrap_err();
    assert_eq!(failed.code, PHP_ERROR_CODE);
    assert_eq!(failed.message, "Call to undefined function x()");
    assert_eq!(failed.data, PhpValue::Null);
    assert_eq!(w.catalog.dropins().unwrap_err().code, PHP_ERROR_CODE);

    // Any other throwable.
    w.hooks.stop_throwing();
    w.hooks
        .throw_on("extra_plugin_headers", Thrown { error: false }, "boom");
    let failed = w.catalog.dropins().unwrap_err();
    assert_eq!(failed.code, PHP_EXCEPTION_CODE);
    assert_eq!(failed.message, "boom");
    assert_eq!(w.catalog.must_use().unwrap_err().code, PHP_EXCEPTION_CODE);

    // Once the callback stops throwing, the next calls answer their lists.
    w.hooks.stop_throwing();
    let mu = w.catalog.must_use().unwrap();
    assert_eq!(mu.len(), 1);
    assert_eq!(mu[0].name, "Loader");
    assert_eq!(w.catalog.dropins().unwrap()[0].file, "db.php");
}

#[test]
fn catalog_get_plugins_returns_a_hook_throw_and_caches_nothing() {
    let w = world();
    w.hooks
        .throw_on("extra_plugin_headers", Thrown { error: false }, "boom");
    let failed = w.catalog.get_plugins("").unwrap_err();
    assert!(
        matches!(&failed, CatalogError::Hook(e) if e.message == "boom"),
        "{failed:?}"
    );
    assert!(w.cache.sets.borrow().is_empty());
}

#[test]
fn catalog_scalar_cache_value_fails_on_the_write_as_php_does() {
    // true, an int or a float: isset() misses, the scan runs, and the write throws.
    for scalar in [
        HookValue::Bool(true),
        HookValue::Int(5),
        HookValue::Float(1.5),
    ] {
        let w = world();
        w.cache.put("plugins", "plugins", scalar);
        let failed = w.catalog.get_plugins("").unwrap_err();
        assert!(
            matches!(&failed, CatalogError::Error(m) if m == "Cannot use a scalar value as an array"),
            "{failed:?}"
        );
        assert!(w.cache.sets.borrow().is_empty());
        assert_eq!(w.hooks.applied("extra_plugin_headers"), 5);
    }

    // With nothing to scan, get_plugins() returns before the write, so nothing throws.
    let w = world();
    w.cache.put("plugins", "plugins", HookValue::Bool(true));
    assert_eq!(keys(&w.catalog.get_plugins("/missing").unwrap()).len(), 0);

    // A falsy value is array(), as `! $cache_plugins` makes it.
    let w = world();
    w.cache
        .put("plugins", "plugins", HookValue::Str("0".to_owned()));
    assert_eq!(keys(&w.catalog.get_plugins("").unwrap()).len(), 3);
}

#[test]
fn catalog_string_cache_value_follows_php_string_offsets() {
    // A string key into a string: the write throws a TypeError.
    let w = world();
    w.cache
        .put("plugins", "plugins", HookValue::Str("abc".to_owned()));
    let failed = w.catalog.get_plugins("").unwrap_err();
    assert!(
        matches!(&failed, CatalogError::Type(m) if m == "Cannot access offset of type string on string"),
        "{failed:?}"
    );

    // "0" is an empty folder but an int key: isset( "abc"[0] ) hits, and the character comes back.
    let w = world();
    w.cache
        .put("plugins", "plugins", HookValue::Str("abc".to_owned()));
    let hit = w.catalog.get_plugins("0").unwrap();
    assert!(
        matches!(&hit, HookValue::Str(c) if c == "a"),
        "{}",
        text(&hit)
    );
    assert!(w.cache.sets.borrow().is_empty());

    // An int key past the end: the scan runs and "Array"[0] is written at the offset, padded with spaces.
    let w = world();
    w.site.write("plugins7/seven.php", &header("Seven"));
    w.cache
        .put("plugins", "plugins", HookValue::Str("abc".to_owned()));
    let listed = w.catalog.get_plugins("7").unwrap();
    assert_eq!(keys(&listed), ["seven.php"]);
    let held = w.cache.held("plugins", "plugins").unwrap();
    assert!(
        matches!(&held, HookValue::Str(s) if s == "abc    A"),
        "{}",
        text(&held)
    );
}

#[test]
fn catalog_equal_names_keep_their_directory_order() {
    let site = Site::new();
    for slug in ["one", "two", "three", "four", "five", "six"] {
        site.write(&format!("plugins/{slug}/{slug}.php"), &header("Same"));
    }
    let w2 = world_with(site, false);
    // uasort() is stable, so equal names stay in readdir() order, which fs::read_dir() reads too.
    let expected: Vec<String> = fs::read_dir(w2.site.plugins())
        .unwrap()
        .map(|e| {
            let slug = e.unwrap().file_name().to_string_lossy().into_owned();
            format!("{slug}/{slug}.php")
        })
        .collect();
    assert_eq!(keys(&w2.catalog.get_plugins("").unwrap()), expected);
}

#[test]
fn catalog_kses_errors_display_their_message() {
    let failed = CatalogError::Kses(KsesError::Hook("pre_kses threw".to_owned()));
    assert_eq!(failed.to_string(), "a kses hook failed: pre_kses threw");
}

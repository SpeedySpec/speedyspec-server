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
use speedyspec_wp_object_cache_contracts::{ObjectCache, ObjectCacheError};
use speedyspec_wp_plugins::{Catalog, CatalogDeps, CatalogError, PluginPaths, strnatcasecmp};
use speedyspec_wp_plugins_contracts::testing::FakeEnvironment;
use speedyspec_wp_plugins_contracts::{Dirs, PluginCatalog, PluginFile};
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
}

impl FakeHooks {
    fn on(&self, hook: &str, filter: impl Fn(HookValue, &[HookValue]) -> HookValue + 'static) {
        self.filters
            .borrow_mut()
            .push((hook.to_owned(), Rc::new(filter)));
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

struct World {
    site: Site,
    env: Rc<FakeEnvironment>,
    cache: Rc<FakeCache>,
    hooks: Rc<FakeHooks>,
    diagnostics: Rc<FakeDiagnostics>,
    catalog: Catalog,
}

fn world_with(site: Site, multisite: bool) -> World {
    let env = Rc::new(FakeEnvironment {
        dirs: site.dirs(),
        multisite,
        ..FakeEnvironment::default()
    });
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
    });
    World {
        site,
        env,
        cache,
        hooks,
        diagnostics,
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
    assert_eq!(w.env.update_cache_clears.get(), 0);
    assert_eq!(*w.cache.deletes.borrow(), ["plugins/plugins"]);
    let third = w.catalog.get_plugins("").unwrap();
    assert!(keys(&third).contains(&"later.php".to_owned()));
}

#[test]
fn catalog_clean_cache_true_also_clears_the_update_cache() {
    let w = world();
    w.catalog.get_plugins("").unwrap();
    w.catalog.clean_cache(true).unwrap();
    assert_eq!(w.env.update_cache_clears.get(), 1);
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

#[test]
fn catalog_markup_and_translation_wait_for_their_ports() {
    let w = world();
    let failed = w
        .catalog
        .data(&w.site.plugins().join("hello.php"), true, true)
        .unwrap_err();
    assert!(matches!(failed, CatalogError::Unsupported(_)), "{failed:?}");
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

    let typed = w.catalog.must_use();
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
    assert_eq!(w.catalog.dropins().len(), 3);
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

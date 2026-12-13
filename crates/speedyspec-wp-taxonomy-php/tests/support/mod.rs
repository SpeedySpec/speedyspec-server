//! Boots PHP with the native areas the taxonomy registry runs beside (the Hook API, `wpdb`, the object cache and
//! the options API), over a MySQL database of the test's own, and prepares the release they run over: the options
//! area's preparation, then this crate's, in one copy, as the runtime runs them.
//!
//! Each test binary gets its own database (`<database>_<suffix>`, made when missing): compat/taxonomy-registry's
//! setup.php empties the tables it creates.

#![allow(dead_code)]

use std::cell::Cell;
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::rc::Rc;

use speedyspec_container::Container;
use speedyspec_container_php::ContainerArea;
use speedyspec_data::EngineConfig;
use speedyspec_data_mysql::MySqlEngineFactory;
use speedyspec_data_query::{EngineRegistry, parse_one};
use speedyspec_hooks_memory::MemoryHooks;
use speedyspec_php::{BootOptions, NativeArea, Php};
use speedyspec_php_ext::{Value, twins_area};
use speedyspec_wp_db::WpDbConfig;
use speedyspec_wp_db_php::WpDbArea;
use speedyspec_wp_hooks_memory::MemoryHookStore;
use speedyspec_wp_hooks_php::WpHooksArea;
use speedyspec_wp_object_cache_php::ObjectCacheArea;
use speedyspec_wp_options_php::OptionsArea;
use speedyspec_wp_taxonomy_php::TaxonomyArea;

/// `url` with its database replaced by `<database>_<suffix>`, which is made when missing.
fn own_database(url: &str, suffix: &str) -> String {
    let (base, name) = url.rsplit_once('/').expect("the URL names a database");
    let registry = EngineRegistry::new();
    registry.register_factory(Rc::new(MySqlEngineFactory));
    registry
        .configure(EngineConfig {
            name: "default".into(),
            url: url.to_owned(),
            options: BTreeMap::new(),
        })
        .expect("MySQL is reachable");
    let statement = parse_one(&format!("CREATE DATABASE IF NOT EXISTS {name}_{suffix}")).unwrap();
    registry
        .sql("default")
        .and_then(|sql| sql.execute(&statement))
        .expect("the test database is made");
    format!("{base}/{name}_{suffix}")
}

/// The MySQL URL of the test's own database, `None` (and a skip notice) without `SPEEDYSPEC_TEST_MYSQL_URL`.
pub fn mysql(suffix: &str) -> Option<String> {
    let Ok(url) = std::env::var("SPEEDYSPEC_TEST_MYSQL_URL") else {
        println!("skipped: needs MySQL: set SPEEDYSPEC_TEST_MYSQL_URL");
        return None;
    };
    let own = own_database(&url, suffix);
    // The compat setup files connect through this variable.
    // SAFETY: no other thread runs yet.
    unsafe { std::env::set_var("SPEEDYSPEC_TEST_MYSQL_URL", &own) };
    Some(own)
}

/// The pinned release, prepared in `<release>-query-port` for the native options and query classes.
pub fn prepared() -> PathBuf {
    let release = speedyspec_compat::wordpress_release(&speedyspec_compat::area_wordpress(
        "taxonomy-registry",
    ))
    .expect("the pinned release");
    let out = release.with_file_name("wordpress-taxonomy-port");
    speedyspec_wp_options_php::prepare_release(&release, &out).expect("option.php prepares");
    speedyspec_wp_taxonomy_php::prepare_release(&release, &out)
        .expect("the taxonomy registry prepares")
}

pub struct Booted {
    pub php: Php,
    pub container: Rc<Container>,
}

/// Boots PHP with the twins, the container, the Hook API, `wpdb`, the object cache, the options API and the query
/// area, over `url`.
pub fn boot(url: &str) -> Booted {
    let container = Rc::new(Container::new());
    let hooks = WpHooksArea::new(container.clone(), Rc::new(MemoryHookStore::new()));
    let registry = Rc::new(EngineRegistry::new());
    registry.register_factory(Rc::new(MySqlEngineFactory));
    registry
        .configure(EngineConfig {
            name: "default".into(),
            url: url.to_owned(),
            options: BTreeMap::new(),
        })
        .unwrap();
    let rest = url.trim_start_matches("mysql://");
    let (auth, host_db) = rest.split_once('@').expect("user@host");
    let (user, password) = auth.split_once(':').unwrap_or((auth, ""));
    let (host, name) = host_db.split_once('/').expect("host/database");
    let config = WpDbConfig {
        user: user.into(),
        password: password.into(),
        name: name.into(),
        host: host.into(),
        charset: Some("utf8mb4".into()),
        collate: Some(String::new()),
        table_prefix: "wp_".into(),
    };
    let wpdb = WpDbArea::new(container.clone(), hooks.api(), registry, config);
    let cache = ObjectCacheArea::new(container.clone(), None);
    let options = OptionsArea::new(container.clone(), hooks.api(), cache.api(), wpdb.api());
    let taxonomy = TaxonomyArea::new(container.clone(), hooks.api(), options.api());
    let base = ContainerArea::new("tests", container.clone());
    let areas: Vec<Rc<dyn NativeArea>> = vec![
        twins_area(),
        Rc::new(TaxonomyArea::ports(base)),
        Rc::new(hooks),
        Rc::new(wpdb),
        Rc::new(cache),
        Rc::new(options),
        Rc::new(taxonomy),
    ];
    let php = Php::boot(BootOptions {
        hooks: Rc::new(MemoryHooks::new()),
        preload: &[],
        areas,
        strip_native_under: Vec::new(),
    })
    .expect("PHP boots");
    Booted { php, container }
}

/// The release WordPress's own suites run over: the meta, options, posts and taxonomy areas' preparations in one
/// copy, as a worker runs them.
pub fn prepared_wordpress() -> PathBuf {
    let release = speedyspec_compat::wordpress_release(&speedyspec_compat::area_wordpress(
        "taxonomy-registry",
    ))
    .expect("the pinned release");
    let out = release.with_file_name("wordpress-taxonomy-tests-port");
    speedyspec_wp_meta_php::prepare_release(&release, &out).expect("meta.php prepares");
    speedyspec_wp_options_php::prepare_release(&release, &out).expect("option.php prepares");
    speedyspec_wp_posts_php::prepare_release(&release, &out).expect("post.php prepares");
    speedyspec_wp_taxonomy_php::prepare_release(&release, &out)
        .expect("the taxonomy registry prepares")
}

/// Boots PHP as a worker has it for WordPress's own suites: the Hook API with its testing class, `wpdb`, the object
/// cache, the meta, options, posts and taxonomy areas.
pub fn boot_wordpress(url: &str) -> Php {
    let container = Rc::new(Container::new());
    let hooks = WpHooksArea::new(container.clone(), Rc::new(MemoryHookStore::new())).with_testing();
    let registry = Rc::new(EngineRegistry::new());
    registry.register_factory(Rc::new(MySqlEngineFactory));
    registry
        .configure(EngineConfig {
            name: "default".into(),
            url: url.to_owned(),
            options: BTreeMap::new(),
        })
        .unwrap();
    let rest = url.trim_start_matches("mysql://");
    let (auth, host_db) = rest.split_once('@').expect("user@host");
    let (user, password) = auth.split_once(':').unwrap_or((auth, ""));
    let (host, name) = host_db.split_once('/').expect("host/database");
    let config = WpDbConfig {
        user: user.into(),
        password: password.into(),
        name: name.into(),
        host: host.into(),
        charset: Some("utf8mb4".into()),
        collate: Some(String::new()),
        table_prefix: "wp_".into(),
    };
    let wpdb = WpDbArea::new(container.clone(), hooks.api(), registry, config);
    let cache = ObjectCacheArea::new(container.clone(), None);
    let meta = speedyspec_wp_meta_php::MetaArea::new(
        container.clone(),
        hooks.api(),
        cache.api(),
        wpdb.api(),
    );
    let options = OptionsArea::new(container.clone(), hooks.api(), cache.api(), wpdb.api());
    let posts = speedyspec_wp_posts_php::PostsArea::new(
        container.clone(),
        hooks.api(),
        cache.api(),
        wpdb.api(),
        meta.api(),
        options.api(),
        Rc::new(speedyspec_wp_posts_php::PhpScheduling),
    );
    let taxonomy = TaxonomyArea::new(container.clone(), hooks.api(), options.api());
    let ports = TaxonomyArea::ports(speedyspec_wp_posts_php::PostsArea::ports(
        speedyspec_wp_meta_php::MetaArea::ports(ContainerArea::new("tests", container.clone())),
    ));
    let areas: Vec<Rc<dyn NativeArea>> = vec![
        twins_area(),
        Rc::new(ports),
        Rc::new(hooks),
        Rc::new(wpdb),
        Rc::new(cache),
        Rc::new(meta),
        Rc::new(posts),
        Rc::new(options),
        Rc::new(taxonomy),
    ];
    Php::boot(BootOptions {
        hooks: Rc::new(MemoryHooks::new()),
        preload: &[],
        areas,
        strip_native_under: Vec::new(),
    })
    .expect("PHP boots")
}

pub fn literal(text: &str) -> String {
    format!("'{}'", text.replace('\\', "\\\\").replace('\'', "\\'"))
}

/// The code that loads `compat/<area>/setup.php` over `root`, single site or multisite.
pub fn setup_code(area: &str, root: &std::path::Path, multisite: bool) -> String {
    format!(
        "define('SPEEDYSPEC_COMPAT_WP_ROOT', {}); define('SPEEDYSPEC_COMPAT_PORT', true); \
         define('SPEEDYSPEC_COMPAT_MULTISITE', {multisite}); require {};",
        literal(&format!("{}/", root.display())),
        literal(
            &speedyspec_compat::compat_dir()
                .join(area)
                .join("setup.php")
                .display()
                .to_string()
        )
    )
}

/// A runner of the scenarios through the native classes: those of `area`, single site while `multisite` holds
/// false.
pub fn runner(
    php: Php,
    root: PathBuf,
    area: Rc<Cell<&'static str>>,
    multisite: Rc<Cell<bool>>,
) -> speedyspec_compat::PhpRunner {
    speedyspec_compat::PhpRunner::new(php, move |php| {
        let code = setup_code(area.get(), &root, multisite.get());
        php.eval("speedyspec://compat/taxonomy-setup", &code)
            .map(|_| ())
            .map_err(|e| e.to_string())
    })
}

/// Reports one check; the test fails at the end when any did.
pub fn check(failures: &mut usize, name: &str, ok: bool, detail: impl std::fmt::Debug) {
    if ok {
        println!("ok: {name}");
    } else {
        eprintln!("FAIL: {name}: {detail:?}");
        *failures += 1;
    }
}

/// Runs `code` in a fresh request with `setup` loaded; passes when it returns `true`.
pub fn yes(php: &Php, setup: &str, failures: &mut usize, name: &str, code: &str) {
    php.restart_request().unwrap();
    if let Err(e) = php.eval("speedyspec://taxonomy/setup", setup) {
        check(failures, name, false, e);
        return;
    }
    let r = php.eval("speedyspec://taxonomy/case", code);
    check(failures, name, matches!(r, Ok(Value::Bool(true))), r);
}

/// Ends the test: exits non-zero when any check failed.
pub fn finish(failures: usize) {
    if failures > 0 {
        eprintln!("{failures} checks failed");
        std::process::exit(1);
    }
}

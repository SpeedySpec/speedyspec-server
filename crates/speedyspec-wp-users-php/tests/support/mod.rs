//! Boots PHP as a worker has it for the users area: the Hook API, `wpdb`, the object cache, and the meta, options,
//! posts, taxonomy, Secrets (memory storage, a fixed master key), users and password areas (the password area's
//! defaults bound, so `wp_check_password()` and the other password functions are native), over a MySQL database of
//! the test's own and the release their preparations make in one copy, as the runtime runs them.
//!
//! Each test binary gets its own database (`<database>_<suffix>`, made when missing): compat/users-capabilities'
//! setup.php drops and makes its tables on every request.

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
use speedyspec_secrets::{LocalKeyring, MemorySecretStorage, ResolvedKeys};
use speedyspec_secrets_contracts::{DataKey, Keyring, SecretStorage};
use speedyspec_secrets_php::{SECRET_STORAGE, SecretsArea};
use speedyspec_secrets_sodium::SodiumCipher;
use speedyspec_wp_db::WpDbConfig;
use speedyspec_wp_db_php::WpDbArea;
use speedyspec_wp_hooks_memory::MemoryHookStore;
use speedyspec_wp_hooks_php::WpHooksArea;
use speedyspec_wp_meta_php::MetaArea;
use speedyspec_wp_object_cache_php::ObjectCacheArea;
use speedyspec_wp_options_php::OptionsArea;
use speedyspec_wp_password_php::PasswordArea;
use speedyspec_wp_posts_php::PostsArea;
use speedyspec_wp_taxonomy_php::TaxonomyArea;
use speedyspec_wp_users_php::UsersArea;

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

/// The pinned release, prepared by the meta, options, posts, taxonomy and users areas in one copy.
pub fn prepared() -> PathBuf {
    let release = speedyspec_compat::wordpress_release(&speedyspec_compat::area_wordpress(
        "users-capabilities",
    ))
    .expect("the pinned release");
    let out = release.with_file_name("wordpress-users-port");
    speedyspec_wp_meta_php::prepare_release(&release, &out).expect("meta.php prepares");
    speedyspec_wp_options_php::prepare_release(&release, &out).expect("option.php prepares");
    speedyspec_wp_posts_php::prepare_release(&release, &out).expect("post.php prepares");
    speedyspec_wp_taxonomy_php::prepare_release(&release, &out)
        .expect("the taxonomy registry prepares");
    speedyspec_wp_users_php::prepare_release(&release, &out).expect("capabilities.php prepares")
}

pub struct Booted {
    pub php: Php,
    pub container: Rc<Container>,
    /// The users area's log lines, `(event, detail)`, as the worker's `with_log` callback gets them.
    pub log: Log,
}

/// The users area's log lines, in order.
pub type Log = Rc<std::cell::RefCell<Vec<(String, String)>>>;

/// How many lines of `log` have `event`.
pub fn logged(log: &Log, event: &str) -> usize {
    log.borrow().iter().filter(|(e, _)| e == event).count()
}

/// The master key the Secrets area seals with in every test: fixed, so a run is repeatable.
pub const MASTER_KEY: [u8; 32] = [0xa1; 32];

/// Binds a fresh, empty memory storage at the Secrets area's storage port: what a fresh install's empty tables are to
/// WordPress's key options. Each compat scenario starts with it.
pub fn fresh_secrets(container: &Container) {
    let storage: Rc<dyn SecretStorage> = Rc::new(MemorySecretStorage::new());
    container.bind_port::<dyn SecretStorage>(SECRET_STORAGE, move |_, _| Ok(storage.clone()));
}

/// The Secrets area over a memory storage and a local keyring holding [`MASTER_KEY`], as a worker binds it.
fn secrets(container: &Rc<Container>, hooks: &WpHooksArea) -> SecretsArea {
    let cipher = Rc::new(SodiumCipher::new());
    let keys = ResolvedKeys {
        current: DataKey::from_slice(&MASTER_KEY).expect("32 bytes"),
        previous: None,
        generated: None,
    };
    let keyring: Rc<dyn Keyring> = Rc::new(LocalKeyring::new(keys, cipher.clone(), cipher.clone()));
    let area = SecretsArea::new(hooks.api(), container.clone(), cipher);
    area.bind_defaults(Rc::new(MemorySecretStorage::new()), keyring);
    area
}

/// Boots PHP with the twins, the container, the Hook API (with its testing class when `testing`), `wpdb`, the object
/// cache, and the meta, options, posts, taxonomy and users areas, over `url`.
pub fn boot_with(url: &str, testing: bool) -> Booted {
    boot_areas(url, testing, false)
}

/// The pinned release, prepared as [`prepared`] and by the query area last (its preparation must run after posts'),
/// in its own copy, for [`boot_with_query`].
pub fn prepared_with_query() -> PathBuf {
    let release = speedyspec_compat::wordpress_release(&speedyspec_compat::area_wordpress(
        "users-capabilities",
    ))
    .expect("the pinned release");
    let out = release.with_file_name("wordpress-users-query-port");
    speedyspec_wp_meta_php::prepare_release(&release, &out).expect("meta.php prepares");
    speedyspec_wp_options_php::prepare_release(&release, &out).expect("option.php prepares");
    speedyspec_wp_posts_php::prepare_release(&release, &out).expect("post.php prepares");
    speedyspec_wp_taxonomy_php::prepare_release(&release, &out)
        .expect("the taxonomy registry prepares");
    speedyspec_wp_users_php::prepare_release(&release, &out).expect("capabilities.php prepares");
    let root = speedyspec_wp_query_php::prepare_release(&release, &out)
        .expect("the query classes prepare");
    speedyspec_wp_query_php::check_prepared_release(&root).expect("the copy is prepared in order");
    root
}

/// As [`boot`], with the query area too, in the runtime's order (posts, query, options, taxonomy, users), and the
/// posts area's `WP_Query` port bound to the query area's, as the runtime binds it. Run it over
/// [`prepared_with_query`].
pub fn boot_with_query(url: &str) -> Booted {
    boot_areas(url, false, true)
}

fn boot_areas(url: &str, testing: bool, with_query: bool) -> Booted {
    let container = Rc::new(Container::new());
    let hooks = WpHooksArea::new(container.clone(), Rc::new(MemoryHookStore::new()));
    let hooks = if testing { hooks.with_testing() } else { hooks };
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
    let meta = MetaArea::new(container.clone(), hooks.api(), cache.api(), wpdb.api());
    let options = OptionsArea::new(container.clone(), hooks.api(), cache.api(), wpdb.api());
    let posts = PostsArea::new(
        container.clone(),
        hooks.api(),
        cache.api(),
        wpdb.api(),
        meta.api(),
        options.api(),
        Rc::new(speedyspec_wp_posts_php::PhpScheduling),
    );
    let query = with_query.then(|| {
        let query = speedyspec_wp_query_php::QueryArea::new(
            container.clone(),
            hooks.api(),
            wpdb.api(),
            options.api(),
        );
        let post_query = query.post_query();
        container.bind_port::<dyn speedyspec_wp_posts_contracts::PostQuery>(
            speedyspec_wp_posts_php::POST_QUERY,
            move |_, _| Ok(post_query.clone()),
        );
        query
    });
    let taxonomy = TaxonomyArea::new(container.clone(), hooks.api(), options.api());
    let secrets = secrets(&container, &hooks);
    let log: Log = Rc::default();
    let kept = log.clone();
    let users = UsersArea::new(
        container.clone(),
        hooks.api(),
        options.api(),
        options.network_api(),
        cache.api(),
        wpdb.api(),
        meta.api(),
    )
    .with_log(move |event, detail| {
        eprintln!("speedyspec_wordpress: {event}: {detail}");
        kept.borrow_mut()
            .push((event.to_owned(), detail.to_owned()));
    });
    let base = PostsArea::ports(MetaArea::ports(ContainerArea::new(
        "tests",
        container.clone(),
    )));
    let base = if with_query {
        speedyspec_wp_query_php::QueryArea::ports(base)
    } else {
        base
    };
    // The password area, as the worker binds it: its defaults, its ports, and its request start after the users area's.
    let sodium = speedyspec_wp_crypto_sodium::Sodium::init().expect("libsodium initializes");
    let passwords = PasswordArea::new(hooks.api(), container.clone(), Rc::new(sodium));
    passwords.bind_defaults();
    let ports = PasswordArea::ports(SecretsArea::ports(UsersArea::ports(TaxonomyArea::ports(
        base,
    ))));
    let mut areas: Vec<Rc<dyn NativeArea>> = vec![
        twins_area(),
        Rc::new(ports),
        Rc::new(hooks),
        Rc::new(wpdb),
        Rc::new(cache),
        Rc::new(meta),
        Rc::new(posts),
    ];
    if let Some(query) = query {
        areas.push(Rc::new(query));
    }
    areas.extend([
        Rc::new(options) as Rc<dyn NativeArea>,
        Rc::new(taxonomy),
        Rc::new(secrets),
        Rc::new(Preamble),
        Rc::new(users),
        Rc::new(Postamble),
        Rc::new(passwords),
    ]);
    let php = Php::boot(BootOptions {
        hooks: Rc::new(MemoryHooks::new()),
        preload: &[],
        areas,
        strip_native_under: Vec::new(),
    })
    .expect("PHP boots");
    Booted {
        php,
        container,
        log,
    }
}

thread_local! {
    /// The code [`Preamble`] evaluates at the start of every request: empty for none.
    static PREAMBLE: std::cell::RefCell<String> = const { std::cell::RefCell::new(String::new()) };
}

/// Sets the code evaluated at the start of every later request, just before the users area installs its files (empty
/// for none): a test declares there what makes one of those files fail to install.
pub fn preamble(code: &str) {
    PREAMBLE.with(|p| *p.borrow_mut() = code.to_owned());
}

/// The area that evaluates [`preamble`]'s code, booted just before the users area.
struct Preamble;

impl NativeArea for Preamble {
    fn request_start(&self) {
        let code = PREAMBLE.with(|p| p.borrow().clone());
        if !code.is_empty()
            && let Err(e) = speedyspec_php::eval("speedyspec://tests/preamble", &code)
        {
            eprintln!("the test's preamble failed: {e}");
        }
    }
}

thread_local! {
    /// The code [`Postamble`] evaluates at the start of every request: empty for none.
    static POSTAMBLE: std::cell::RefCell<String> = const { std::cell::RefCell::new(String::new()) };
}

/// Sets the code evaluated at the start of every later request, just after the users area's request start (empty for
/// none), as an area the worker starts after the users area does (the admin area's `determine_current_user` bearer).
pub fn postamble(code: &str) {
    POSTAMBLE.with(|p| *p.borrow_mut() = code.to_owned());
}

/// The area that evaluates [`postamble`]'s code, booted just after the users area.
struct Postamble;

impl NativeArea for Postamble {
    fn request_start(&self) {
        let code = POSTAMBLE.with(|p| p.borrow().clone());
        if !code.is_empty()
            && let Err(e) = speedyspec_php::eval("speedyspec://tests/postamble", &code)
        {
            eprintln!("the test's postamble failed: {e}");
        }
    }
}

/// [`boot_with`], without the Hook API's testing class.
pub fn boot(url: &str) -> Booted {
    boot_with(url, false)
}

pub fn literal(text: &str) -> String {
    format!("'{}'", text.replace('\\', "\\\\").replace('\'', "\\'"))
}

/// The code that loads `compat/users-capabilities/setup.php` over `root`, single site or multisite.
pub fn setup_code(root: &std::path::Path, multisite: bool) -> String {
    area_setup_code("users-capabilities", root, multisite)
}

/// The code that loads `compat/<area>/setup.php` over `root`, single site or multisite.
pub fn area_setup_code(area: &str, root: &std::path::Path, multisite: bool) -> String {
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

/// What a case needs beside the setup: the driver's static class the setup sets (the cases run without the driver),
/// then the setup and its fixture.
pub fn fixture_code(root: &std::path::Path, multisite: bool) -> String {
    area_fixture_code("users-capabilities", root, multisite)
}

/// [`fixture_code`] for `compat/<area>`: `users-read`'s fixture has the users the user read tests name
/// (`$GLOBALS['speedyspec_compat_users_ids']['user:ed']` and the rest). Between the setup (the bootstrap) and the
/// fixture, `muplugins_loaded`, as wp-settings.php fires it before anything can reach the current user: the users area
/// defines the cookie constants there, so the fixture's and a case's `determine_current_user` find them, as in a
/// worker.
pub fn area_fixture_code(area: &str, root: &std::path::Path, multisite: bool) -> String {
    format!(
        "if (!class_exists('SpeedySpecCompat')) {{ final class SpeedySpecCompat {{ public static $report_globals = true; \
         public static $exact_bytes = false; public static array $labels = array(); }} }} {} \
         do_action('muplugins_loaded'); speedyspec_compat_area_setup();",
        area_setup_code(area, root, multisite)
    )
}

/// A runner of the scenarios through the native classes, single site while `multisite` holds false, with the setup
/// of the area `area` names (`users-capabilities` or `users-read`), then the bootstrap's `muplugins_loaded`.
pub fn runner(
    php: Php,
    root: PathBuf,
    multisite: Rc<Cell<bool>>,
    area: Rc<Cell<&'static str>>,
) -> speedyspec_compat::PhpRunner {
    speedyspec_compat::PhpRunner::new(php, move |php| {
        // The bootstrap's `muplugins_loaded`, where the users area defines the cookie constants (as wp-settings.php
        // L579-L586), for every area but users-auth, whose first step runs RC2's constant functions itself.
        let bootstrap = if area.get() == "users-auth" {
            ""
        } else {
            " do_action('muplugins_loaded');"
        };
        let code = format!(
            "{}{bootstrap}",
            area_setup_code(area.get(), &root, multisite.get())
        );
        php.eval("speedyspec://compat/users-setup", &code)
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
    if let Err(e) = php.eval("speedyspec://users/setup", setup) {
        check(failures, name, false, e);
        return;
    }
    let r = php.eval("speedyspec://users/case", code);
    check(failures, name, matches!(r, Ok(Value::Bool(true))), r);
}

/// Ends the test: exits non-zero when any check failed.
pub fn finish(failures: usize) {
    if failures > 0 {
        eprintln!("{failures} checks failed");
        std::process::exit(1);
    }
}

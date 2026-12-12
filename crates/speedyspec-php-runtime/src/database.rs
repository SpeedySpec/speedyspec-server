//! The database the worker's native WordPress areas use, read from the worker's environment.

use std::rc::Rc;

use speedyspec_admin_members::{READ_ONLY_SESSION, ReadOnlySession};
use speedyspec_container::Container;
use speedyspec_data_mysql::{SESSION_INIT_FAILED, SessionAccess};
use speedyspec_data_query::{EngineRegistry, Query};
use speedyspec_front_wire::DB_READ_ONLY_ENV;
use speedyspec_php::NativeArea;
use speedyspec_wp_cron_php::CronArea;
use speedyspec_wp_db::WpDbConfig;
use speedyspec_wp_db_php::WpDbArea;
use speedyspec_wp_hooks::WpHookApi;
use speedyspec_wp_meta_php::MetaArea;
use speedyspec_wp_object_cache_php::ObjectCacheArea;
use speedyspec_wp_options_php::OptionsArea;
use speedyspec_wp_plugins_php::PluginsArea;
use speedyspec_wp_posts_contracts::{POST_WRITES, POSTS, PostQuery, PostWrites, Posts};
use speedyspec_wp_posts_php::{POST_QUERY, PostsArea};
use speedyspec_wp_query_php::QueryArea;
use speedyspec_wp_taxonomy_php::TaxonomyArea;
use speedyspec_wp_users_php::UsersArea;

use crate::scheduling::CronScheduling;

/// What a worker with a database keeps for its life: the engines, reset at each request end, and the options APIs
/// other areas build on (the Secrets API's options storage).
pub struct WorkerDatabase {
    pub registry: Rc<EngineRegistry>,
    /// The native wpdb: the hub's members tables, the settings screens' option rows (`SqlOptionRows`), and Rust callers
    /// outside a request (the schema migrations).
    pub wpdb: Rc<speedyspec_wp_db::NativeWpdb>,
    pub options: Rc<speedyspec_wp_options::OptionsApi>,
    /// The metadata API, for the admin shell's user meta.
    pub meta: Rc<dyn speedyspec_wp_meta_contracts::Metadata>,
    /// The post read and write APIs, for the privacy routes' `get_post()` and `wp_delete_post()`.
    pub posts: Rc<dyn speedyspec_wp_posts_contracts::Posts>,
    pub post_writes: Rc<dyn speedyspec_wp_posts_contracts::PostWrites>,
    pub network_options: Rc<speedyspec_wp_options::NetworkOptionsApi>,
    pub sitemeta: Rc<dyn speedyspec_wp_options::SitemetaRepository>,
}

/// Why a worker with database credentials cannot boot.
#[derive(Debug)]
pub enum BootFailure {
    /// The configuration was refused (logged as `php_worker_boot_failed`).
    Config(String),
    /// The `default` engine does not answer (logged as `php_worker_database_unreachable`).
    Unreachable(String),
    /// The `default` engine answers, but its session could not be prepared: an init statement failed, or a read-only
    /// session did not read back read-only (logged as `php_worker_database_session_refused`; the message says which).
    SessionRefused(String),
}

impl BootFailure {
    /// The `default` engine's check failed with `message`: a session the store refused to prepare
    /// ([`SESSION_INIT_FAILED`]), or an engine that does not answer.
    pub fn unreachable(message: String) -> BootFailure {
        if message.contains(SESSION_INIT_FAILED) {
            BootFailure::SessionRefused(message)
        } else {
            BootFailure::Unreachable(message)
        }
    }

    /// The log event and the message.
    pub fn event(&self) -> (&'static str, &str) {
        match self {
            BootFailure::Config(message) => ("php_worker_boot_failed", message),
            BootFailure::Unreachable(message) => ("php_worker_database_unreachable", message),
            BootFailure::SessionRefused(message) => {
                ("php_worker_database_session_refused", message)
            }
        }
    }
}

/// The member's database session, locked read-only for one request (Adapter: the members crate's
/// [`ReadOnlySession`] over the MySQL engines' [`SessionAccess`]).
struct MemberSession(SessionAccess);

impl ReadOnlySession for MemberSession {
    fn lock(&self) -> Result<(), &'static str> {
        self.0
            .read_only()
            .map_err(|_| "the database session could not be made read-only")
    }
}

/// Whether the `default` engine answers a trivial query now (`/readyz`).
pub struct EngineHealth(pub Rc<EngineRegistry>);

impl speedyspec_admin_shell::DatabaseHealth for EngineHealth {
    fn answers(&self) -> bool {
        check(&self.0).is_ok()
    }
}

/// A trivial query on the `default` engine, before any area uses it.
fn check(registry: &EngineRegistry) -> Result<(), String> {
    let store = registry.sql("default").map_err(|e| e.to_string())?;
    let statement = Query::parse("SELECT 1")
        .and_then(|q| q.build())
        .map_err(|e| e.to_string())?;
    store
        .query(&statement)
        .map(|_| ())
        .map_err(|e| e.to_string())
}

/// The `default` engine from `config`, and the areas that use it, in the order they must be registered:
/// `WpDbArea`, `ObjectCacheArea`, `MetaArea`, `PostsArea`, `QueryArea`, `OptionsArea`, `CronArea`, `RewriteArea`, `TaxonomyArea`
/// (its request start registers the built-in taxonomies, calling the others' functions), `PluginsArea` (its request
/// start installs `$wp_plugin_paths`), `UsersArea` (after
/// `TaxonomyArea`; it reads users through the object cache, wpdb and the metadata API, binds its adapters at the posts,
/// query and identity users keys, its request start adds the `user_has_cap` defaults and the users `last_changed`
/// actions, and its natives call the others' functions). The engine must answer
/// before `WpDbArea` is built. The object cache has no persistent level yet (request lifetime, as WordPress's default).
/// `log` is the worker's JSON log, `(event, message)`: the users area writes `users_keys_unavailable`,
/// `users_nonce_failed` and `users_keys_install_failed` there, never with key material.
///
/// A `read_only` database ([`database_read_only`]) opens its MySQL session read-only (the engine's `read_only`
/// option), on every connect, reconnect and reset. Either way, the members crate's [`ReadOnlySession`] is bound over
/// the engines: a member locks the session read-only for a request whose grant may only read, until the request's
/// end resets it.
pub fn boot_database(
    config: WpDbConfig,
    read_only: bool,
    container: &Rc<Container>,
    hook_api: &Rc<WpHookApi>,
    wake: Rc<crate::wake::NextWake>,
    log: impl Fn(&str, &str) + 'static,
) -> Result<(WorkerDatabase, Vec<Rc<dyn NativeArea>>), BootFailure> {
    let registry = Rc::new(EngineRegistry::new());
    let access = SessionAccess::new();
    registry.register_factory(access.factory());
    let session: Rc<dyn ReadOnlySession> = Rc::new(MemberSession(access));
    container
        .singleton_port::<dyn ReadOnlySession>(READ_ONLY_SESSION, move |_, _| Ok(session.clone()));
    let mut engine = config
        .engine_config("default")
        .map_err(|e| BootFailure::Config(e.to_string()))?;
    if read_only {
        engine
            .options
            .insert(READ_ONLY_OPTION.to_string(), "true".to_string());
    }
    registry
        .configure(engine)
        .map_err(|e| BootFailure::Config(e.to_string()))?;
    check(&registry).map_err(BootFailure::unreachable)?;
    let wpdb = WpDbArea::new(
        container.clone(),
        hook_api.clone(),
        registry.clone(),
        config,
    );
    let cache = ObjectCacheArea::new(container.clone(), None);
    // The meta area takes the contracts only: the Hook API, the object cache and wpdb as `Rc<dyn …>`.
    let meta = MetaArea::new(container.clone(), hook_api.clone(), cache.api(), wpdb.api());
    let options = OptionsArea::new(container.clone(), hook_api.clone(), cache.api(), wpdb.api());
    let cron = CronArea::new(hook_api.clone(), options.api()).with_wake(wake);
    // The post registries read PHP's globals live; post reading and writing take the contracts only, the metadata API
    // and the options API among them, and the writers' cron port is the Rust scheduling core.
    let posts = PostsArea::new(
        container.clone(),
        hook_api.clone(),
        cache.api(),
        wpdb.api(),
        meta.api(),
        options.api(),
        Rc::new(CronScheduling::new(cron.api())),
    );
    // `WP_Query`, query.php's functions, post.php's `get_posts()` family, the meta and date query classes and
    // `get_meta_sql()`, over the Hook API, wpdb and the options API.
    let query = QueryArea::new(
        container.clone(),
        hook_api.clone(),
        wpdb.api(),
        options.api(),
    );
    // The Composition Root (decision 1): neither php crate depends on the other, so the posts area's `WP_Query` port
    // is bound here, once both areas are built, to the query area's one native instance (the one it binds at
    // `STICKY_POSTS` too).
    let post_query = query.post_query();
    let (post_reads, post_writes) = (posts.api(), posts.writes());
    container.bind_port::<dyn PostQuery>(POST_QUERY, move |_, _| Ok(post_query.clone()));
    // The settings screens' post writes (the Reading screen's front page and posts page), from the posts area's one
    // write surface; bound here because the posts area lives only in this composition.
    // The privacy routes read and delete posts through the same surfaces (`post_reads`, `post_writes`).
    let bound_writes: Rc<dyn PostWrites> = post_writes.clone();
    container.bind_port::<dyn PostWrites>(POST_WRITES, move |_, _| Ok(bound_writes.clone()));
    // The admin's content routes read posts through the posts area's own native instance (`post_reads`).
    let bound_reads: Rc<dyn Posts> = post_reads.clone();
    container.bind_port::<dyn Posts>(POSTS, move |_, _| Ok(bound_reads.clone()));
    // The taxonomy registry, over the Hook API and the options API; its ports resolve from the container.
    let taxonomy = TaxonomyArea::new(container.clone(), hook_api.clone(), options.api());
    // get_file_data(), plugin_basename() and the plugin hooks, over the Hook API, the options and network options
    // APIs and the object cache; `$wp_plugin_paths` is installed when each request starts.
    let plugins = PluginsArea::new(
        container.clone(),
        hook_api.clone(),
        options.api(),
        options.network_api(),
        cache.api(),
    );
    // Roles, capability mapping, `WP_User` and the user read functions, over the Hook API, the options and network
    // options APIs, the object cache, wpdb and the metadata API; their ports resolve from the container.
    let users = UsersArea::new(
        container.clone(),
        hook_api.clone(),
        options.api(),
        options.network_api(),
        cache.api(),
        wpdb.api(),
        meta.api(),
    )
    .with_log(log);
    // The rewrite API reads its options through the options contracts.
    let rewrite = crate::ports::rewrite_area(container, hook_api, Some(options.api()));
    let database = WorkerDatabase {
        registry,
        wpdb: wpdb.api(),
        options: options.api(),
        meta: meta.api(),
        posts: post_reads,
        post_writes,
        network_options: options.network_api(),
        sitemeta: options.sitemeta(),
    };
    let areas: Vec<Rc<dyn NativeArea>> = vec![
        Rc::new(wpdb),
        Rc::new(cache),
        Rc::new(meta),
        Rc::new(posts),
        Rc::new(query),
        Rc::new(options),
        Rc::new(cron),
        Rc::new(rewrite),
        Rc::new(taxonomy),
        Rc::new(plugins),
        Rc::new(users),
    ];
    Ok((database, areas))
}

/// The MySQL engine's option that opens its session read-only.
const READ_ONLY_OPTION: &str = "read_only";

/// Whether a worker with `env` opens its database session read-only: the front's [`DB_READ_ONLY_ENV`] is set (to
/// anything but empty or `0`), or the worker is a connected installation's whose connection is not read-write (its
/// `SPEEDYSPEC_MEMBER_ACCESS`, read as the member's routes read it). Either way the session refuses writes (R3).
pub fn database_read_only(env: &[(String, String)]) -> bool {
    let flag = env
        .iter()
        .rev()
        .find(|(key, _)| key == DB_READ_ONLY_ENV)
        .is_some_and(|(_, value)| !value.is_empty() && value != "0");
    flag || (speedyspec_admin_rest::is_member(env)
        && speedyspec_admin_php::connection_read_only(env))
}

/// The worker's database, from `DB_NAME`, `DB_USER`, `DB_PASSWORD`, `DB_HOST`, `DB_CHARSET`, `DB_COLLATE` and
/// `TABLE_PREFIX` (WordPress's `wp-config.php` names). The areas are fixed when PHP boots, so the configuration must
/// exist before any PHP runs; the server already passes each app's credentials through the worker's environment.
/// `None` when `DB_NAME` is unset or empty: the worker then serves without the database areas.
pub fn database_config(env: impl Fn(&str) -> Option<String>) -> Result<Option<WpDbConfig>, String> {
    let name = env("DB_NAME").unwrap_or_default();
    if name.is_empty() {
        return Ok(None);
    }
    let optional = |key: &str| env(key).filter(|value| !value.is_empty());
    let table_prefix = env("TABLE_PREFIX").unwrap_or_else(|| "wp_".to_string());
    // wp-settings.php refuses any other character in $table_prefix.
    if !table_prefix
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || c == '_')
    {
        return Err(format!(
            "TABLE_PREFIX may contain only letters, digits and underscores: {table_prefix}"
        ));
    }
    Ok(Some(WpDbConfig {
        user: env("DB_USER").unwrap_or_default(),
        password: env("DB_PASSWORD").unwrap_or_default(),
        name,
        host: env("DB_HOST").unwrap_or_else(|| "localhost".to_string()),
        charset: optional("DB_CHARSET"),
        collate: optional("DB_COLLATE"),
        table_prefix,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    fn env(pairs: &[(&str, &str)]) -> impl Fn(&str) -> Option<String> {
        let map: HashMap<String, String> = pairs
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect();
        move |key| map.get(key).cloned()
    }

    #[test]
    fn no_db_name_means_no_database() {
        assert_eq!(database_config(env(&[])), Ok(None));
        assert_eq!(database_config(env(&[("DB_NAME", "")])), Ok(None));
    }

    #[test]
    fn defaults_match_wordpress() {
        let config = database_config(env(&[("DB_NAME", "wp")])).unwrap().unwrap();
        assert_eq!(
            config,
            WpDbConfig {
                user: String::new(),
                password: String::new(),
                name: "wp".into(),
                host: "localhost".into(),
                charset: None,
                collate: None,
                table_prefix: "wp_".into(),
            }
        );
    }

    #[test]
    fn host_passes_through_unparsed() {
        let config = database_config(env(&[
            ("DB_NAME", "wp"),
            ("DB_HOST", "localhost:/tmp/mysql.sock"),
            ("DB_CHARSET", "utf8mb4"),
            ("DB_COLLATE", ""),
        ]))
        .unwrap()
        .unwrap();
        assert_eq!(config.host, "localhost:/tmp/mysql.sock");
        assert_eq!(config.charset.as_deref(), Some("utf8mb4"));
        assert_eq!(config.collate, None);
    }

    fn pairs(pairs: &[(&str, &str)]) -> Vec<(String, String)> {
        pairs
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect()
    }

    #[test]
    fn a_session_whose_init_failed_says_so_at_boot() {
        let failure = BootFailure::unreachable(format!(
            "engine default: {}: the read-only access mode was refused: x",
            speedyspec_data_mysql::SESSION_INIT_FAILED
        ));
        let (event, message) = failure.event();
        assert_eq!(event, "php_worker_database_session_refused");
        assert!(message.contains("read-only access mode"), "{message}");
        let (event, _) = BootFailure::unreachable("connection refused".into()).event();
        assert_eq!(event, "php_worker_database_unreachable");
    }

    #[test]
    fn a_read_only_connection_opens_a_read_only_session() {
        // The front's flag, whatever the role.
        assert!(database_read_only(&pairs(&[(
            "SPEEDYSPEC_DB_READ_ONLY",
            "1"
        )])));
        // A member worker whose connection is not read-write, even without the flag.
        for access in [None, Some("read-only"), Some("READ-WRITE")] {
            let mut env = pairs(&[("SPEEDYSPEC_APP_ROLE", "admin-api-member")]);
            if let Some(access) = access {
                env.extend(pairs(&[("SPEEDYSPEC_MEMBER_ACCESS", access)]));
            }
            assert!(database_read_only(&env), "{access:?}");
        }
    }

    #[test]
    fn a_read_write_connection_opens_a_read_write_session() {
        assert!(!database_read_only(&pairs(&[])));
        for flag in ["", "0"] {
            assert!(!database_read_only(&pairs(&[(
                "SPEEDYSPEC_DB_READ_ONLY",
                flag
            )])));
        }
        assert!(!database_read_only(&pairs(&[
            ("SPEEDYSPEC_APP_ROLE", "admin-api-member"),
            ("SPEEDYSPEC_MEMBER_ACCESS", "read-write"),
        ])));
        // The hub's own workers never read a member's access.
        assert!(!database_read_only(&pairs(&[
            ("SPEEDYSPEC_APP_ROLE", "admin-api"),
            ("SPEEDYSPEC_MEMBER_ACCESS", "read-only"),
        ])));
    }

    #[test]
    fn bad_prefix_is_refused() {
        let err = database_config(env(&[("DB_NAME", "wp"), ("TABLE_PREFIX", "wp-")])).unwrap_err();
        assert!(err.contains("wp-"), "{err}");
    }
}

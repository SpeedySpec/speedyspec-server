//! `speedyspec-php-runtime worker`: boots PHP once, then serves FastCGI requests on its socket, one at a time.

use std::os::unix::net::{UnixListener, UnixStream};
use std::path::PathBuf;
use std::rc::Rc;

use speedyspec_admin_members_contracts::NetworkFacts;
use speedyspec_container::Container;
use speedyspec_container_php::ContainerArea;
use speedyspec_fastcgi::Responder;
use speedyspec_front_wire::MEMBER_NETWORK_ENV;
use speedyspec_hooks::Value;
use speedyspec_php::{BootOptions, NativeArea, Php, WebRequest};
use speedyspec_runtime_contract::{WorkerReport, WorkerSpec};
use speedyspec_secrets_php::SecretsArea;
use speedyspec_wp_crypto_php::CryptoArea;
use speedyspec_wp_crypto_sodium::Sodium;
use speedyspec_wp_hooks::{HookStore, WpHookApi};
use speedyspec_wp_hooks_memory::MemoryHookStore;
use speedyspec_wp_hooks_php::{HOOK_STORE, PhpHookStore, WpHooksArea};
use speedyspec_wp_media_php::MediaArea;
use speedyspec_wp_meta_php::MetaArea;
use speedyspec_wp_password_php::PasswordArea;
use speedyspec_wp_plugins_php::PluginsArea;
use speedyspec_wp_posts_php::PostsArea;
use speedyspec_wp_query_php::QueryArea;
use speedyspec_wp_taxonomy_php::TaxonomyArea;
use speedyspec_wp_text_diff_php::TextDiffArea;
use speedyspec_wp_users_php::UsersArea;

/// WordPress's password functions, with WordPress's rules bound in `container` under their pluggable ports.
fn password_area(hooks: Rc<WpHookApi>, container: &Rc<Container>, sodium: Sodium) -> PasswordArea {
    let area = PasswordArea::new(hooks, container.clone(), Rc::new(sodium));
    area.bind_defaults();
    area
}

/// `wp_text_diff()`, with WordPress's implementation bound in `container` under its pluggable port.
/// A reader that always fails, bound when the worker can't find its own binary to start probe children.
struct MediaUnavailable(String);

impl speedyspec_wp_media_contracts::MediaReader for MediaUnavailable {
    fn read(
        &self,
        _: speedyspec_wp_media_contracts::MediaSource,
        _: &speedyspec_wp_media_contracts::ProbeLimits,
    ) -> Result<speedyspec_wp_media_contracts::MediaInfo, speedyspec_wp_media_contracts::ReadError>
    {
        Err(speedyspec_wp_media_contracts::ReadError::Crashed(
            self.0.clone(),
        ))
    }
}

/// The shared media result cache: files under `<site_dir>/cache/speedyspec-media` when the app has a site
/// directory, memory otherwise (or when the directory can't be used).
fn media_store(spec: &WorkerSpec) -> Rc<dyn speedyspec_cache::CachingStore> {
    if let Some(site) = &spec.site_dir {
        use speedyspec_data::DirectStore as _;
        let store = speedyspec_data_file::FileStore::new("files", site.join("cache"));
        match store.connect().map_err(|e| e.to_string()).and_then(|()| {
            speedyspec_cache_file::FileCache::new(&store, "speedyspec-media")
                .map_err(|e| e.to_string())
        }) {
            Ok(cache) => return Rc::new(cache),
            Err(err) => log("php_worker_media_cache_unavailable", spec, &err),
        }
    }
    Rc::new(speedyspec_cache_memory::MemoryCache::new())
}

/// WordPress's media functions over the isolated, cached reader: each uncached read runs in a `media-probe` child
/// of this binary.
fn media_area(hooks: Rc<WpHookApi>, container: &Rc<Container>, spec: &WorkerSpec) -> MediaArea {
    use speedyspec_wp_media_isolate::{CachedReader, IsolatedReader, ProbeCommand};
    let limits = speedyspec_wp_media_contracts::ProbeLimits::default();
    let area = MediaArea::new(hooks, container.clone(), limits);
    let reader: Rc<dyn speedyspec_wp_media_contracts::MediaReader> = match std::env::current_exe() {
        Ok(program) => {
            let isolated = IsolatedReader::new(ProbeCommand {
                program,
                args: vec!["media-probe".into()],
            });
            let root = spec
                .site_dir
                .clone()
                .unwrap_or_else(|| spec.release_dir.clone());
            Rc::new(CachedReader::new(
                isolated,
                media_store(spec),
                root,
                std::time::Duration::from_secs(30 * 86_400),
                std::num::NonZeroUsize::new(256).expect("non-zero"),
            ))
        }
        Err(err) => {
            log("php_worker_media_unavailable", spec, &err.to_string());
            Rc::new(MediaUnavailable(format!(
                "the runtime binary can't be found: {err}"
            )))
        }
    };
    area.bind_defaults(reader);
    area
}

fn text_diff_area(hooks: Rc<WpHookApi>, container: &Rc<Container>) -> TextDiffArea {
    let area = TextDiffArea::new(hooks, container.clone());
    area.bind_defaults();
    area
}

/// A PHP string literal.
fn quote(value: &str) -> String {
    format!("'{}'", value.replace('\\', "\\\\").replace('\'', "\\'"))
}

/// PHP run at the start of every request, before the script: `WP_CONTENT_DIR` is the site directory's
/// `wp-content`. `WP_CONTENT_URL` is left to WordPress, which derives it from `siteurl` (building it from the request's
/// Host would let any client choose it). A connected network's member worker (`network`) defines what its
/// `wp-config.php` would: `MULTISITE`, `SUBDOMAIN_INSTALL`, `DOMAIN_CURRENT_SITE`, `PATH_CURRENT_SITE`,
/// `SITE_ID_CURRENT_SITE` and `BLOG_ID_CURRENT_SITE`. The release's INI settings are applied at boot ([`run_worker`]).
fn preload(site_dir: Option<&std::path::Path>, network: Option<&NetworkFacts>) -> String {
    let mut code = String::from("<?php\n");
    let mut define = |name: &str, value: String| {
        code.push_str(&format!(
            "if (!defined('{name}')) {{ define('{name}', {value}); }}\n"
        ));
    };
    if let Some(site) = site_dir {
        let content = site.join("wp-content");
        define("WP_CONTENT_DIR", quote(&content.display().to_string()));
    }
    if let Some(network) = network {
        define("MULTISITE", "true".into());
        define("SUBDOMAIN_INSTALL", network.subdomain_install.to_string());
        define("DOMAIN_CURRENT_SITE", quote(&network.domain));
        define("PATH_CURRENT_SITE", quote(&network.path));
        define("SITE_ID_CURRENT_SITE", network.site_id.to_string());
        define("BLOG_ID_CURRENT_SITE", network.blog_id.to_string());
    }
    code
}

/// The roots whose files lose the declarations the runtime already made as they compile (`BootOptions::
/// strip_native_under`): the WordPress tree (ABSPATH, the release's `php.document_root`), entry by entry, without
/// `wp-content` and `wp-config.php`. A stock WordPress file that declares a function or class the runtime declares
/// natively then loads as written instead of fataling with "Cannot redeclare", and deploys stay stock. Plugin, theme
/// and configuration code in `wp-content`, or in the site directory, is never stripped: a release without a site
/// directory keeps its `wp-content` in the tree, and the platform matches roots by path prefix, so the tree's
/// entries are the roots rather than the tree itself. A content directory `wp-config.php` moves elsewhere inside
/// the tree (`WP_CONTENT_DIR`, `WP_PLUGIN_DIR`) can't be known at boot, and would be stripped. Each root is
/// canonical, as the files PHP compiles are named. The entries are listed once, at boot: releases don't change.
///
/// # Errors
///
/// A message when the release's manifest can't be read or the tree can't be listed; the worker then strips nothing.
fn strip_roots(release_dir: &std::path::Path) -> Result<Vec<PathBuf>, String> {
    let release = std::fs::canonicalize(release_dir)
        .map_err(|err| format!("{}: {err}", release_dir.display()))?;
    let tree = wordpress_tree(&release)?;
    let entries = std::fs::read_dir(&tree).map_err(|err| format!("{}: {err}", tree.display()))?;
    let mut roots: Vec<PathBuf> = entries
        .filter_map(Result::ok)
        .filter(|entry| {
            !matches!(
                entry.file_name().to_str(),
                Some("wp-content" | "wp-config.php")
            )
        })
        .filter_map(|entry| std::fs::canonicalize(entry.path()).ok())
        .collect();
    roots.sort();
    Ok(roots)
}

/// The WordPress tree of a (canonical) release: its `php.document_root` from `speedyspec-release.json` (`.` without
/// one, or without the manifest, as a bare test release has), canonical and inside the release.
fn wordpress_tree(release: &std::path::Path) -> Result<PathBuf, String> {
    let manifest = release.join("speedyspec-release.json");
    let document_root = match std::fs::read(&manifest) {
        Ok(bytes) => {
            let json: serde_json::Value = serde_json::from_slice(&bytes)
                .map_err(|err| format!("{}: {err}", manifest.display()))?;
            match json.pointer("/php/document_root") {
                None => ".".to_owned(),
                Some(serde_json::Value::String(root)) => root.clone(),
                Some(_) => {
                    return Err(format!(
                        "{}: php.document_root is not a string",
                        manifest.display()
                    ));
                }
            }
        }
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => ".".to_owned(),
        Err(err) => return Err(format!("{}: {err}", manifest.display())),
    };
    let tree = release.join(&document_root);
    let tree = std::fs::canonicalize(&tree).map_err(|err| format!("{}: {err}", tree.display()))?;
    if !tree.starts_with(release) {
        return Err(format!(
            "php.document_root {document_root} is outside the release"
        ));
    }
    Ok(tree)
}

/// The network a member worker serves ([`MEMBER_NETWORK_ENV`], the JSON of its `NetworkFacts`); `None` when it is not
/// a network, and in every worker that is not a connected installation's (`admin-api-member`).
///
/// # Errors
///
/// A message naming the variable when it is set but is not that JSON: such a worker must not serve the network as a
/// single site.
fn member_network(env: &[(String, String)]) -> Result<Option<NetworkFacts>, String> {
    if !speedyspec_admin_rest::is_member(env) {
        return Ok(None);
    }
    let Some((_, json)) = env.iter().rev().find(|(key, _)| key == MEMBER_NETWORK_ENV) else {
        return Ok(None);
    };
    serde_json::from_str(json)
        .map(Some)
        .map_err(|_| format!("{MEMBER_NETWORK_ENV} is not a network's facts"))
}

/// The CLI's plugin registry (`SpeedySpec\Hooks\Hook`), which the runtime always registers, emptied at the end of
/// every request: the PHP callbacks it holds belong to that request and must not outlive it.
struct RequestHooks(std::cell::RefCell<Rc<speedyspec_hooks_memory::MemoryHooks>>);

impl RequestHooks {
    fn current(&self) -> Rc<speedyspec_hooks_memory::MemoryHooks> {
        self.0.borrow().clone()
    }
}

impl speedyspec_hooks::Hooks for RequestHooks {
    fn add(
        &self,
        hook: &str,
        callback: Rc<speedyspec_hooks::Callback>,
        options: speedyspec_hooks::AddOptions,
    ) -> Result<speedyspec_hooks::CallbackId, speedyspec_hooks::HookError> {
        self.current().add(hook, callback, options)
    }
    fn remove(
        &self,
        hook: &str,
        id: speedyspec_hooks::CallbackId,
    ) -> Result<bool, speedyspec_hooks::HookError> {
        self.current().remove(hook, id)
    }
    fn remove_keyed(
        &self,
        hook: &str,
        key: &str,
        priority: i64,
    ) -> Result<bool, speedyspec_hooks::HookError> {
        self.current().remove_keyed(hook, key, priority)
    }
    fn has(&self, hook: &str) -> Result<bool, speedyspec_hooks::HookError> {
        self.current().has(hook)
    }
    fn has_keyed(&self, hook: &str, key: &str) -> Result<bool, speedyspec_hooks::HookError> {
        self.current().has_keyed(hook, key)
    }
    fn run(
        &self,
        hook: &str,
        args: &[speedyspec_hooks::Value],
    ) -> Result<(), speedyspec_hooks::HookError> {
        self.current().run(hook, args)
    }
    fn filter(
        &self,
        hook: &str,
        value: speedyspec_hooks::Value,
        args: &[speedyspec_hooks::Value],
    ) -> Result<speedyspec_hooks::Value, speedyspec_hooks::HookError> {
        self.current().filter(hook, value, args)
    }
    fn ran(&self, hook: &str) -> Result<u64, speedyspec_hooks::HookError> {
        self.current().ran(hook)
    }
}

/// Empties [`RequestHooks`] as each request ends (also after a fatal error).
struct RequestHooksArea(Rc<RequestHooks>);

impl NativeArea for RequestHooksArea {
    fn request_end(&self) {
        let old = self
            .0
            .0
            .replace(Rc::new(speedyspec_hooks_memory::MemoryHooks::new()));
        drop(old);
    }
}

/// Exits when the process that started this worker is gone (the worker is then a child of init): checked now, against
/// the pid the starter named (`SPEEDYSPEC_PARENT_PID`), so a starter that died before the worker got here is caught
/// too, then every second.
///
/// `started_by` is the variable's value as the starter set it, read before the spec's environment is applied (an app's
/// own value never counts).
fn exit_with_parent(started_by: Option<String>) {
    // SAFETY: getppid has no preconditions.
    let current = unsafe { libc::getppid() };
    let parent = speedyspec_front_wire::process::expected_parent(started_by.as_deref(), current);
    if current != parent {
        std::process::exit(0);
    }
    std::thread::spawn(move || {
        loop {
            std::thread::sleep(std::time::Duration::from_secs(1));
            // SAFETY: as above.
            if unsafe { libc::getppid() } != parent {
                std::process::exit(0);
            }
        }
    });
}

/// One FastCGI request as PHP sees it.
struct FastCgiRequest<'a> {
    responder: &'a mut Responder<UnixStream>,
    params: Vec<(String, String)>,
    broken: bool,
}

impl WebRequest for FastCgiRequest<'_> {
    fn params(&self) -> &[(String, String)] {
        &self.params
    }

    /// Fills `buf` unless the body ends first: PHP takes a short read as the end of the body.
    fn read_body(&mut self, buf: &mut [u8]) -> usize {
        let mut filled = 0;
        while filled < buf.len() {
            match self.responder.read_stdin(&mut buf[filled..]) {
                Ok(0) | Err(_) => break,
                Ok(n) => filled += n,
            }
        }
        filled
    }

    fn send_headers(&mut self, status: u16, headers: &[String]) -> bool {
        let mut head = format!("Status: {status}\r\n");
        for header in headers {
            head.push_str(header);
            head.push_str("\r\n");
        }
        head.push_str("\r\n");
        self.write(head.as_bytes())
    }

    fn write(&mut self, data: &[u8]) -> bool {
        if self.broken {
            return false;
        }
        if self.responder.write_stdout(data).is_err() {
            self.broken = true;
        }
        !self.broken
    }
}

fn param(params: &[(String, String)], name: &str) -> Option<String> {
    params
        .iter()
        .find(|(k, _)| k == name)
        .map(|(_, v)| v.clone())
}

/// The environment variables a worker keeps from PHP: the front's key (a hub worker) and a member's assertion secret.
/// They are read from the spec's environment at boot and never set in the process environment, so PHP's `getenv()`
/// and `$_ENV` never see them.
const HIDDEN_ENV: [&str; 2] = [
    speedyspec_front_wire::FRONT_KEY_ENV,
    speedyspec_front_wire::MEMBER_ASSERTION_KEY_ENV,
];

/// Whether `key` stays out of the process environment: [`HIDDEN_ENV`], and every front setting
/// (`SPEEDYSPEC_FRONT_*`, which the front reads from the spec). Least privilege: hub code never learns the internal
/// socket, so a plugin cannot fill the server's reserved lanes.
fn hidden(key: &str) -> bool {
    HIDDEN_ENV.contains(&key) || key.starts_with(speedyspec_front_wire::server::SETTINGS_PREFIX)
}

/// The spec's environment as the process gets it: without [`hidden`] keys.
fn process_env(env: &[(String, String)]) -> impl Iterator<Item = &(String, String)> {
    env.iter().filter(|(key, _)| !hidden(key))
}

/// The answer to a request a front's worker refuses for want of the front's tag: the connection closes after it.
const HOP_REFUSED: &str = r#"{"code":"ss_front_hop_refused","message":"Only the runtime front may send requests here.","data":{"status":403}}"#;

/// This runtime's version, as `/versionz` and the shell report it.
const RUNTIME_VERSION: &str = env!("CARGO_PKG_VERSION");

/// Serves until the socket is closed or the worker is told to stop. Returns the process exit status.
pub fn run_worker(spec: WorkerSpec) -> i32 {
    if let Err(err) = spec.check() {
        log("php_worker_contract_refused", &spec, &err);
        return 2;
    }
    let started_by = std::env::var(speedyspec_front_wire::process::PARENT_PID_ENV).ok();
    for (key, value) in process_env(&spec.env) {
        // SAFETY: the worker is single-threaded at this point, before PHP starts.
        unsafe { std::env::set_var(key, value) };
    }
    exit_with_parent(started_by);
    let ini: Vec<(String, String)> = spec
        .ini
        .iter()
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect();
    if let Err(err) = speedyspec_php::set_ini(&ini) {
        log("php_worker_boot_failed", &spec, &err);
        return 1;
    }
    // WordPress needs libsodium: the runtime ships it, and refuses to serve without it.
    let sodium = match Sodium::init() {
        Ok(sodium) => sodium,
        Err(err) => {
            log("php_worker_sodium_missing", &spec, &err);
            return 1;
        }
    };
    let database_config = match crate::database::database_config(|key| std::env::var(key).ok()) {
        Ok(config) => config,
        Err(err) => {
            log("php_worker_boot_failed", &spec, &err);
            return 1;
        }
    };
    let legacy = Rc::new(RequestHooks(std::cell::RefCell::new(Rc::new(
        speedyspec_hooks_memory::MemoryHooks::new(),
    ))));
    let container = Rc::new(Container::new());
    let memory = Rc::new(MemoryHookStore::new());
    let hooks = WpHooksArea::new(container.clone(), memory);
    let container_area = ContainerArea::new(&spec.app, container.clone())
        .port::<dyn HookStore>(HOOK_STORE, |object| Rc::new(PhpHookStore::new(object)))
        .stateful(HOOK_STORE)
        .bindings(spec.bindings.clone());
    let hook_api = hooks.api();
    let media = media_area(hook_api.clone(), &container, &spec);
    let container_area = PluginsArea::ports(UsersArea::ports(TaxonomyArea::ports(
        QueryArea::ports(PostsArea::ports(MetaArea::ports(media.ports(
            TextDiffArea::ports(PasswordArea::ports(SecretsArea::ports(container_area))),
        )))),
    )));
    // When the app wants its scheduled call next: reported to the server after each request.
    let next_wake = crate::wake::NextWake::new();
    let crypto = CryptoArea::new(hook_api.clone(), sodium);
    let password = password_area(hook_api.clone(), &container, sodium);
    let text_diff = text_diff_area(hook_api.clone(), &container);
    let mut areas: Vec<Rc<dyn NativeArea>> = vec![
        speedyspec_php_ext::twins_area(),
        Rc::new(container_area),
        Rc::new(hooks),
        Rc::new(RequestHooksArea(legacy.clone())),
        Rc::new(crate::wake::NextWakeArea(next_wake.clone())),
    ];
    // With database credentials: the database, object cache and options areas, for the worker's life.
    let database = match database_config {
        Some(config) => {
            let read_only = crate::database::database_read_only(&spec.env);
            let (app, socket) = (spec.app.clone(), spec.socket.clone());
            let users_log =
                move |event: &str, message: &str| log_line(event, &app, &socket, message);
            match crate::database::boot_database(
                config,
                read_only,
                &container,
                &hook_api,
                next_wake.clone(),
                users_log,
            ) {
                Ok((database, database_areas)) => {
                    areas.extend(database_areas);
                    Some(database)
                }
                Err(failure) => {
                    let (event, message) = failure.event();
                    log(event, &spec, message);
                    return 1;
                }
            }
        }
        None => None,
    };
    // Without a database, the rewrite API reads its options through PHP's get_option().
    if database.is_none() {
        areas.push(Rc::new(crate::ports::rewrite_area(
            &container, &hook_api, None,
        )));
    }
    // The Secrets API: its storage and keyring from the environment, over the options when there is a database.
    let secrets = match crate::secrets::secrets_area(
        &|key| std::env::var(key).ok(),
        spec.site_dir.as_deref(),
        hook_api.clone(),
        container.clone(),
        database.as_ref(),
    ) {
        Ok(secrets) => secrets,
        Err(err) => {
            log("php_worker_boot_failed", &spec, &err);
            return 1;
        }
    };
    if let Some(path) = &secrets.generated {
        let message = format!(
            "generated the Secrets API's master key at {}",
            path.display()
        );
        log("php_worker_secrets_key_generated", &spec, &message);
    }
    for why in &secrets.unavailable {
        log("php_worker_secrets_unavailable", &spec, why);
    }
    let secrets_api = secrets.api.clone();
    let (app, socket) = (spec.app.clone(), spec.socket.clone());
    areas.push(Rc::new(secrets.area.with_log(move |event, message| {
        log_line(event, &app, &socket, message);
    })));
    // The text, content and transport ports: WordPress never runs here, so every worker declares them.
    areas.extend(crate::ports::text_areas(&container, &hook_api));
    // The admin route API: its PHP functions in every app (plugins call them anywhere), its routes served only by the
    // admin API app.
    // A page's `data_callback` gets a `WP_REST_Request`: the REST adapter builds it, the admin area only asks.
    let admin = speedyspec_admin_php::AdminArea::new(
        container.clone(),
        Rc::new(speedyspec_rest_php::rest_request_object),
    );
    let serves_admin = speedyspec_admin_rest::serves_admin(&spec.env);
    // A connected installation's worker serves the admin API to the user the front's assertion names, and nothing else.
    let member = speedyspec_admin_rest::is_member(&spec.env);
    // The admin's origin allow list (Ruling R4): a bad pattern refuses to boot rather than allow nothing silently.
    let (cors, hosting) =
        match speedyspec_admin::cors::CorsPolicy::from_env(&spec.env).and_then(|cors| {
            Ok((
                cors,
                speedyspec_admin_php::AdminHosting::from_env(&spec.env)?,
            ))
        }) {
            Ok(both) => both,
            Err(err) => {
                let message = format!("{}: {err}", speedyspec_admin::cors::ADMIN_ORIGINS_ENV);
                log("php_worker_boot_failed", &spec, &message);
                return 1;
            }
        };
    // The admin base only where the admin API is served: elsewhere any client could move a public page's admin links.
    // A member worker takes it from the front, never from the client.
    admin.set_hosting(if member {
        hosting.with_member_admin_base()
    } else if serves_admin {
        hosting.with_admin_base()
    } else {
        hosting
    });
    // The admin shell's routes, over ports resolved for each request. The admin API app requires a database (P21): its
    // options API; without one, WordPress's own option functions.
    let shell_options: Rc<dyn speedyspec_wp_options_contracts::Options> = match &database {
        Some(database) => database.options.clone(),
        None => Rc::new(speedyspec_admin_php::PhpOptions),
    };
    // Its metadata API, for the user meta the shell writes; without one, WordPress's own meta functions.
    let shell_meta: Rc<dyn speedyspec_wp_meta_contracts::Metadata> = match &database {
        Some(database) => database.meta.clone(),
        None => Rc::new(speedyspec_admin_php::PhpMetadata),
    };
    // Whether the database answers, for `/readyz`: a trivial query on the native database, else WordPress's own
    // `$wpdb` (its `get_option()` swallows database errors).
    let database_health: Rc<dyn speedyspec_admin_shell::DatabaseHealth> = match &database {
        Some(database) => Rc::new(crate::database::EngineHealth(database.registry.clone())),
        None => Rc::new(speedyspec_admin_php::PhpDatabaseHealth),
    };
    let shell_ports: speedyspec_admin_shell::PortsFactory = {
        let admin = admin.clone();
        // The `Identity` bound at the users key (the users area's `NativeIdentity`), else `user_can()` through PHP,
        // as the transport areas get it.
        let identity: Rc<dyn speedyspec_operation_contracts::Identity> =
            Rc::new(speedyspec_wp_users_php::IdentityProxy::new(
                &container,
                Rc::new(speedyspec_operation_php::PhpIdentity::new()),
            ));
        let (shell_options, shell_meta) = (shell_options.clone(), shell_meta.clone());
        let database_health = database_health.clone();
        // The translation files as WordPress reads them: the Rust readers, and PHP's `include` for a `.l10n.php` file
        // outside their grammar.
        let translation_files: Rc<dyn speedyspec_wp_i18n_contracts::TranslationFileReader> =
            Rc::new(speedyspec_wp_i18n_php::PhpFallbackReader::default());
        Rc::new(move || {
            admin.shell_ports(
                identity.clone(),
                shell_options.clone(),
                shell_meta.clone(),
                translation_files.clone(),
                database_health.clone(),
                RUNTIME_VERSION,
            )
        })
    };
    // The People routes: users over the same identity, options and metadata; privacy over the posts API (none, without
    // a database: they answer 501 `posts` then). An area bound to nothing answers 501 `ss_admin_unavailable`.
    let users_ports: speedyspec_admin_users::UsersPortsFactory = {
        let admin = admin.clone();
        // The same identity as the shell's: the users key's, else `user_can()` through PHP.
        let identity: Rc<dyn speedyspec_operation_contracts::Identity> =
            Rc::new(speedyspec_wp_users_php::IdentityProxy::new(
                &container,
                Rc::new(speedyspec_operation_php::PhpIdentity::new()),
            ));
        let (options, meta) = (shell_options.clone(), shell_meta.clone());
        Rc::new(move || admin.users_ports(identity.clone(), options.clone(), meta.clone()))
    };
    let privacy_ports: speedyspec_admin_privacy::PrivacyPortsFactory = {
        let admin = admin.clone();
        // The same identity as the shell's: the users key's, else `user_can()` through PHP.
        let identity: Rc<dyn speedyspec_operation_contracts::Identity> =
            Rc::new(speedyspec_wp_users_php::IdentityProxy::new(
                &container,
                Rc::new(speedyspec_operation_php::PhpIdentity::new()),
            ));
        // The posts area is the database's: without one, the privacy routes that read a post answer 501 `posts`.
        let (posts, post_writes): (Option<Rc<dyn speedyspec_wp_posts_contracts::Posts>>, _) =
            match &database {
                Some(database) => (
                    Some(database.posts.clone()),
                    Some(database.post_writes.clone()),
                ),
                None => (None, None),
            };
        Rc::new(move || admin.privacy_ports(identity.clone(), posts.clone(), post_writes.clone()))
    };
    admin.add_registrar(speedyspec_admin_shell::shell_registrar(shell_ports.clone()));
    admin.add_registrar(speedyspec_admin_users::users_registrar(users_ports.clone()));
    admin.add_registrar(speedyspec_admin_privacy::privacy_registrar(
        privacy_ports.clone(),
    ));
    // The offline journal (phase 5), on the admin API with a database alone: its ports bound in the container, its
    // routes registered (without a store it is not served, so the router does not list it).
    if serves_admin && let Some(database) = database.as_ref() {
        admin.add_registrar(crate::journal::journal(
            &container,
            admin.routes(),
            database,
        ));
    }
    // Connected installations: the members routes and ports, in the admin API app only.
    if let Err(err) = crate::ports::serve_members(&admin, &spec.env, database.as_ref(), secrets_api)
    {
        log("php_worker_boot_failed", &spec, &err);
        return 1;
    }
    let mut admin_operations = Vec::new();
    for operation in speedyspec_admin_shell::shell_operations(shell_ports.clone())
        .into_iter()
        .chain(speedyspec_admin_users::users_operations(users_ports))
        .chain(speedyspec_admin_privacy::privacy_operations(privacy_ports))
    {
        crate::admin_operations::bind_admin_operation(
            &container,
            operation.spec.name.as_str(),
            operation.route,
            Rc::new(speedyspec_admin_rest::PlainAsOperation(operation.handler)),
        );
        admin_operations.push(operation.spec);
    }
    // The extension routes (plugins, themes and their packages), over ports resolved for each request: only the admin
    // API app registers them. Their network options are the database's; without one, WordPress's own functions.
    if serves_admin {
        let network_options: Rc<dyn speedyspec_wp_options_contracts::NetworkOptions> =
            match &database {
                Some(database) => database.network_options.clone(),
                None => Rc::new(speedyspec_admin_php::PhpNetworkOptions),
            };
        let extension_ports: speedyspec_admin_extensions::ExtensionPortsFactory = {
            let admin = admin.clone();
            let identity: Rc<dyn speedyspec_operation_contracts::Identity> =
                Rc::new(speedyspec_operation_php::PhpIdentity::new());
            Rc::new(move || {
                admin.extension_ports(
                    identity.clone(),
                    shell_options.clone(),
                    network_options.clone(),
                    shell_meta.clone(),
                )
            })
        };
        admin.add_registrar(speedyspec_admin_extensions::extensions_registrar(
            extension_ports.clone(),
        ));
        admin.serve_extensions();
        for operation in speedyspec_admin_extensions::extensions_operations(extension_ports) {
            crate::admin_operations::bind_admin_operation(
                &container,
                operation.spec.name.as_str(),
                operation.route,
                Rc::new(speedyspec_admin_rest::PlainAsOperation(operation.handler)),
            );
            admin_operations.push(operation.spec);
        }
    }
    // The settings screens' routes, over the shell's ports and the settings areas' ports, resolved for each request
    // (an area nothing binds is `None`, and its screen answers without it).
    // Registered in every worker, as the shell's routes are: the transport serves `ss-admin-api/v1` only where
    // `serves_admin` (`transport_areas`), so another app answers `rest_no_route`, and registering them changes nothing
    // else. The extension routes register inside `if serves_admin` because serving them also changes PHP for every
    // request (`serve_extensions()` guards `after_switch_theme`), which no other app may get.
    let settings_ports: speedyspec_admin_settings::SettingsPortsFactory = {
        let admin = admin.clone();
        let shell_ports = shell_ports.clone();
        let hooks: Rc<dyn speedyspec_wp_hooks_contracts::HookApi> = hook_api.clone();
        Rc::new(move || admin.settings_ports(shell_ports(), hooks.clone()))
    };
    admin.add_registrar(speedyspec_admin_settings::settings_registrar(
        settings_ports.clone(),
    ));
    for operation in speedyspec_admin_settings::settings_operations(settings_ports) {
        crate::admin_operations::bind_admin_operation(
            &container,
            operation.spec.name.as_str(),
            operation.route,
            Rc::new(speedyspec_admin_rest::PlainAsOperation(operation.handler)),
        );
        admin_operations.push(operation.spec);
    }
    // The settings screens' option rows read the native database; without one they stay unbound.
    if let Some(database) = &database {
        let rows: Rc<dyn speedyspec_wp_settings_contracts::OptionRows> = Rc::new(
            speedyspec_wp_settings::SqlOptionRows::new(database.wpdb.clone()),
        );
        container.bind_port::<dyn speedyspec_wp_settings_contracts::OptionRows>(
            speedyspec_wp_settings_contracts::keys::OPTION_ROWS,
            move |_, _| Ok(rows.clone()),
        );
    }
    crate::content::register(
        &admin,
        crate::content::ports(&admin, database.as_ref(), &container),
        &mut admin_operations,
        &container,
    );
    // Only the admin API app answers before PHP (Chain of Responsibility): CORS preflights, `/healthz`, and `/readyz`
    // while the native database does not answer (WordPress would only stop at its database error page). It also
    // serves the gate's endpoints and the probes at its root, from `parse_request`.
    let mut before_php: Vec<Box<dyn crate::probes::BeforePhp>> = Vec::new();
    let rest_slot = crate::live::RestSlot::default();
    if member {
        // Preflights and probes are the hub's: the front sends a member only admin API requests.
        before_php.push(Box::new(crate::probes::MemberOnlyAdmin::from_env(
            &spec.env,
        )));
    } else if serves_admin {
        admin.add_registrar(crate::live::live_registrar(
            &container,
            admin.routes(),
            admin.hub_installation().map(|id| id.to_string()),
            rest_slot.clone(),
            cors.origins.clone(),
        ));
        // The schema migrations a release switch runs (`POST /ss-admin-api/v1/migrate`, the server's own calls only).
        let migrations = Rc::new(crate::migrations::SchemaMigrations::default());
        if let Some(database) = &database {
            migrations.add(Rc::new(crate::migrations::JournalMigration::new(
                database.wpdb.clone(),
            )));
        }
        let (app, socket) = (spec.app.clone(), spec.socket.clone());
        before_php.push(Box::new(crate::migrations::MigrateEndpoint::new(
            migrations,
            Box::new(move |message| {
                log_line("php_worker_migration_failed", &app, &socket, message);
            }),
        )));
        admin.serve_gate(shell_ports.clone());
        before_php.push(Box::new(crate::preflight::PreflightChain::new(
            cors.clone(),
            &spec.env,
        )));
        before_php.push(Box::new(crate::probes::LiveProbe));
        if database.is_some() {
            before_php.push(Box::new(crate::probes::UnreadyProbe(
                database_health.clone(),
            )));
        }
    }
    areas.extend(crate::ports::transport_areas(
        &container,
        admin.routes(),
        admin_operations,
        serves_admin,
        cors,
        admin.read_only_when(),
        &rest_slot,
    ));
    // The admin's session tokens, bound per request only while something binds `Authentication` (nothing does yet,
    // so a bearer is refused everywhere until the users area implements it).
    areas.push(Rc::new(crate::ports::SessionTokensArea::new(
        container.clone(),
        crate::ports::TokenSources::wordpress(),
    )));
    areas.push(Rc::new(admin));
    areas.push(Rc::new(crypto));
    areas.push(Rc::new(password));
    areas.push(Rc::new(text_diff));
    areas.push(Rc::new(media));
    // The settings API (`add_settings_section()` and the rest), its ports bound for the admin API's settings routes.
    let settings =
        speedyspec_wp_settings_php::SettingsArea::new(hook_api.clone(), container.clone());
    settings.bind_defaults();
    areas.push(Rc::new(settings));
    let network = match member_network(&spec.env) {
        Ok(network) => network,
        Err(err) => {
            log("php_worker_boot_failed", &spec, &err);
            return 1;
        }
    };
    let preload = preload(spec.site_dir.as_deref(), network.as_ref());
    // Without roots nothing is stripped, and a stock WordPress file that declares a native fatals: say why.
    let strip_native_under = strip_roots(&spec.release_dir).unwrap_or_else(|err| {
        log("php_worker_strip_roots_unavailable", &spec, &err);
        Vec::new()
    });
    let php = match Php::boot(BootOptions {
        hooks: legacy,
        preload: &[("speedyspec://worker", preload.as_str())],
        areas,
        strip_native_under,
    }) {
        Ok(php) => php,
        Err(err) => {
            log("php_worker_boot_failed", &spec, &err.to_string());
            return 1;
        }
    };
    let loaded = matches!(
        php.eval(
            "speedyspec://worker/sodium",
            "return extension_loaded('sodium');"
        ),
        Ok(Value::Bool(true))
    );
    if let Some(problem) = sodium_problem(loaded) {
        log("php_worker_sodium_missing", &spec, &problem);
        return 1;
    }
    // A worker a front started with its key (a hub or lane worker) serves the front's tagged requests alone: member PHP
    // runs as the same OS user, so the socket's mode keeps nobody out (`speedyspec_front_wire::hop`).
    let mut hop = match speedyspec_php_front::HopGuard::from_env(&spec.env, &spec.socket) {
        Ok(hop) => hop,
        Err(err) => {
            log("php_worker_boot_failed", &spec, &err);
            return 1;
        }
    };
    let _ = std::fs::remove_file(&spec.socket);
    let listener = match UnixListener::bind(&spec.socket) {
        Ok(listener) => listener,
        Err(err) => {
            log(
                "php_worker_boot_failed",
                &spec,
                &format!("{}: {err}", spec.socket.display()),
            );
            return 1;
        }
    };
    {
        use std::os::unix::fs::PermissionsExt;
        // Only the server (the same user) may send requests: a request's parameters are trusted ($_SERVER).
        let _ = std::fs::set_permissions(&spec.socket, std::fs::Permissions::from_mode(0o600));
    }
    // Scripts run from the release, or from the site directory's wp-content (plugins and themes installed there).
    let roots: Vec<PathBuf> = std::iter::once(spec.release_dir.clone())
        .chain(spec.site_dir.iter().map(|site| site.join("wp-content")))
        .filter_map(|root| std::fs::canonicalize(root).ok())
        .collect();
    let mut requests = 0u64;
    for connection in listener.incoming() {
        let Ok(stream) = connection else {
            continue;
        };
        let mut responder = Responder::new(stream);
        while let Ok(Some(head)) = responder.next_request() {
            let mut params: Vec<(String, String)> = head
                .params
                .iter()
                .map(|(k, v)| {
                    (
                        String::from_utf8_lossy(k).into_owned(),
                        String::from_utf8_lossy(v).into_owned(),
                    )
                })
                .collect();
            // Before anything reads the params: no probe, endpoint or script runs for a request the front did not tag.
            if let Some(hop) = &mut hop
                && !hop.admit(&mut params)
            {
                log(
                    "php_worker_hop_refused",
                    &spec,
                    "a request without the front's tag was refused",
                );
                let mut request = FastCgiRequest {
                    responder: &mut responder,
                    params: Vec::new(),
                    broken: false,
                };
                request.send_headers(
                    403,
                    &["Content-Type: application/json; charset=UTF-8".to_string()],
                );
                request.write(HOP_REFUSED.as_bytes());
                let _ = responder.end_request(0);
                break;
            }
            let script = param(&params, "SCRIPT_FILENAME").map(PathBuf::from);
            let inside = script
                .as_ref()
                .and_then(|s| std::fs::canonicalize(s).ok())
                .filter(|s| roots.iter().any(|root| s.starts_with(root)));
            let mut request = FastCgiRequest {
                responder: &mut responder,
                params,
                broken: false,
            };
            // The admin API's CORS preflights and `/healthz` are answered here, before PHP or the database.
            if let Some(early) = crate::probes::first_answer(&before_php, &request.params) {
                let headers: Vec<String> = early
                    .headers
                    .iter()
                    .map(|(k, v)| format!("{k}: {v}"))
                    .collect();
                request.send_headers(early.status, &headers);
                if !early.body.is_empty() {
                    request.write(&early.body);
                }
                requests += 1;
                let report = WorkerReport {
                    memory: 0,
                    requests,
                    poisoned: false,
                    next_cron: next_wake.take(),
                };
                let _ = responder.write_stderr(&report.encode());
                if responder.end_request(0).is_err() || !head.keep_conn {
                    break;
                }
                continue;
            }
            // A db.php drop-in would replace the native wpdb: refused, every request, before PHP runs. It is looked
            // for where WP_CONTENT_DIR points: the site directory's wp-content, or the release's without one.
            let drop_in = database.as_ref().and_then(|_| {
                let content = match &spec.site_dir {
                    Some(site) => site.join("wp-content"),
                    None => spec.release_dir.join("wp-content"),
                };
                speedyspec_wp_db_php::WpDbArea::check_drop_in(&content).err()
            });
            let (poisoned, peak) = match (drop_in, inside) {
                (Some(err), _) => {
                    log("php_worker_drop_in_refused", &spec, &err.to_string());
                    request.send_headers(500, &["Content-Type: text/plain".to_string()]);
                    request.write(err.to_string().as_bytes());
                    (false, 0)
                }
                (None, Some(script)) => {
                    let served = php.serve(&mut request, &script);
                    if let Err(err) = &served.result {
                        let _ = request.responder.write_stderr(err.to_string().as_bytes());
                    }
                    (served.poisoned, served.peak_memory)
                }
                (None, None) => {
                    request.send_headers(404, &["Content-Type: text/plain".to_string()]);
                    request.write(b"not found");
                    (false, 0)
                }
            };
            // Connections live for the worker; a transaction a request left open does not.
            if let Some(database) = &database
                && let Err(err) = database.registry.reset_all()
            {
                log("php_worker_open_transaction", &spec, &err.to_string());
            }
            requests += 1;
            let report = WorkerReport {
                memory: peak,
                requests,
                poisoned,
                next_cron: next_wake.take(),
            };
            let _ = responder.write_stderr(&report.encode());
            if responder.end_request(0).is_err() {
                break;
            }
            if poisoned {
                log(
                    "php_worker_poisoned",
                    &spec,
                    "a fatal error left the engine degraded",
                );
                return 0;
            }
            if !head.keep_conn {
                break;
            }
        }
    }
    0
}

/// Why this worker must not serve, if PHP's ext-sodium is missing.
///
/// Only presence is checked. PHP and the Rust port can't run different libsodium versions: the runtime is one static
/// binary, and `speedyspec-php`'s build script refuses a `SODIUM_LIB_DIR` other than the static PHP's own `lib`, so
/// both link the same `libsodium.a`.
fn sodium_problem(loaded: bool) -> Option<String> {
    (!loaded).then(|| {
        "PHP has no ext-sodium; WordPress needs it and this runtime must ship it".to_string()
    })
}

fn log(event: &str, spec: &WorkerSpec, message: &str) {
    log_line(event, &spec.app, &spec.socket, message);
}

/// The worker's JSON log line on stderr.
fn log_line(event: &str, app: &str, socket: &std::path::Path, message: &str) {
    let line =
        serde_json::json!({ "event": event, "app": app, "socket": socket, "message": message });
    eprintln!("{line}");
}

#[cfg(test)]
mod tests {
    use std::rc::Rc;

    use speedyspec_container::Container;
    use speedyspec_hooks::Value;
    use speedyspec_wp_crypto_sodium::Sodium;
    use speedyspec_wp_hooks_memory::MemoryHookStore;
    use speedyspec_wp_hooks_php::WpHooksArea;
    use speedyspec_wp_password_contracts::{
        CostLimits, PASSWORD_CHECKER, PASSWORD_COST_LIMITS, PASSWORD_GENERATOR, PASSWORD_HASHER,
        PasswordChecker, PasswordCostLimits, PasswordGenerator, PasswordHasher, RANDOM_NUMBER,
        REHASH_POLICY, RandomNumber, RehashPolicy,
    };

    use speedyspec_wp_text_diff_contracts::{TEXT_DIFFER, TextDiffer};

    use speedyspec_admin_members_contracts::NetworkFacts;
    use speedyspec_front_wire::MEMBER_NETWORK_ENV;

    use super::{
        member_network, password_area, preload, process_env, sodium_problem, text_diff_area,
    };

    fn network(domain: &str) -> NetworkFacts {
        NetworkFacts {
            subdomain_install: false,
            domain: domain.into(),
            path: "/".into(),
            site_id: 1,
            blog_id: 1,
        }
    }

    fn env(pairs: &[(&str, &str)]) -> Vec<(String, String)> {
        pairs
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect()
    }

    #[test]
    fn a_member_network_defines_its_multisite_constants_before_any_script() {
        let json = serde_json::to_string(&NetworkFacts {
            subdomain_install: true,
            domain: "net.example".into(),
            path: "/blogs/".into(),
            site_id: 2,
            blog_id: 5,
        })
        .unwrap();
        let facts = member_network(&env(&[MEMBER, (MEMBER_NETWORK_ENV, &json)]))
            .unwrap()
            .unwrap();
        let code = preload(None, Some(&facts));
        for define in [
            "define('MULTISITE', true);",
            "define('SUBDOMAIN_INSTALL', true);",
            "define('DOMAIN_CURRENT_SITE', 'net.example');",
            "define('PATH_CURRENT_SITE', '/blogs/');",
            "define('SITE_ID_CURRENT_SITE', 2);",
            "define('BLOG_ID_CURRENT_SITE', 5);",
        ] {
            assert!(code.contains(define), "{define} missing from {code}");
        }
    }

    #[test]
    fn without_a_network_nothing_is_defined() {
        assert_eq!(member_network(&env(&[MEMBER])).unwrap(), None);
        assert!(!preload(None, None).contains("MULTISITE"));
    }

    #[test]
    fn a_network_that_does_not_parse_refuses_to_boot() {
        for bad in ["", "{}", "not json", r#"{"domain":"x"}"#] {
            let err = member_network(&env(&[MEMBER, (MEMBER_NETWORK_ENV, bad)])).unwrap_err();
            assert!(err.contains(MEMBER_NETWORK_ENV), "{err}");
        }
    }

    /// A connected installation's worker.
    const MEMBER: (&str, &str) = (
        speedyspec_admin_rest::APP_ROLE_ENV,
        speedyspec_admin_rest::MEMBER_ROLE,
    );

    #[test]
    fn a_network_is_honoured_only_in_a_member_worker() {
        let json = serde_json::to_string(&network("net.example")).unwrap();
        for role in ["admin-api", "app", ""] {
            let env = env(&[
                (speedyspec_admin_rest::APP_ROLE_ENV, role),
                (MEMBER_NETWORK_ENV, &json),
            ]);
            assert_eq!(member_network(&env).unwrap(), None, "{role:?}");
        }
        // Nor does one that does not parse refuse a worker that is not a member's.
        let env = env(&[(MEMBER_NETWORK_ENV, "not json")]);
        assert_eq!(member_network(&env).unwrap(), None);
    }

    #[test]
    fn a_networks_text_is_quoted() {
        let code = preload(None, Some(&network("x');phpinfo();//")));
        assert!(
            code.contains(r"define('DOMAIN_CURRENT_SITE', 'x\');phpinfo();//');"),
            "{code}"
        );
    }

    #[test]
    fn the_front_key_and_a_member_secret_never_reach_the_process_environment() {
        let env: Vec<(String, String)> = [
            ("SPEEDYSPEC_FRONT_KEY", "a"),
            ("SPEEDYSPEC_MEMBER_ASSERTION_KEY", "b"),
            ("SPEEDYSPEC_INSTALLATION_ID", "c"),
            ("DB_NAME", "d"),
        ]
        .iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect();
        let exported: Vec<&str> = process_env(&env).map(|(k, _)| k.as_str()).collect();
        assert_eq!(exported, ["SPEEDYSPEC_INSTALLATION_ID", "DB_NAME"]);
    }

    #[test]
    fn the_fronts_settings_never_reach_the_process_environment() {
        let mut env: Vec<(String, String)> = speedyspec_front_wire::server::SETTINGS
            .iter()
            .map(|name| (name.to_string(), "unix:/run/ss/i.sock".to_string()))
            .collect();
        env.push(("SPEEDYSPEC_APP_ROLE".into(), "admin-api".into()));
        let exported: Vec<&str> = process_env(&env).map(|(k, _)| k.as_str()).collect();
        assert_eq!(exported, ["SPEEDYSPEC_APP_ROLE"]);
    }

    #[test]
    fn text_diff_port_is_bound() {
        let container = Rc::new(Container::new());
        let hooks = WpHooksArea::new(container.clone(), Rc::new(MemoryHookStore::new()));
        let _area = text_diff_area(hooks.api(), &container);
        assert!(container.make_port::<dyn TextDiffer>(TEXT_DIFFER).is_ok());
    }

    #[test]
    fn password_ports_are_bound() {
        let container = Rc::new(Container::new());
        let hooks = WpHooksArea::new(container.clone(), Rc::new(MemoryHookStore::new()));
        let _area = password_area(hooks.api(), &container, Sodium::init().unwrap());
        assert!(
            container
                .make_port::<dyn PasswordHasher>(PASSWORD_HASHER)
                .is_ok()
        );
        assert!(
            container
                .make_port::<dyn PasswordChecker>(PASSWORD_CHECKER)
                .is_ok()
        );
        assert!(
            container
                .make_port::<dyn RehashPolicy>(REHASH_POLICY)
                .is_ok()
        );
        assert!(
            container
                .make_port::<dyn PasswordGenerator>(PASSWORD_GENERATOR)
                .is_ok()
        );
        let numbers = container
            .make_port::<dyn RandomNumber>(RANDOM_NUMBER)
            .unwrap();
        assert!(matches!(numbers.rand(3, 3), Ok(Value::Int(3))));
        let limits = container
            .make_port::<dyn PasswordCostLimits>(PASSWORD_COST_LIMITS)
            .unwrap();
        assert_eq!(limits.limits(), Ok(CostLimits::DEFAULT));
    }

    #[test]
    fn sodium_must_be_loaded() {
        assert_eq!(sodium_problem(true), None);
        assert_eq!(
            sodium_problem(false).as_deref(),
            Some("PHP has no ext-sodium; WordPress needs it and this runtime must ship it")
        );
    }
}

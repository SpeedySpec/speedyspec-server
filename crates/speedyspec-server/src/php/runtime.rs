//! `PhpRuntime`: what a php release does as it goes live.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use semver::Version;
use speedyspec_server_domain::{AppId, AppRuntime, Prepared, ReleaseManifest};
use speedyspec_server_presentation::{AppHandle, LiveApps, LiveEndpoint};

use super::front::{LONGEST_FRONT_SOCKET, PhpFront};
use super::handler::PhpRequestHandler;
use super::live::FastCgiLiveRelay;
use super::pool::{EmbeddedPhpPool, PoolSettings, prepare_socket_dir, prepare_socket_dir_for};
use super::runtime_kind::{RuntimeBinaries, check_contracts};
use super::upstream::Upstream;
use crate::config::PhpConfig;
use speedyspec_runtime_contract::WorkerSpec;

/// Starts each release's upstream when it is prepared, puts its handler live when it is activated, and drains it
/// when it is retired: a request already running on the old release finishes there.
///
/// The upstream (Strategy, [`Upstream`]) is the server's own worker pool for a public app, and the PHP runtime's front
/// for an app with `php.front` on (by default, an admin-api app: `SPEEDYSPEC_APP_ROLE=admin-api`), one front per
/// (app, release).
///
/// Every pool runs the binary of the app's runtime app that is live when the pool is prepared. Switching the runtime
/// prepares new pools for the live releases ([`PhpRuntime::prepare_with`]).
pub struct PhpRuntime {
    live: Arc<LiveApps>,
    binaries: Arc<RuntimeBinaries>,
    run_dir: PathBuf,
    configs: HashMap<AppId, PhpConfig>,
    /// Each php app's runtime app.
    runtimes: HashMap<AppId, AppId>,
    pools: Mutex<HashMap<(AppId, Version), Upstream>>,
    /// Each app's live release, so a runtime switch can start it again on the new binary.
    releases: Mutex<HashMap<AppId, (ReleaseManifest, PathBuf)>>,
    /// Each app's live handler, for the server's own calls to it.
    handlers: Mutex<HashMap<AppId, Arc<PhpRequestHandler>>>,
    /// The gate app, whose releases must name the gate endpoints this server speaks.
    gate_app: Option<AppId>,
    /// What the gate app's handlers tell of each response head (sign-outs), once the gate exists.
    sign_out: Arc<std::sync::OnceLock<super::handler::HeadHook>>,
    /// Each app's cron scheduler, told every `next_cron` its workers report.
    wake_sinks: Arc<Mutex<HashMap<AppId, super::handler::WakeSink>>>,
    /// The longest of the server's own calls to any app (migrations, the gate, health probes): a front gets the
    /// longer of this, its app's cron timeout and its request timeout for its internal socket.
    internal_calls_timeout: Duration,
}

/// The paths of a php release only the server calls: a gate app's revocation feed, its migration, its cron path, and
/// the extra paths it lists as internal. Its health probes are not among them: a probe is public (a load balancer or a
/// monitor calls it too) unless the release lists it in `internal` itself.
fn internal_paths(manifest: &ReleaseManifest) -> Vec<String> {
    let section = manifest.php_section().unwrap_or_default();
    section
        .gate
        .iter()
        .map(|gate| gate.changes.clone())
        .chain(section.switch_.iter().map(|switch| switch.migrate.clone()))
        .chain(section.cron.iter().map(|cron| cron.path.clone()))
        .chain(section.internal.iter().cloned())
        .collect()
}

pub(crate) struct Ready {
    pub(crate) upstream: Upstream,
    pub(crate) handler: PhpRequestHandler,
    manifest: ReleaseManifest,
    dir: PathBuf,
}

impl PhpRuntime {
    pub fn new(
        live: Arc<LiveApps>,
        binaries: Arc<RuntimeBinaries>,
        run_dir: PathBuf,
        configs: HashMap<AppId, PhpConfig>,
        runtimes: HashMap<AppId, AppId>,
    ) -> PhpRuntime {
        PhpRuntime {
            live,
            binaries,
            run_dir,
            configs,
            runtimes,
            pools: Mutex::new(HashMap::new()),
            releases: Mutex::new(HashMap::new()),
            handlers: Mutex::new(HashMap::new()),
            gate_app: None,
            sign_out: Arc::new(std::sync::OnceLock::new()),
            wake_sinks: Arc::new(Mutex::new(HashMap::new())),
            internal_calls_timeout: Duration::ZERO,
        }
    }

    /// The longest of the server's own calls to any app, but its cron calls ([`Config::internal_calls_timeout`]).
    ///
    /// [`Config::internal_calls_timeout`]: crate::config::Config::internal_calls_timeout
    pub fn with_internal_calls_timeout(mut self, timeout: Duration) -> PhpRuntime {
        self.internal_calls_timeout = timeout;
        self
    }

    /// Where `app`'s workers' `next_cron` reports go (its cron scheduler). Every handler of the app reads it at each
    /// report, so a handler built before the sink was set, or after a pool switch, reports to it too.
    pub fn set_wake_sink(&self, app: &AppId, sink: super::handler::WakeSink) {
        self.wake_sinks.lock().unwrap().insert(app.clone(), sink);
    }

    /// What the gate app's handlers call with each response head (set once, when the gate is built).
    pub fn set_sign_out(&self, hook: super::handler::HeadHook) {
        let _ = self.sign_out.set(hook);
    }

    /// Names the gate app: a release of it without a `php.gate` section of this server's gate version is refused.
    pub fn with_gate_app(mut self, gate_app: Option<AppId>) -> PhpRuntime {
        self.gate_app = gate_app;
        self
    }

    /// `app`'s live release's manifest.
    pub fn live_manifest(&self, app: &AppId) -> Option<ReleaseManifest> {
        self.releases
            .lock()
            .unwrap()
            .get(app)
            .map(|(manifest, _)| manifest.clone())
    }

    /// Refuses a release this server cannot gate with, or whose access rules do not compile.
    fn check_release(&self, app: &AppId, manifest: &ReleaseManifest) -> Result<(), String> {
        let section = manifest
            .php_section()
            .ok_or("the release is not a php release")?;
        speedyspec_server_gate::AccessRules::compile(&section.access)?;
        let version = speedyspec_server_gate::GATE_VERSION;
        match (&section.gate, self.gate_app.as_ref() == Some(app)) {
            (Some(gate), _) if gate.version != version => Err(format!(
                "{app} {}: gate version {}, this server speaks gate version {version}",
                manifest.version, gate.version
            )),
            (None, true) => Err(format!(
                "{app} {}: the gate app's release names no php.gate endpoints (gate version {version})",
                manifest.version
            )),
            _ => Ok(()),
        }
    }

    /// `app`'s live handler.
    pub fn live_handler(&self, app: &AppId) -> Option<Arc<PhpRequestHandler>> {
        self.handlers.lock().unwrap().get(app).cloned()
    }

    /// Every app with a live release that names health probes, with them.
    pub fn health_targets(&self) -> Vec<(AppId, speedyspec_server_domain::HealthSection)> {
        let releases = self.releases.lock().unwrap();
        let mut targets: Vec<_> = releases
            .iter()
            .filter_map(|(app, (manifest, _))| {
                manifest
                    .php_section()?
                    .health
                    .map(|health| (app.clone(), health))
            })
            .collect();
        targets.sort_by(|a, b| a.0.cmp(&b.0));
        targets
    }

    /// The php apps on runtime `runtime` that have a live release, with that release.
    pub(crate) fn live_on(&self, runtime: &AppId) -> Vec<(AppId, ReleaseManifest, PathBuf)> {
        let releases = self.releases.lock().unwrap();
        let mut apps: Vec<_> = releases
            .iter()
            .filter(|(app, _)| self.runtimes.get(*app) == Some(runtime))
            .map(|(app, (manifest, dir))| (app.clone(), manifest.clone(), dir.clone()))
            .collect();
        apps.sort_by(|a, b| a.0.cmp(&b.0));
        apps
    }

    /// The binary `app`'s pools run: its runtime app's live binary, which must speak this server's contract.
    fn binary_for(&self, app: &AppId) -> Result<PathBuf, String> {
        let runtime = self
            .runtimes
            .get(app)
            .ok_or_else(|| format!("{app}: no runtime app is configured for it"))?;
        let (_, binary, contracts) = self
            .binaries
            .active(runtime)
            .ok_or_else(|| format!("{app}: runtime {runtime} has no active release"))?;
        check_contracts(&contracts).map_err(|err| format!("{app}: runtime {runtime} {err}"))?;
        Ok(binary)
    }

    /// Prepares `app`'s release on `binary` (a runtime's new binary, during a runtime switch).
    pub(crate) fn prepare_with(
        &self,
        app: &AppId,
        manifest: &ReleaseManifest,
        dir: &Path,
        binary: &Path,
    ) -> Result<Prepared, String> {
        let ready = self.ready(app, manifest, dir, binary)?;
        Ok(Prepared {
            app: app.clone(),
            version: manifest.version.clone(),
            payload: Box::new(ready),
        })
    }

    fn config(&self, app: &AppId) -> PhpConfig {
        self.configs.get(app).cloned().unwrap_or(PhpConfig {
            workers: crate::config::DEFAULT_PHP_WORKERS,
            max_requests: crate::config::DEFAULT_PHP_MAX_REQUESTS,
            request_timeout: crate::config::DEFAULT_PHP_REQUEST_TIMEOUT,
            memory_limit: crate::config::DEFAULT_PHP_MEMORY_LIMIT,
            idle_timeout: crate::config::DEFAULT_PHP_IDLE_TIMEOUT,
            site_dir: None,
            bindings: Vec::new(),
            env: Vec::new(),
            env_file: None,
            cron: crate::config::CronConfig::default(),
            front: None,
            members: Default::default(),
        })
    }

    fn ready(
        &self,
        app: &AppId,
        manifest: &ReleaseManifest,
        dir: &Path,
        binary: &Path,
    ) -> Result<Ready, String> {
        self.check_release(app, manifest)?;
        let section = manifest
            .php_section()
            .ok_or("the release is not a php release")?;
        let config = self.config(app);
        let release_dir =
            std::fs::canonicalize(dir).map_err(|err| format!("{}: {err}", dir.display()))?;
        let document_root = release_dir.join(&section.document_root);
        if !document_root.join(&section.entry).is_file() {
            return Err(format!(
                "the php entry {}/{} is not in the release",
                section.document_root, section.entry
            ));
        }
        let env = config.worker_env()?;
        let front = config.front_enabled(&env);
        let spec = WorkerSpec {
            contract: speedyspec_runtime_contract::CONTRACT_MAJOR,
            env,
            app: app.to_string(),
            socket: PathBuf::new(),
            release_dir: release_dir.clone(),
            site_dir: config.site_dir.clone(),
            ini: section.ini.clone(),
            bindings: config.bindings.clone(),
        };
        let version = manifest.version.to_string();
        let settings = PoolSettings::from_config(&config);
        let upstream: Upstream = if front {
            let sockets = prepare_socket_dir_for(
                &self.run_dir,
                app.as_str(),
                &version,
                LONGEST_FRONT_SOCKET,
            )?;
            PhpFront::start(
                binary.to_path_buf(),
                spec,
                sockets,
                &settings,
                &config.members,
                self.internal_calls_timeout.max(config.cron.timeout),
                version,
            )?
            .into()
        } else {
            let sockets = prepare_socket_dir(&self.run_dir, app.as_str(), &version)?;
            EmbeddedPhpPool::start(binary.to_path_buf(), spec, sockets, settings, version)?.into()
        };
        let handler = PhpRequestHandler::new(
            upstream.clone(),
            &document_root,
            &section.entry,
            config.site_dir.clone(),
        )
        .map_err(|err| format!("{}: {err}", document_root.display()))?;
        let sinks = self.wake_sinks.clone();
        let reporting = app.clone();
        let handler = handler.with_wake_sink(Arc::new(move |next| {
            let sink = sinks.lock().unwrap().get(&reporting).cloned();
            if let Some(sink) = sink {
                sink(next);
            }
        }));
        let handler = if self.gate_app.as_ref() == Some(app) {
            let sign_out = self.sign_out.clone();
            handler.with_on_head(Arc::new(move |headers, set_cookies| {
                if let Some(hook) = sign_out.get() {
                    hook(headers, set_cookies);
                }
            }))
        } else {
            handler
        };
        Ok(Ready {
            upstream,
            handler,
            manifest: manifest.clone(),
            dir: dir.to_path_buf(),
        })
    }
}

impl AppRuntime for PhpRuntime {
    fn prepare(
        &self,
        app: &AppId,
        manifest: &ReleaseManifest,
        dir: &Path,
    ) -> Result<Prepared, String> {
        let binary = self.binary_for(app)?;
        let ready = self.ready(app, manifest, dir, &binary)?;
        Ok(Prepared {
            app: app.clone(),
            version: manifest.version.clone(),
            payload: Box::new(ready),
        })
    }

    fn activate(&self, prepared: Prepared) {
        let ready = *prepared
            .payload
            .downcast::<Ready>()
            .expect("prepared by PhpRuntime");
        let replaced = self.pools.lock().unwrap().insert(
            (prepared.app.clone(), prepared.version.clone()),
            ready.upstream,
        );
        self.live
            .set_internal_paths(&prepared.app, internal_paths(&ready.manifest));
        let section = ready.manifest.php_section().unwrap_or_default();
        let declares_live = section.live.is_some();
        let access = section.access;
        if let Ok(rules) = speedyspec_server_gate::AccessRules::compile(&access) {
            self.live.set_rules(&prepared.app, rules);
        }
        self.releases
            .lock()
            .unwrap()
            .insert(prepared.app.clone(), (ready.manifest, ready.dir));
        let handler = Arc::new(ready.handler);
        self.handlers
            .lock()
            .unwrap()
            .insert(prepared.app.clone(), handler.clone());
        let live = declares_live
            .then(|| Arc::new(FastCgiLiveRelay::new(handler.clone())) as Arc<dyn LiveEndpoint>);
        self.live.swap(
            &prepared.app,
            AppHandle::Php {
                endpoint: handler,
                live,
            },
        );
        // A reactivation of the live version (or a runtime switch) replaces its upstream: the old one drains, only
        // once new requests already go to the new one.
        if let Some(old) = replaced {
            old.drain();
        }
    }

    fn retire(&self, app: &AppId, version: &Version) {
        if let Some(upstream) = self
            .pools
            .lock()
            .unwrap()
            .remove(&(app.clone(), version.clone()))
        {
            upstream.drain();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn internal_paths_include_cron_and_internal() {
        let manifest = ReleaseManifest::parse(
            br#"{"app":"admin-api","version":"1.0.0","kind":"php","php":{"health":{"live":"/live","ready":"/ready"},"cron":{"path":"/cron.php"},"internal":["/wp-cron.php","/other"]}}"#,
        )
        .unwrap();
        assert_eq!(
            internal_paths(&manifest),
            ["/cron.php", "/wp-cron.php", "/other"]
        );
    }

    #[test]
    fn health_paths_are_not_internal() {
        let manifest = ReleaseManifest::parse(
            br#"{"app":"admin-api","version":"1.0.0","kind":"php","php":{"health":{"live":"/healthz","ready":"/readyz"},"gate":{"version":1,"site":"/ss-admin-api/v1/gate/site","session":"/ss-admin-api/v1/gate/session","changes":"/ss-admin-api/v1/gate/changes"}}}"#,
        )
        .unwrap();
        assert_eq!(internal_paths(&manifest), ["/ss-admin-api/v1/gate/changes"]);
        // A release that wants a probe private says so.
        let private = ReleaseManifest::parse(
            br#"{"app":"admin-api","version":"1.0.0","kind":"php","php":{"health":{"live":"/healthz","ready":"/readyz"},"internal":["/readyz"]}}"#,
        )
        .unwrap();
        assert_eq!(internal_paths(&private), ["/readyz"]);
    }
}

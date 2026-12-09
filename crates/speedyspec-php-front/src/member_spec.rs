//! A member's worker spec, from its connection (`MemberSpecFactory`, an Abstract Factory), and the sealed form every
//! pool starts its workers from.
//!
//! A member's worker runs the hub's release (`release_dir`, `ini`, contract) in the member's own site directory
//! (`{installations_root}/{uuid}`), with an environment built from scratch: nothing of the hub's but its process
//! allowlist (`PATH`, `TZ`, `LANG`). It builds its own container from that environment exactly as the hub's worker
//! does. Member pools serve the admin API only: the front starts no cron or probe lane for them (it has none).

use std::path::{Path, PathBuf};

use speedyspec_admin_members_contracts::{
    Access, DatabaseConnection, InstallationId, NetworkFacts,
};
use speedyspec_runtime_contract::WorkerSpec;
use speedyspec_secrets_contracts::Secret;
use zeroize::{Zeroize, Zeroizing};

use crate::settings::FrontSettings;
use speedyspec_front_wire::{
    DB_READ_ONLY_ENV, FRONT_KEY_ENV, HUB_INSTALLATION_ID_ENV, MEMBER_ACCESS_ENV,
    MEMBER_ASSERTION_KEY_ENV, MEMBER_NETWORK_ENV,
};
use speedyspec_jws::member_assertion_secret;

use crate::{DEFAULT_REST_PREFIX, FrontError, hex};

/// The parts of the hub's environment a member's worker gets.
const PROCESS_ALLOWLIST: &[&str] = &["PATH", "TZ", "LANG"];
/// The hub's installation id, in the hub's environment.
const INSTALLATION_ID_ENV: &str = "SPEEDYSPEC_INSTALLATION_ID";
/// The REST prefix, in the hub's environment.
const REST_PREFIX_ENV: &str = "SPEEDYSPEC_REST_PREFIX";
/// PHP's default `max_input_vars`. The front leaves a query of more pairs carrying a `rest_route` to the hub
/// (`route`), which is safe only while a member reads at least this many.
const MAX_INPUT_VARS: u64 = 1000;

/// What the front needs to start a member's workers: its connection, revealed password included.
#[derive(Debug)]
pub struct MemberLaunch {
    pub installation: InstallationId,
    /// The member record's revision: a new one drains the running workers.
    pub revision: u64,
    pub database: DatabaseConnection,
    /// The database password. `Secret`'s `Debug` shows only its fingerprint.
    pub password: Secret,
    pub network: Option<NetworkFacts>,
    pub home: String,
    pub site_url: String,
}

/// A worker spec with its secret environment entries held apart: zeroized on drop, never in `Debug` output. The
/// secrets join the environment only in the JSON written on a worker's standard input ([`SealedSpec::to_json`]).
pub struct SealedSpec {
    spec: WorkerSpec,
    secrets: Vec<(String, Zeroizing<String>)>,
}

impl SealedSpec {
    /// `spec` (which must hold no secret) and the secret entries added to its environment.
    pub(crate) fn new(spec: WorkerSpec, secrets: Vec<(String, Zeroizing<String>)>) -> SealedSpec {
        SealedSpec { spec, secrets }
    }

    /// The spec without its secret entries.
    pub fn spec(&self) -> &WorkerSpec {
        &self.spec
    }

    /// Every environment variable's name, the secret ones included.
    pub fn env_keys(&self) -> Vec<&str> {
        self.spec
            .env
            .iter()
            .map(|(key, _)| key.as_str())
            .chain(self.secrets.iter().map(|(key, _)| key.as_str()))
            .collect()
    }

    /// The whole spec, secrets included, as the JSON a worker on `socket` reads on its standard input.
    pub fn to_json(&self, socket: &Path) -> Result<SpecJson, FrontError> {
        let mut spec = self.spec.clone();
        spec.socket = socket.to_path_buf();
        let plain = spec.env.len();
        spec.env.extend(
            self.secrets
                .iter()
                .map(|(key, value)| (key.clone(), value.as_str().to_owned())),
        );
        let json = serde_json::to_string(&spec).map(|json| SpecJson(Zeroizing::new(json)));
        for (_, value) in &mut spec.env[plain..] {
            value.zeroize();
        }
        json.map_err(|_| FrontError::Workers("the worker spec does not serialize".into()))
    }
}

impl std::fmt::Debug for SealedSpec {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let secrets: Vec<&str> = self.secrets.iter().map(|(key, _)| key.as_str()).collect();
        f.debug_struct("SealedSpec")
            .field("spec", &self.spec)
            .field("secrets", &secrets)
            .finish()
    }
}

/// A worker spec as JSON, secrets included: zeroized on drop, never in `Debug` output.
pub struct SpecJson(Zeroizing<String>);

impl SpecJson {
    /// The JSON.
    pub fn reveal(&self) -> &str {
        &self.0
    }
}

impl std::fmt::Debug for SpecJson {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("SpecJson(<redacted>)")
    }
}

/// The hub's spec sealed: its own environment without any `SPEEDYSPEC_FRONT_KEY`, and the front key as the secret.
pub(crate) fn hub_spec(mut spec: WorkerSpec, front_key: &[u8]) -> SealedSpec {
    spec.env.retain(|(key, _)| key != FRONT_KEY_ENV);
    SealedSpec::new(spec, vec![(FRONT_KEY_ENV.to_string(), hex(front_key))])
}

/// The spec of `launch`'s workers (Abstract Factory): the hub's release, the member's site directory, and an
/// environment from the member's connection alone.
///
/// Refused when the member's site directory is not a directory directly under the installations root (a link is
/// refused, wherever it points), when its `wp-content` is not a directory under its own directory, when the hub has no
/// installation id, or when the password is not UTF-8. No error carries the password.
pub fn member_spec(
    hub: &WorkerSpec,
    launch: &MemberLaunch,
    settings: &FrontSettings,
    front_key: &[u8],
) -> Result<SealedSpec, FrontError> {
    let site_dir = site_dir(&settings.installations_root, &launch.installation)?;
    let hub_env = |name: &str| {
        hub.env
            .iter()
            .rev()
            .find(|(key, _)| key == name)
            .map(|(_, value)| value.as_str())
    };
    let hub_id = hub_env(INSTALLATION_ID_ENV)
        .and_then(|id| InstallationId::parse(id).ok())
        .ok_or_else(|| {
            FrontError::Member("the hub has no valid SPEEDYSPEC_INSTALLATION_ID".into())
        })?;
    let password = std::str::from_utf8(launch.password.reveal())
        .map(|password| Zeroizing::new(password.to_owned()))
        .map_err(|_| FrontError::Member("the member's database password is not UTF-8".into()))?;

    let db = &launch.database;
    let mut env: Vec<(String, String)> = PROCESS_ALLOWLIST
        .iter()
        .filter_map(|name| hub_env(name).map(|value| ((*name).to_string(), value.to_string())))
        .collect();
    let mut set = |key: &str, value: &str| env.push((key.to_string(), value.to_string()));
    set("SPEEDYSPEC_APP_ROLE", "admin-api-member");
    set("SPEEDYSPEC_INSTALLATION_ID", &launch.installation.as_str());
    set(
        MEMBER_ACCESS_ENV,
        match db.access {
            Access::ReadWrite => "read-write",
            Access::ReadOnly => "read-only",
        },
    );
    set(HUB_INSTALLATION_ID_ENV, &hub_id.as_str());
    set(
        "SPEEDYSPEC_REST_PREFIX",
        hub_env(REST_PREFIX_ENV).unwrap_or(DEFAULT_REST_PREFIX),
    );
    set("DB_HOST", &db.host);
    set("DB_NAME", &db.database);
    set("DB_USER", &db.user);
    set("DB_CHARSET", db.charset.as_deref().unwrap_or(""));
    set("DB_COLLATE", db.collate.as_deref().unwrap_or(""));
    set("TABLE_PREFIX", &db.table_prefix);
    if db.access == Access::ReadOnly {
        set(DB_READ_ONLY_ENV, "1");
    }
    if let Some(network) = &launch.network {
        let json = serde_json::to_string(network)
            .map_err(|_| FrontError::Member("the member's network does not serialize".into()))?;
        set(MEMBER_NETWORK_ENV, &json);
    }
    // R7: a member's secrets are its own; a key the hub generated would make them unreadable to it. The worker's
    // `SecretsConfig` reads it (`KeyGeneration::Never`): the env key or an existing key file, else no Secrets API.
    set("SPEEDYSPEC_SECRETS_KEY_GENERATE", "never");

    let mut ini = hub.ini.clone();
    let max_input_vars = ini
        .entry("max_input_vars".to_string())
        .or_insert_with(|| MAX_INPUT_VARS.to_string());
    if max_input_vars
        .trim()
        .parse::<u64>()
        .ok()
        .is_none_or(|n| n < MAX_INPUT_VARS)
    {
        *max_input_vars = MAX_INPUT_VARS.to_string();
    }
    let spec = WorkerSpec {
        contract: hub.contract,
        app: format!("member-{}", launch.installation),
        socket: PathBuf::new(),
        release_dir: hub.release_dir.clone(),
        site_dir: Some(site_dir),
        ini,
        bindings: Vec::new(),
        env,
    };
    Ok(SealedSpec::new(
        spec,
        vec![
            ("DB_PASSWORD".to_string(), password),
            // P34: the member's own assertion secret, never the front key, which would let member code mint
            // proofs for the hub and assertions for every other member.
            (
                MEMBER_ASSERTION_KEY_ENV.to_string(),
                hex(member_assertion_secret(front_key, &launch.installation.as_str()).as_slice()),
            ),
        ],
    ))
}

/// `{root}/{installation}`, canonical: a real directory (not a link) directly under the canonical root, whose
/// `wp-content` resolves to a directory under its own directory.
fn site_dir(root: &Path, installation: &InstallationId) -> Result<PathBuf, FrontError> {
    let refused = |why: &str| FrontError::Member(format!("member {installation}: {why}"));
    let root = root
        .canonicalize()
        .map_err(|_| refused("the installations root does not exist"))?;
    let dir = root.join(installation.as_str());
    let meta = std::fs::symlink_metadata(&dir)
        .map_err(|_| refused("its site directory does not exist"))?;
    if !meta.is_dir() {
        return Err(refused(
            "its site directory is not a directory (a link is refused)",
        ));
    }
    let wp_content = dir
        .join("wp-content")
        .canonicalize()
        .map_err(|_| refused("its wp-content does not exist"))?;
    // Under the member's own directory: a wp-content linked into another member's would give it that member's
    // plugins and uploads.
    if !wp_content.is_dir() || !wp_content.starts_with(&dir) {
        return Err(refused(
            "its wp-content is not a directory under its own directory",
        ));
    }
    Ok(dir)
}

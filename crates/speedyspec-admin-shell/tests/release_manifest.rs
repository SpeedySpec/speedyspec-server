//! The admin-api release manifest (`release/admin-api/speedyspec-release.json`, rendered by
//! `scripts/admin-api-manifest.sh`): it parses as speedyspec-server's `ReleaseManifest` (which denies unknown fields),
//! names the gate's endpoints as this crate serves them, migrates at `/ss-admin-api/v1/migrate` when switched to, keeps
//! only `gate/changes` and the migrate path internal, names `/healthz` and `/readyz` as the health probes, pins the
//! runtime of its own version, and declares the live protocol with the first server release that reads `php.live`
//! (0.5.0) as its server requirement.

use std::path::{Path, PathBuf};
use std::process::{Command, ExitStatus, Stdio};
use std::time::{Duration, Instant};

use speedyspec_admin_shell::gate::{
    GATE_CHANGES_PATH, GATE_SESSION_PATH, GATE_SITE_PATH, GATE_VERSION, HEALTHZ_PATH, READYZ_PATH,
    VERSIONZ_PATH,
};
use speedyspec_runtime_contract::live::SUBPROTOCOL;
use speedyspec_server_domain::{AppId, AppKind, MaintenanceScope, ReleaseManifest};

/// The schema migrations' path, which the PHP runtime answers before PHP (`speedyspec-php-runtime`'s `MIGRATE_PATH`).
const MIGRATE_PATH: &str = "/ss-admin-api/v1/migrate";

fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// The template rendered with `version`, as the script renders it.
fn rendered(version: &str) -> String {
    let template =
        std::fs::read_to_string(repo().join("release/admin-api/speedyspec-release.json")).unwrap();
    assert_eq!(
        template.matches('@').count(),
        4,
        "@VERSION@ is the only placeholder, twice"
    );
    template.replace("@VERSION@", version)
}

fn manifest() -> ReleaseManifest {
    serde_json::from_str::<ReleaseManifest>(&rendered("1.2.3")).expect("a release manifest")
}

#[test]
fn template_parses_as_release_manifest() {
    let manifest = manifest();
    assert_eq!(manifest.app.to_string(), "admin-api");
    assert_eq!(manifest.version.to_string(), "1.2.3");
    assert_eq!(manifest.kind, AppKind::Php);
    // The server's own checks pass too.
    ReleaseManifest::parse(rendered("1.2.3").as_bytes()).expect("the server accepts it");
    let php = manifest.php_section().unwrap();
    assert_eq!(
        (php.document_root.as_str(), php.entry.as_str()),
        (".", "index.php")
    );
}

#[test]
fn gate_paths_match_the_constants() {
    let gate = manifest()
        .php_section()
        .unwrap()
        .gate
        .expect("a gate section");
    assert_eq!(gate.version, GATE_VERSION);
    assert_eq!(gate.site, GATE_SITE_PATH);
    assert_eq!(gate.session, GATE_SESSION_PATH);
    assert_eq!(gate.changes, GATE_CHANGES_PATH);
    for path in [&gate.site, &gate.session, &gate.changes] {
        assert!(
            path.starts_with('/') && !path.starts_with("/wp-json/"),
            "{path}"
        );
    }
}

#[test]
fn changes_and_migrate_are_internal() {
    assert_eq!(
        manifest().php_section().unwrap().internal,
        [GATE_CHANGES_PATH, MIGRATE_PATH]
    );
}

#[test]
fn switch_migrates_this_app_only() {
    let switch = manifest()
        .php_section()
        .unwrap()
        .switch_
        .expect("a switch section");
    assert_eq!(switch.migrate, MIGRATE_PATH);
    // The journal is the admin API's alone: only it waits in maintenance while its table is created.
    assert_eq!(switch.maintenance, MaintenanceScope::SelfOnly);
}

#[test]
fn site_session_and_probes_are_not_internal() {
    let internal = manifest().php_section().unwrap().internal;
    for path in [
        GATE_SITE_PATH,
        GATE_SESSION_PATH,
        HEALTHZ_PATH,
        READYZ_PATH,
        VERSIONZ_PATH,
    ] {
        assert!(!internal.iter().any(|p| p == path), "{path} is internal");
    }
}

#[test]
fn health_names_healthz_and_readyz() {
    let health = manifest().php_section().unwrap().health.expect("health");
    assert_eq!(health.live, HEALTHZ_PATH);
    assert_eq!(health.ready, READYZ_PATH);
}

#[test]
fn runtime_pins_the_same_version() {
    let runtime = manifest()
        .php_section()
        .unwrap()
        .runtime
        .expect("a runtime pin");
    assert_eq!(runtime.to_string(), "=1.2.3");
    assert!(runtime.matches(&manifest().version));
}

#[test]
fn live_speaks_the_jsonrpc_protocol() {
    let live = manifest()
        .php_section()
        .unwrap()
        .live
        .expect("a live section");
    assert_eq!(live.protocols, [SUBPROTOCOL]);
}

#[test]
fn requires_the_first_server_that_reads_live() {
    let manifest = manifest();
    let server = &manifest.requires[&AppId::parse("server").unwrap()];
    assert!(server.matches(&semver::Version::new(0, 5, 0)));
    assert!(server.matches(&semver::Version::new(1, 0, 0)));
    assert!(!server.matches(&semver::Version::new(0, 4, 7)));
}

/// Runs the script with `args`, within 60 s.
fn script(args: &[&str]) -> ExitStatus {
    let mut child = Command::new(repo().join("scripts/admin-api-manifest.sh"))
        .args(args)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let started = Instant::now();
    loop {
        if let Some(status) = child.try_wait().unwrap() {
            return status;
        }
        if started.elapsed() > Duration::from_secs(60) {
            child.kill().ok();
            panic!("admin-api-manifest.sh {args:?} did not finish within 60 s");
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[test]
fn script_renders_and_refuses_non_semver() {
    let dir = std::env::temp_dir().join(format!("admin-api-manifest-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let out = dir.join("m.json");
    assert!(script(&["1.2.3", out.to_str().unwrap()]).success());
    assert_eq!(std::fs::read_to_string(&out).unwrap(), rendered("1.2.3"));
    let refused = dir.join("refused.json");
    for version in ["nope", "1.2", "01.2.3", "1.2.3+build", "1.2.3/x", ""] {
        assert!(
            !script(&[version, refused.to_str().unwrap()]).success(),
            "{version:?}"
        );
        assert!(!refused.exists(), "{version:?} wrote a manifest");
    }
    std::fs::remove_dir_all(&dir).ok();
}

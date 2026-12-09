//! `member_spec` (the Abstract Factory of a member's worker spec): its environment is built from the member's
//! connection alone, its site directory is the member's own, and its password shows nowhere but the spec's JSON.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use speedyspec_admin_members_contracts::{
    Access, DatabaseConnection, InstallationId, NetworkFacts,
};
use speedyspec_php_front::{FrontSettings, MemberLaunch, member_spec};
use speedyspec_runtime_contract::{CONTRACT_MAJOR, WorkerSpec};
use speedyspec_secrets_contracts::Secret;
use zeroize::Zeroizing;

const MEMBER: &str = "4b0c7a52-55a4-4a7e-9c1e-1f2d3c4b5a69";
const HUB: &str = "0d6f1e2a-3b4c-4d5e-8f60-718293a4b5c6";
const PASSWORD: &str = "member-db-pa55word-Zq8";
const KEY: [u8; 32] = [0xab; 32];

/// An installations root holding the member's directory with its `wp-content`.
fn root() -> tempfile::TempDir {
    let root = tempfile::tempdir().expect("a temporary directory");
    std::fs::create_dir_all(root.path().join(MEMBER).join("wp-content")).unwrap();
    root
}

fn settings(root: &Path) -> FrontSettings {
    FrontSettings::from_env(&[(
        "SPEEDYSPEC_INSTALLATIONS_ROOT".into(),
        root.display().to_string(),
    )])
    .expect("valid settings")
}

fn hub() -> WorkerSpec {
    let env = [
        ("PATH", "/usr/bin:/bin"),
        ("TZ", "UTC"),
        ("LANG", "C.UTF-8"),
        ("HOME", "/home/hub"),
        ("DB_HOST", "hub-db"),
        ("DB_NAME", "hub"),
        ("DB_USER", "hub"),
        ("DB_PASSWORD", "hub-password"),
        ("DB_CHARSET", "latin1"),
        ("TABLE_PREFIX", "hub_"),
        ("SPEEDYSPEC_SECRETS_KEY", "hub-secrets-key"),
        ("SPEEDYSPEC_APP_ROLE", "admin-api"),
        ("SPEEDYSPEC_INSTALLATION_ID", HUB),
        ("SPEEDYSPEC_REST_PREFIX", "/api/"),
        ("SPEEDYSPEC_FRONT_KEY", "a-key-from-the-server"),
        ("SOMETHING_ELSE", "x"),
    ];
    WorkerSpec {
        contract: CONTRACT_MAJOR,
        app: "hub".into(),
        socket: PathBuf::from("/tmp/hub.sock"),
        release_dir: PathBuf::from("/opt/release"),
        site_dir: Some(PathBuf::from("/srv/hub")),
        ini: BTreeMap::from([("memory_limit".to_string(), "256M".to_string())]),
        bindings: vec![("A\\Port".into(), "A\\Class".into())],
        env: env
            .iter()
            .map(|(k, v)| ((*k).to_string(), (*v).to_string()))
            .collect(),
    }
}

fn launch(access: Access, network: Option<NetworkFacts>) -> MemberLaunch {
    MemberLaunch {
        installation: InstallationId::parse(MEMBER).unwrap(),
        revision: 3,
        database: DatabaseConnection {
            host: "member-db:3306".into(),
            database: "member".into(),
            user: "member_user".into(),
            table_prefix: "m_".into(),
            charset: Some("utf8mb4".into()),
            collate: None,
            access,
        },
        password: Secret::new(
            Zeroizing::new(PASSWORD.as_bytes().to_vec()),
            "0123456789abcdef".into(),
        ),
        network,
        home: "https://member.example".into(),
        site_url: "https://member.example".into(),
    }
}

/// The spec's environment as the worker reads it: the JSON written on its standard input.
fn worker_env(json: &str) -> Vec<(String, String)> {
    let spec: WorkerSpec = serde_json::from_str(json).expect("a worker spec");
    spec.env
}

fn value<'a>(env: &'a [(String, String)], key: &str) -> Option<&'a str> {
    env.iter().find(|(k, _)| k == key).map(|(_, v)| v.as_str())
}

#[test]
fn the_environment_is_exactly_the_members_and_nothing_of_the_hubs() {
    let root = root();
    let sealed = member_spec(
        &hub(),
        &launch(Access::ReadWrite, None),
        &settings(root.path()),
        &KEY,
    )
    .expect("a member spec");
    let json = sealed.to_json(Path::new("/tmp/m.sock")).unwrap();
    let env = worker_env(json.reveal());
    let keys: BTreeSet<&str> = env.iter().map(|(k, _)| k.as_str()).collect();
    let expected: BTreeSet<&str> = [
        "PATH",
        "TZ",
        "LANG",
        "SPEEDYSPEC_APP_ROLE",
        "SPEEDYSPEC_INSTALLATION_ID",
        "SPEEDYSPEC_MEMBER_ACCESS",
        "SPEEDYSPEC_MEMBER_ASSERTION_KEY",
        "SPEEDYSPEC_HUB_INSTALLATION_ID",
        "SPEEDYSPEC_REST_PREFIX",
        "DB_HOST",
        "DB_NAME",
        "DB_USER",
        "DB_PASSWORD",
        "DB_CHARSET",
        "DB_COLLATE",
        "TABLE_PREFIX",
        "SPEEDYSPEC_SECRETS_KEY_GENERATE",
    ]
    .into_iter()
    .collect();
    assert_eq!(keys, expected);
    assert_eq!(env.len(), expected.len(), "no key twice: {env:?}");
    assert_eq!(
        sealed.env_keys().into_iter().collect::<BTreeSet<_>>(),
        expected
    );

    // P34: the member's own assertion secret, never the front key.
    let member_key: String = speedyspec_jws::member_assertion_secret(&KEY, MEMBER)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    assert_ne!(member_key, "ab".repeat(32));
    assert!(
        !json.reveal().contains(&"ab".repeat(32)),
        "the worker's spec holds the front key"
    );
    for (key, want) in [
        ("PATH", "/usr/bin:/bin"),
        ("TZ", "UTC"),
        ("LANG", "C.UTF-8"),
        ("SPEEDYSPEC_APP_ROLE", "admin-api-member"),
        ("SPEEDYSPEC_INSTALLATION_ID", MEMBER),
        ("SPEEDYSPEC_MEMBER_ACCESS", "read-write"),
        ("SPEEDYSPEC_MEMBER_ASSERTION_KEY", &member_key),
        ("SPEEDYSPEC_HUB_INSTALLATION_ID", HUB),
        ("SPEEDYSPEC_REST_PREFIX", "/api/"),
        ("DB_HOST", "member-db:3306"),
        ("DB_NAME", "member"),
        ("DB_USER", "member_user"),
        ("DB_PASSWORD", PASSWORD),
        ("DB_CHARSET", "utf8mb4"),
        ("DB_COLLATE", ""),
        ("TABLE_PREFIX", "m_"),
        ("SPEEDYSPEC_SECRETS_KEY_GENERATE", "never"),
    ] {
        assert_eq!(value(&env, key), Some(want), "{key}");
    }
}

#[test]
fn the_release_ini_and_contract_are_the_hubs_and_nothing_is_bound() {
    let root = root();
    let sealed = member_spec(
        &hub(),
        &launch(Access::ReadWrite, None),
        &settings(root.path()),
        &KEY,
    )
    .unwrap();
    let spec = sealed.spec();
    assert_eq!(spec.contract, CONTRACT_MAJOR);
    assert_eq!(spec.release_dir, PathBuf::from("/opt/release"));
    assert_eq!(
        spec.ini.get("memory_limit").map(String::as_str),
        Some("256M")
    );
    assert!(spec.bindings.is_empty());
    let canonical_root = root.path().canonicalize().unwrap();
    assert_eq!(spec.site_dir, Some(canonical_root.join(MEMBER)));
    // The non-secret part holds neither secret.
    assert!(value(&spec.env, "DB_PASSWORD").is_none());
    assert!(value(&spec.env, "SPEEDYSPEC_FRONT_KEY").is_none());
    assert!(value(&spec.env, "SPEEDYSPEC_MEMBER_ASSERTION_KEY").is_none());
}

#[test]
fn a_read_only_connection_adds_the_read_only_database_flag() {
    let root = root();
    let sealed = member_spec(
        &hub(),
        &launch(Access::ReadOnly, None),
        &settings(root.path()),
        &KEY,
    )
    .unwrap();
    let json = sealed.to_json(Path::new("/tmp/m.sock")).unwrap();
    let env = worker_env(json.reveal());
    assert_eq!(value(&env, "SPEEDYSPEC_DB_READ_ONLY"), Some("1"));
    assert_eq!(value(&env, "SPEEDYSPEC_MEMBER_ACCESS"), Some("read-only"));

    let read_write = member_spec(
        &hub(),
        &launch(Access::ReadWrite, None),
        &settings(root.path()),
        &KEY,
    )
    .unwrap();
    assert!(!read_write.env_keys().contains(&"SPEEDYSPEC_DB_READ_ONLY"));
}

#[test]
fn a_network_adds_its_facts_as_json() {
    let root = root();
    let facts = NetworkFacts {
        subdomain_install: true,
        domain: "net.example".into(),
        path: "/".into(),
        site_id: 1,
        blog_id: 1,
    };
    let sealed = member_spec(
        &hub(),
        &launch(Access::ReadWrite, Some(facts.clone())),
        &settings(root.path()),
        &KEY,
    )
    .unwrap();
    let json = sealed.to_json(Path::new("/tmp/m.sock")).unwrap();
    let env = worker_env(json.reveal());
    let shown: NetworkFacts =
        serde_json::from_str(value(&env, "SPEEDYSPEC_MEMBER_NETWORK").expect("the network"))
            .unwrap();
    assert_eq!(shown, facts);
}

#[test]
fn the_password_shows_in_no_debug_output() {
    let root = root();
    let sealed = member_spec(
        &hub(),
        &launch(Access::ReadWrite, None),
        &settings(root.path()),
        &KEY,
    )
    .unwrap();
    let key_hex = "ab".repeat(32);
    let json = sealed.to_json(Path::new("/tmp/m.sock")).unwrap();
    assert!(json.reveal().contains(PASSWORD), "the worker gets it");
    for shown in [
        format!("{sealed:?}"),
        format!("{json:?}"),
        format!("{:?}", launch(Access::ReadWrite, None)),
    ] {
        assert!(!shown.contains(PASSWORD), "{shown}");
        assert!(!shown.contains(&key_hex), "{shown}");
    }
}

#[test]
fn a_site_directory_linked_outside_the_root_is_refused() {
    let root = tempfile::tempdir().unwrap();
    let elsewhere = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(elsewhere.path().join("wp-content")).unwrap();
    std::os::unix::fs::symlink(elsewhere.path(), root.path().join(MEMBER)).unwrap();
    let err = member_spec(
        &hub(),
        &launch(Access::ReadWrite, None),
        &settings(root.path()),
        &KEY,
    )
    .unwrap_err();
    assert!(!err.to_string().contains(PASSWORD));
}

#[test]
fn a_site_directory_linked_to_another_inside_the_root_is_refused() {
    let root = tempfile::tempdir().unwrap();
    let other = root.path().join("9e9e9e9e-55a4-4a7e-9c1e-1f2d3c4b5a69");
    std::fs::create_dir_all(other.join("wp-content")).unwrap();
    std::os::unix::fs::symlink(&other, root.path().join(MEMBER)).unwrap();
    assert!(
        member_spec(
            &hub(),
            &launch(Access::ReadWrite, None),
            &settings(root.path()),
            &KEY
        )
        .is_err()
    );
}

#[test]
fn a_missing_site_directory_or_wp_content_is_refused() {
    let root = tempfile::tempdir().unwrap();
    let try_spec = || {
        member_spec(
            &hub(),
            &launch(Access::ReadWrite, None),
            &settings(root.path()),
            &KEY,
        )
    };
    assert!(try_spec().is_err(), "no directory");
    std::fs::create_dir(root.path().join(MEMBER)).unwrap();
    assert!(try_spec().is_err(), "no wp-content");
    std::fs::write(root.path().join(MEMBER).join("wp-content"), b"").unwrap();
    assert!(try_spec().is_err(), "wp-content is a file");
}

#[test]
fn a_wp_content_linked_outside_the_root_is_refused() {
    let root = tempfile::tempdir().unwrap();
    let elsewhere = tempfile::tempdir().unwrap();
    std::fs::create_dir(root.path().join(MEMBER)).unwrap();
    std::os::unix::fs::symlink(
        elsewhere.path(),
        root.path().join(MEMBER).join("wp-content"),
    )
    .unwrap();
    assert!(
        member_spec(
            &hub(),
            &launch(Access::ReadWrite, None),
            &settings(root.path()),
            &KEY
        )
        .is_err()
    );
}

#[test]
fn a_wp_content_linked_into_another_members_directory_is_refused() {
    let root = tempfile::tempdir().unwrap();
    let other = root.path().join("9e9e9e9e-55a4-4a7e-9c1e-1f2d3c4b5a69");
    std::fs::create_dir_all(other.join("wp-content")).unwrap();
    std::fs::create_dir(root.path().join(MEMBER)).unwrap();
    std::os::unix::fs::symlink(
        other.join("wp-content"),
        root.path().join(MEMBER).join("wp-content"),
    )
    .unwrap();
    assert!(
        member_spec(
            &hub(),
            &launch(Access::ReadWrite, None),
            &settings(root.path()),
            &KEY
        )
        .is_err()
    );
}

#[test]
fn a_hub_without_an_installation_id_launches_no_member() {
    let root = root();
    let mut hub = hub();
    hub.env.retain(|(k, _)| k != "SPEEDYSPEC_INSTALLATION_ID");
    assert!(
        member_spec(
            &hub,
            &launch(Access::ReadWrite, None),
            &settings(root.path()),
            &KEY
        )
        .is_err()
    );
}

#[test]
fn the_rest_prefix_defaults_when_the_hub_sets_none() {
    let root = root();
    let mut hub = hub();
    hub.env.retain(|(k, _)| k != "SPEEDYSPEC_REST_PREFIX");
    let sealed = member_spec(
        &hub,
        &launch(Access::ReadWrite, None),
        &settings(root.path()),
        &KEY,
    )
    .unwrap();
    assert_eq!(
        value(&sealed.spec().env, "SPEEDYSPEC_REST_PREFIX"),
        Some("/wp-json/")
    );
}

#[test]
fn a_member_reads_at_least_phps_default_max_input_vars() {
    // The front leaves a query of over 1000 pairs to the hub (route.rs); a member reading fewer would miss a
    // rest_route the front saw. Unset, it is set, so no php.ini the runtime loads can lower it.
    let root = root();
    for (hub_value, member_value) in [
        (None, Some("1000")),
        (Some("200"), Some("1000")),
        (Some("lots"), Some("1000")),
        (Some("1000"), Some("1000")),
        (Some("5000"), Some("5000")),
    ] {
        let mut hub = hub();
        if let Some(v) = hub_value {
            hub.ini.insert("max_input_vars".into(), v.into());
        }
        let sealed = member_spec(
            &hub,
            &launch(Access::ReadWrite, None),
            &settings(root.path()),
            &KEY,
        )
        .unwrap();
        assert_eq!(
            sealed.spec().ini.get("max_input_vars").map(String::as_str),
            member_value,
            "hub {hub_value:?}"
        );
    }
}

#[test]
fn a_member_worker_never_holds_the_front_key() {
    // P34: whatever the hub's environment holds, a member's worker gets only its own derived secret.
    let root = root();
    for access in [Access::ReadWrite, Access::ReadOnly] {
        let sealed =
            member_spec(&hub(), &launch(access, None), &settings(root.path()), &KEY).unwrap();
        let json = sealed.to_json(Path::new("/tmp/m.sock")).unwrap();
        let root_hex = "ab".repeat(32);
        assert!(!json.reveal().contains(&root_hex));
        assert!(!json.reveal().contains("a-key-from-the-server"));
        let env = worker_env(json.reveal());
        assert!(value(&env, "SPEEDYSPEC_FRONT_KEY").is_none());
        let own = value(&env, "SPEEDYSPEC_MEMBER_ASSERTION_KEY").expect("its own secret");
        assert_eq!(own.len(), 64);
        assert_ne!(own, root_hex);
    }
}

//! The Secrets API over Vault/OpenBao through the worker: KV storage, the Transit keyring, both together, Vault
//! down, and a configuration that refuses the boot. The Vault tests skip when `SPEEDYSPEC_TEST_VAULT_ADDR` is unset
//! (the root token is `SPEEDYSPEC_TEST_VAULT_TOKEN`, `root` by default); each provisions its own KV prefix, Transit
//! key, policy and AppRole, so they never share state.

mod support;

use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use speedyspec_secrets_vault::client::{Method, VaultClient, VaultRequest};
use speedyspec_secrets_vault::config::VaultConfig;
use speedyspec_secrets_vault::transport::UreqTransport;
use support::{mysql_env, spawn};

const LOCAL_KEY: &str = "AAECAwQFBgcICQoLDA0ODxAREhMUFRYXGBkaGxwdHh8=";

fn fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures")
        .join(name)
}

fn unique(prefix: &str) -> String {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    format!("{prefix}-{}-{nanos}", std::process::id())
}

/// The test Vault as root, with helpers to provision and inspect it.
struct Vault {
    addr: String,
    client: VaultClient,
}

impl Vault {
    fn connect() -> Option<Vault> {
        let addr = std::env::var("SPEEDYSPEC_TEST_VAULT_ADDR")
            .ok()
            .filter(|v| !v.is_empty())?;
        let token =
            std::env::var("SPEEDYSPEC_TEST_VAULT_TOKEN").unwrap_or_else(|_| "root".to_owned());
        let vars = [
            ("SPEEDYSPEC_SECRETS_VAULT_ADDR", addr.clone()),
            ("SPEEDYSPEC_SECRETS_VAULT_TOKEN", token),
        ];
        let config =
            VaultConfig::from_env(&|n| vars.iter().find(|(k, _)| *k == n).map(|(_, v)| v.clone()))
                .unwrap();
        let client = VaultClient::new(&config, Rc::new(UreqTransport::new(&config).unwrap()));
        Some(Vault { addr, client })
    }

    fn post(&self, path: &str, body: serde_json::Value) -> Option<serde_json::Value> {
        let r = self.client.call(VaultRequest::post(path, &body)).unwrap()?;
        Some(if r.body.is_empty() {
            serde_json::Value::Null
        } else {
            r.json().unwrap()
        })
    }

    fn get(&self, path: &str) -> Option<serde_json::Value> {
        let r = self
            .client
            .call(VaultRequest::new(Method::Get, path, None))
            .unwrap()?;
        Some(r.json().unwrap())
    }

    /// A derived Transit key, a KV prefix, and an AppRole whose policy can only use them: `update` on Transit
    /// (never `create`, so it can't make keys), and the KV prefix.
    fn provision(&self) -> Provisioned {
        let _ = self.post(
            "sys/mounts/transit",
            serde_json::json!({ "type": "transit" }),
        );
        let _ = self.post("sys/auth/approle", serde_json::json!({ "type": "approle" }));
        let key = unique("speedyspec-e2e");
        let prefix = unique("speedyspec-e2e");
        self.post(
            &format!("transit/keys/{key}"),
            serde_json::json!({ "derived": true }),
        );
        let policy = format!(
            r#"path "secret/data/{prefix}/*" {{ capabilities = ["create", "read", "update", "delete"] }}
path "secret/metadata/{prefix}/*" {{ capabilities = ["read", "list", "delete"] }}
path "transit/encrypt/{key}" {{ capabilities = ["update"] }}
path "transit/decrypt/{key}" {{ capabilities = ["update"] }}
path "transit/rewrap/{key}" {{ capabilities = ["update"] }}
path "transit/hmac/{key}/*" {{ capabilities = ["update"] }}"#
        );
        self.post(
            &format!("sys/policies/acl/{key}"),
            serde_json::json!({ "policy": policy }),
        );
        self.post(
            &format!("auth/approle/role/{key}"),
            serde_json::json!({ "token_policies": [key], "token_ttl": "10m" }),
        );
        let role_id = self
            .get(&format!("auth/approle/role/{key}/role-id"))
            .unwrap()["data"]["role_id"]
            .as_str()
            .unwrap()
            .to_owned();
        let secret_id = self
            .post(
                &format!("auth/approle/role/{key}/secret-id"),
                serde_json::json!({}),
            )
            .unwrap()["data"]["secret_id"]
            .as_str()
            .unwrap()
            .to_owned();
        Provisioned {
            key,
            prefix,
            role_id,
            secret_id,
        }
    }
}

struct Provisioned {
    key: String,
    prefix: String,
    role_id: String,
    secret_id: String,
}

impl Provisioned {
    fn env(&self, vault: &Vault, storage: &str, keyring: &str) -> Vec<(String, String)> {
        vec![
            ("SPEEDYSPEC_SECRETS_STORAGE".into(), storage.into()),
            ("SPEEDYSPEC_SECRETS_KEYRING".into(), keyring.into()),
            ("SPEEDYSPEC_SECRETS_VAULT_ADDR".into(), vault.addr.clone()),
            ("SPEEDYSPEC_SECRETS_VAULT_AUTH".into(), "approle".into()),
            (
                "SPEEDYSPEC_SECRETS_VAULT_ROLE_ID".into(),
                self.role_id.clone(),
            ),
            (
                "SPEEDYSPEC_SECRETS_VAULT_SECRET_ID".into(),
                self.secret_id.clone(),
            ),
            (
                "SPEEDYSPEC_SECRETS_VAULT_KV_PREFIX".into(),
                self.prefix.clone(),
            ),
            (
                "SPEEDYSPEC_SECRETS_VAULT_TRANSIT_KEY".into(),
                self.key.clone(),
            ),
        ]
    }
}

/// One request to the fixture.
async fn step(worker: &support::Worker, query: &str) -> String {
    let app = fixture("secrets-vault-app");
    let answer = worker
        .get_with(&app.join("index.php"), "/", &[("QUERY_STRING", query)])
        .await;
    answer.body().to_owned()
}

fn skip() {
    println!("skip: SPEEDYSPEC_TEST_VAULT_ADDR is not set");
}

#[tokio::test(flavor = "current_thread")]
async fn worker_serves_secrets_from_vault_kv_and_transit() {
    let Some(vault) = Vault::connect() else {
        return skip();
    };
    let p = vault.provision();
    let dir = tempfile::tempdir().unwrap();
    let site = dir.path().join("site");
    std::fs::create_dir_all(&site).unwrap();
    let mut worker = spawn(
        dir.path(),
        &fixture("secrets-vault-app"),
        Some(&site),
        &p.env(&vault, "vault", "vault-transit"),
    );
    worker.ready().await;
    assert_eq!(step(&worker, "step=set").await, "true");
    assert_eq!(step(&worker, "step=get").await, "vault-plaintext");

    let stored = vault
        .get(&format!("secret/data/{}/1/1/vault.e2e", p.prefix))
        .unwrap()
        .to_string();
    assert!(!stored.contains("vault-plaintext"), "{stored}");
    assert!(
        !site.join("secrets/master.key").exists(),
        "Transit needs no key file"
    );

    assert_eq!(step(&worker, "step=delete").await, "true");
    assert_eq!(step(&worker, "step=get").await, "null");
    worker.child.kill().unwrap();
    worker.child.wait().unwrap();
    let stderr = worker.stderr_text();
    assert!(!stderr.contains(&p.secret_id), "the secret id was logged");
}

#[tokio::test(flavor = "current_thread")]
async fn vault_kv_with_local_keyring() {
    let Some(vault) = Vault::connect() else {
        return skip();
    };
    let p = vault.provision();
    let dir = tempfile::tempdir().unwrap();
    let mut env = p.env(&vault, "vault", "local");
    env.push(("SPEEDYSPEC_SECRETS_KEY".into(), LOCAL_KEY.into()));
    let mut worker = spawn(dir.path(), &fixture("secrets-vault-app"), None, &env);
    worker.ready().await;
    assert_eq!(step(&worker, "step=set&value=local-wrapped").await, "true");
    assert_eq!(step(&worker, "step=get").await, "local-wrapped");
    let stored = vault
        .get(&format!("secret/data/{}/1/1/vault.e2e", p.prefix))
        .unwrap()
        .to_string();
    assert!(!stored.contains("local-wrapped"), "{stored}");
    worker.child.kill().unwrap();
}

#[tokio::test(flavor = "current_thread")]
async fn options_with_transit_keyring() {
    let Some(vault) = Vault::connect() else {
        return skip();
    };
    let Some(mut env) = mysql_env("secretsvault_") else {
        println!("skip: SPEEDYSPEC_TEST_MYSQL_URL is not set");
        return;
    };
    let p = vault.provision();
    env.extend(p.env(&vault, "options", "vault-transit"));
    let dir = tempfile::tempdir().unwrap();
    let mut worker = spawn(dir.path(), &fixture("secrets-vault-app"), None, &env);
    worker.ready().await;
    let name = unique("e2e").replace('-', ".");
    let name = format!("name={name}");
    assert_eq!(
        step(&worker, &format!("step=set&value=in-options&{name}")).await,
        "true"
    );
    assert_eq!(
        step(&worker, &format!("step=get&{name}")).await,
        "in-options"
    );
    assert_eq!(step(&worker, &format!("step=delete&{name}")).await, "true");
    worker.child.kill().unwrap();
}

#[tokio::test(flavor = "current_thread")]
async fn vault_down_is_secrets_unavailable() {
    let closed = {
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        l.local_addr().unwrap().port()
    };
    let env: Vec<(String, String)> = vec![
        ("SPEEDYSPEC_SECRETS_STORAGE".into(), "vault".into()),
        ("SPEEDYSPEC_SECRETS_KEYRING".into(), "vault-transit".into()),
        (
            "SPEEDYSPEC_SECRETS_VAULT_ADDR".into(),
            format!("http://127.0.0.1:{closed}"),
        ),
        (
            "SPEEDYSPEC_SECRETS_VAULT_TOKEN".into(),
            "s3cr3t-token".into(),
        ),
        ("SPEEDYSPEC_SECRETS_VAULT_TIMEOUT_MS".into(), "300".into()),
    ];
    let dir = tempfile::tempdir().unwrap();
    let mut worker = spawn(dir.path(), &fixture("secrets-vault-app"), None, &env);
    worker.ready().await;
    let started = Instant::now();
    assert_eq!(step(&worker, "step=get").await, "error:secrets_unavailable");
    assert_eq!(step(&worker, "step=set").await, "error:secrets_unavailable");
    assert!(
        started.elapsed() < Duration::from_secs(4),
        "{:?}",
        started.elapsed()
    );
    worker.child.kill().unwrap();
    worker.child.wait().unwrap();
    assert!(!worker.stderr_text().contains("s3cr3t-token"));
}

#[tokio::test(flavor = "current_thread")]
async fn bad_vault_config_refuses_boot() {
    let env: Vec<(String, String)> = vec![
        ("SPEEDYSPEC_SECRETS_STORAGE".into(), "vault".into()),
        (
            "SPEEDYSPEC_SECRETS_VAULT_TOKEN".into(),
            "s3cr3t-token".into(),
        ),
        // Neither SPEEDYSPEC_SECRETS_VAULT_ADDR nor VAULT_ADDR.
        ("VAULT_ADDR".into(), String::new()),
    ];
    let dir = tempfile::tempdir().unwrap();
    let mut worker = spawn(dir.path(), &fixture("secrets-vault-app"), None, &env);
    let started = Instant::now();
    let status = loop {
        if let Some(status) = worker.child.try_wait().unwrap() {
            break status;
        }
        if started.elapsed() > Duration::from_secs(20) {
            worker.child.kill().unwrap();
            panic!(
                "the worker booted with no Vault address: {}",
                worker.stderr_text()
            );
        }
        std::thread::sleep(Duration::from_millis(50));
    };
    assert!(!status.success());
    let stderr = worker.stderr_text();
    assert!(stderr.contains("SPEEDYSPEC_SECRETS_VAULT_ADDR"), "{stderr}");
    assert!(!stderr.contains("s3cr3t-token"), "{stderr}");
}

#[tokio::test(flavor = "current_thread")]
async fn rotate_master_key_uses_transit_rewrap() {
    let Some(vault) = Vault::connect() else {
        return skip();
    };
    let p = vault.provision();
    let dir = tempfile::tempdir().unwrap();
    let mut worker = spawn(
        dir.path(),
        &fixture("secrets-vault-app"),
        None,
        &p.env(&vault, "vault", "vault-transit"),
    );
    worker.ready().await;
    assert_eq!(
        step(&worker, "step=set&value=before-rotation").await,
        "true"
    );
    vault.post(
        &format!("transit/keys/{}/rotate", p.key),
        serde_json::json!({}),
    );
    assert_eq!(step(&worker, "step=rotate").await, "rotated=1,failed=0");
    assert_eq!(step(&worker, "step=get").await, "before-rotation");
    assert_eq!(step(&worker, "step=rotate").await, "rotated=0,failed=0");

    let stored = vault
        .get(&format!("secret/data/{}/1/1/vault.e2e", p.prefix))
        .unwrap();
    let record = stored["data"]["data"]["record"].as_str().unwrap();
    let bytes = base64_decode(record);
    assert!(
        bytes.windows(9).any(|w| w == b"vault:v2:"),
        "the data key is wrapped under v2"
    );
    worker.child.kill().unwrap();
}

fn base64_decode(s: &str) -> Vec<u8> {
    use base64::Engine as _;
    base64::engine::general_purpose::STANDARD.decode(s).unwrap()
}

//! Shared test helpers: a fake-backed client, and a real one when `SPEEDYSPEC_TEST_VAULT_ADDR` is set.
#![allow(dead_code)]

use std::rc::Rc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use speedyspec_secrets_contracts::{SealedRecord, SealedSecret, WrappedKey, Zeroizing};
use speedyspec_secrets_vault::client::{Method, VaultClient, VaultRequest};
use speedyspec_secrets_vault::config::{VaultAuth, VaultConfig};
use speedyspec_secrets_vault::testing::FakeTransport;
use speedyspec_secrets_vault::transport::UreqTransport;

pub fn config(addr: &str, token: &str) -> VaultConfig {
    let vars = [
        ("SPEEDYSPEC_SECRETS_VAULT_ADDR", addr.to_owned()),
        ("SPEEDYSPEC_SECRETS_VAULT_TOKEN", token.to_owned()),
    ];
    VaultConfig::from_env(&|name| {
        vars.iter()
            .find(|(k, _)| *k == name)
            .map(|(_, v)| v.clone())
    })
    .unwrap()
}

/// A client over a fresh fake transport.
pub fn fake_client() -> (Rc<FakeTransport>, Rc<VaultClient>) {
    let fake = Rc::new(FakeTransport::new());
    let client = Rc::new(VaultClient::new(
        &config("https://vault:8200", "t"),
        fake.clone(),
    ));
    (fake, client)
}

/// The test Vault, or `None` (the test prints "skip") when `SPEEDYSPEC_TEST_VAULT_ADDR` is unset.
pub fn real() -> Option<VaultConfig> {
    let addr = std::env::var("SPEEDYSPEC_TEST_VAULT_ADDR")
        .ok()
        .filter(|v| !v.is_empty());
    let Some(addr) = addr else {
        eprintln!("skip: SPEEDYSPEC_TEST_VAULT_ADDR is unset");
        return None;
    };
    let token = std::env::var("SPEEDYSPEC_TEST_VAULT_TOKEN").unwrap_or_else(|_| "root".to_owned());
    let mut c = config(&addr, &token);
    c.timeout = Duration::from_secs(10);
    Some(c)
}

pub fn real_client(config: &VaultConfig) -> Rc<VaultClient> {
    Rc::new(VaultClient::new(
        config,
        Rc::new(UreqTransport::new(config).unwrap()),
    ))
}

/// A name no other test run uses.
pub fn unique(prefix: &str) -> String {
    static COUNT: AtomicU32 = AtomicU32::new(0);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    format!(
        "{prefix}-{}-{nanos}-{}",
        std::process::id(),
        COUNT.fetch_add(1, Ordering::Relaxed)
    )
}

/// Sends `req` with the root token, outside the adapters (setup and inspection).
pub fn admin(config: &VaultConfig, req: VaultRequest) -> Option<serde_json::Value> {
    real_client(config).call(req).unwrap().map(|r| {
        if r.body.is_empty() {
            serde_json::Value::Null
        } else {
            r.json().unwrap()
        }
    })
}

pub fn admin_post(
    config: &VaultConfig,
    path: &str,
    body: serde_json::Value,
) -> Option<serde_json::Value> {
    admin(config, VaultRequest::post(path, &body))
}

pub fn admin_get(config: &VaultConfig, path: &str) -> Option<serde_json::Value> {
    admin(config, VaultRequest::new(Method::Get, path, None))
}

/// A record whose `created_at` carries `n`, so tests can count writes.
pub fn record(n: i64, ciphertext: &[u8]) -> SealedRecord {
    SealedRecord::new(
        SealedSecret::new(
            1,
            WrappedKey::new("local", "k1", vec![7; 40]),
            vec![1; 24],
            ciphertext.to_vec(),
            n,
            "0123456789abcdef",
        ),
        None,
    )
}

pub fn token(t: &str) -> VaultAuth {
    VaultAuth::Token(Zeroizing::new(t.to_owned()))
}

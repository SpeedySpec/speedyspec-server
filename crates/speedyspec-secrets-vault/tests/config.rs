//! `VaultConfig::from_env`: every setting from the environment, the standard `VAULT_*` fallbacks, and errors that
//! name the variable but never repeat a value.

use std::collections::HashMap;
use std::path::PathBuf;
use std::time::Duration;

use speedyspec_secrets_contracts::SecretsError;
use speedyspec_secrets_vault::config::{VaultAuth, VaultConfig};

fn config(vars: &[(&str, &str)]) -> Result<VaultConfig, SecretsError> {
    let map: HashMap<String, String> = vars
        .iter()
        .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
        .collect();
    VaultConfig::from_env(&|name| map.get(name).cloned())
}

fn invalid_message(result: Result<VaultConfig, SecretsError>) -> String {
    match result {
        Err(SecretsError::Invalid(message)) => message,
        other => panic!("expected Invalid, got {other:?}"),
    }
}

#[test]
fn defaults() {
    let c = config(&[
        ("SPEEDYSPEC_SECRETS_VAULT_ADDR", "https://vault:8200"),
        ("SPEEDYSPEC_SECRETS_VAULT_TOKEN", "t"),
    ])
    .unwrap();
    assert_eq!(c.addr, "https://vault:8200");
    assert!(matches!(&c.auth, VaultAuth::Token(t) if t.as_str() == "t"));
    assert_eq!(c.kv_mount, "secret");
    assert_eq!(c.kv_prefix, "speedyspec");
    assert_eq!(c.transit_mount, "transit");
    assert_eq!(c.transit_key, "speedyspec");
    assert_eq!(c.timeout, Duration::from_secs(5));
    assert_eq!(c.namespace, None);
    assert_eq!(c.cacert, None);
}

#[test]
fn standard_fallbacks() {
    let c = config(&[
        ("VAULT_ADDR", "https://fallback:8200"),
        ("VAULT_TOKEN", "ft"),
        ("VAULT_NAMESPACE", "ns"),
        ("VAULT_CACERT", "/etc/ca.pem"),
    ])
    .unwrap();
    assert_eq!(c.addr, "https://fallback:8200");
    assert!(matches!(&c.auth, VaultAuth::Token(t) if t.as_str() == "ft"));
    assert_eq!(c.namespace.as_deref(), Some("ns"));
    assert_eq!(c.cacert, Some(PathBuf::from("/etc/ca.pem")));

    let c = config(&[
        ("VAULT_ADDR", "https://fallback:8200"),
        ("SPEEDYSPEC_SECRETS_VAULT_ADDR", "https://own:8200"),
        ("VAULT_TOKEN", "ft"),
        ("SPEEDYSPEC_SECRETS_VAULT_TOKEN", "own"),
    ])
    .unwrap();
    assert_eq!(c.addr, "https://own:8200");
    assert!(matches!(&c.auth, VaultAuth::Token(t) if t.as_str() == "own"));
}

#[test]
fn empty_means_default() {
    let c = config(&[
        ("SPEEDYSPEC_SECRETS_VAULT_ADDR", "https://vault:8200"),
        ("SPEEDYSPEC_SECRETS_VAULT_TOKEN", "t"),
        ("SPEEDYSPEC_SECRETS_VAULT_KV_MOUNT", ""),
        ("SPEEDYSPEC_SECRETS_VAULT_AUTH", ""),
    ])
    .unwrap();
    assert_eq!(c.kv_mount, "secret");
    assert!(matches!(c.auth, VaultAuth::Token(_)));
}

#[test]
fn missing_addr_names_the_variable() {
    let m = invalid_message(config(&[("SPEEDYSPEC_SECRETS_VAULT_TOKEN", "t")]));
    assert!(m.contains("SPEEDYSPEC_SECRETS_VAULT_ADDR"), "{m}");
}

#[test]
fn each_auth_names_its_missing_variable() {
    let addr = ("SPEEDYSPEC_SECRETS_VAULT_ADDR", "https://vault:8200");
    let m = invalid_message(config(&[addr]));
    assert!(m.contains("SPEEDYSPEC_SECRETS_VAULT_TOKEN"), "{m}");

    let m = invalid_message(config(&[
        addr,
        ("SPEEDYSPEC_SECRETS_VAULT_AUTH", "approle"),
    ]));
    assert!(m.contains("SPEEDYSPEC_SECRETS_VAULT_ROLE_ID"), "{m}");
    let m = invalid_message(config(&[
        addr,
        ("SPEEDYSPEC_SECRETS_VAULT_AUTH", "approle"),
        ("SPEEDYSPEC_SECRETS_VAULT_ROLE_ID", "r"),
    ]));
    assert!(m.contains("SPEEDYSPEC_SECRETS_VAULT_SECRET_ID"), "{m}");

    let m = invalid_message(config(&[
        addr,
        ("SPEEDYSPEC_SECRETS_VAULT_AUTH", "kubernetes"),
    ]));
    assert!(m.contains("SPEEDYSPEC_SECRETS_VAULT_K8S_ROLE"), "{m}");
}

#[test]
fn auth_mounts_default_and_override() {
    let addr = ("SPEEDYSPEC_SECRETS_VAULT_ADDR", "https://vault:8200");
    let c = config(&[
        addr,
        ("SPEEDYSPEC_SECRETS_VAULT_AUTH", "approle"),
        ("SPEEDYSPEC_SECRETS_VAULT_ROLE_ID", "r"),
        ("SPEEDYSPEC_SECRETS_VAULT_SECRET_ID", "s"),
    ])
    .unwrap();
    assert!(
        matches!(&c.auth, VaultAuth::AppRole { mount, role_id, .. } if mount == "approle" && role_id == "r")
    );

    let c = config(&[
        addr,
        ("SPEEDYSPEC_SECRETS_VAULT_AUTH", "kubernetes"),
        ("SPEEDYSPEC_SECRETS_VAULT_K8S_ROLE", "web"),
    ])
    .unwrap();
    match &c.auth {
        VaultAuth::Kubernetes {
            mount,
            role,
            token_path,
        } => {
            assert_eq!(mount, "kubernetes");
            assert_eq!(role, "web");
            assert_eq!(
                token_path,
                &PathBuf::from("/var/run/secrets/kubernetes.io/serviceaccount/token")
            );
        }
        other => panic!("{other:?}"),
    }

    let c = config(&[
        addr,
        ("SPEEDYSPEC_SECRETS_VAULT_AUTH", "kubernetes"),
        ("SPEEDYSPEC_SECRETS_VAULT_K8S_ROLE", "web"),
        ("SPEEDYSPEC_SECRETS_VAULT_AUTH_MOUNT", "k8s-prod"),
        ("SPEEDYSPEC_SECRETS_VAULT_K8S_TOKEN_PATH", "/tmp/jwt"),
    ])
    .unwrap();
    assert!(
        matches!(&c.auth, VaultAuth::Kubernetes { mount, token_path, .. }
        if mount == "k8s-prod" && token_path == &PathBuf::from("/tmp/jwt"))
    );
}

#[test]
fn unknown_auth_is_invalid() {
    let m = invalid_message(config(&[
        ("SPEEDYSPEC_SECRETS_VAULT_ADDR", "https://vault:8200"),
        ("SPEEDYSPEC_SECRETS_VAULT_AUTH", "ldap"),
    ]));
    assert!(m.contains("SPEEDYSPEC_SECRETS_VAULT_AUTH"), "{m}");
    assert!(!m.contains("ldap"), "{m}");
}

#[test]
fn plain_http_only_on_loopback() {
    for addr in [
        "http://127.0.0.1:8200",
        "http://[::1]:8200",
        "http://localhost:8200",
        "http://LOCALHOST",
        "http://127.0.0.9:8200/",
    ] {
        config(&[
            ("SPEEDYSPEC_SECRETS_VAULT_ADDR", addr),
            ("SPEEDYSPEC_SECRETS_VAULT_TOKEN", "t"),
        ])
        .unwrap_or_else(|e| panic!("{addr}: {e:?}"));
    }
    for addr in [
        "http://vault.internal:8200",
        "http://localhost.evil.com",
        "http://127.0.0.1.evil.com",
        "ftp://vault",
        "vault:8200",
    ] {
        let m = invalid_message(config(&[
            ("SPEEDYSPEC_SECRETS_VAULT_ADDR", addr),
            ("SPEEDYSPEC_SECRETS_VAULT_TOKEN", "t"),
        ]));
        assert!(m.contains("SPEEDYSPEC_SECRETS_VAULT_ADDR"), "{addr}: {m}");
        assert!(!m.contains(addr), "{addr}: {m}");
    }
}

#[test]
fn bad_timeout_is_invalid() {
    for bad in ["0", "abc", "-5"] {
        let m = invalid_message(config(&[
            ("SPEEDYSPEC_SECRETS_VAULT_ADDR", "https://vault:8200"),
            ("SPEEDYSPEC_SECRETS_VAULT_TOKEN", "t"),
            ("SPEEDYSPEC_SECRETS_VAULT_TIMEOUT_MS", bad),
        ]));
        assert!(m.contains("SPEEDYSPEC_SECRETS_VAULT_TIMEOUT_MS"), "{m}");
    }
    let c = config(&[
        ("SPEEDYSPEC_SECRETS_VAULT_ADDR", "https://vault:8200"),
        ("SPEEDYSPEC_SECRETS_VAULT_TOKEN", "t"),
        ("SPEEDYSPEC_SECRETS_VAULT_TIMEOUT_MS", "250"),
    ])
    .unwrap();
    assert_eq!(c.timeout, Duration::from_millis(250));
}

#[test]
fn debug_redacts() {
    let c = config(&[
        ("SPEEDYSPEC_SECRETS_VAULT_ADDR", "https://vault:8200"),
        ("SPEEDYSPEC_SECRETS_VAULT_TOKEN", "s3cr3t-token"),
    ])
    .unwrap();
    let d = format!("{c:?}");
    assert!(!d.contains("s3cr3t-token"), "{d}");
    assert!(d.contains("[redacted]"), "{d}");

    let c = config(&[
        ("SPEEDYSPEC_SECRETS_VAULT_ADDR", "https://vault:8200"),
        ("SPEEDYSPEC_SECRETS_VAULT_AUTH", "approle"),
        ("SPEEDYSPEC_SECRETS_VAULT_ROLE_ID", "r"),
        ("SPEEDYSPEC_SECRETS_VAULT_SECRET_ID", "s3cr3t-id"),
    ])
    .unwrap();
    let d = format!("{c:?}");
    assert!(!d.contains("s3cr3t-id"), "{d}");
    assert!(d.contains("[redacted]"), "{d}");
}

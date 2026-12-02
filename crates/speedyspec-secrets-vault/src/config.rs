//! The Vault/OpenBao settings, read only from environment variables.
//!
//! The [proposal](https://make.wordpress.org/core/2026/08/25/proposal-a-secrets-api-for-wordpress-7-2/)
//! ([Trac #66187](https://core.trac.wordpress.org/ticket/66187)) configures its backend in `wp-config.php`.
//! SpeedySpec takes everything from the environment, which every replica gets the same. The standard `VAULT_*`
//! variables are fallbacks, so an existing Vault agent setup works as it is. An empty variable means its default.
//! Errors name the variable and never repeat its value.

use std::fmt;
use std::path::PathBuf;
use std::time::Duration;

use speedyspec_secrets_contracts::{SecretsError, Zeroizing};

pub const ADDR_ENV: &str = "SPEEDYSPEC_SECRETS_VAULT_ADDR";
pub const NAMESPACE_ENV: &str = "SPEEDYSPEC_SECRETS_VAULT_NAMESPACE";
pub const AUTH_ENV: &str = "SPEEDYSPEC_SECRETS_VAULT_AUTH";
pub const AUTH_MOUNT_ENV: &str = "SPEEDYSPEC_SECRETS_VAULT_AUTH_MOUNT";
pub const TOKEN_ENV: &str = "SPEEDYSPEC_SECRETS_VAULT_TOKEN";
pub const ROLE_ID_ENV: &str = "SPEEDYSPEC_SECRETS_VAULT_ROLE_ID";
pub const SECRET_ID_ENV: &str = "SPEEDYSPEC_SECRETS_VAULT_SECRET_ID";
pub const K8S_ROLE_ENV: &str = "SPEEDYSPEC_SECRETS_VAULT_K8S_ROLE";
pub const K8S_TOKEN_PATH_ENV: &str = "SPEEDYSPEC_SECRETS_VAULT_K8S_TOKEN_PATH";
pub const CACERT_ENV: &str = "SPEEDYSPEC_SECRETS_VAULT_CACERT";
pub const KV_MOUNT_ENV: &str = "SPEEDYSPEC_SECRETS_VAULT_KV_MOUNT";
pub const KV_PREFIX_ENV: &str = "SPEEDYSPEC_SECRETS_VAULT_KV_PREFIX";
pub const TRANSIT_MOUNT_ENV: &str = "SPEEDYSPEC_SECRETS_VAULT_TRANSIT_MOUNT";
pub const TRANSIT_KEY_ENV: &str = "SPEEDYSPEC_SECRETS_VAULT_TRANSIT_KEY";
pub const TIMEOUT_MS_ENV: &str = "SPEEDYSPEC_SECRETS_VAULT_TIMEOUT_MS";

/// Where a pod's service-account token lives.
pub const DEFAULT_K8S_TOKEN_PATH: &str = "/var/run/secrets/kubernetes.io/serviceaccount/token";

/// How the client gets a Vault token (Strategy).
#[derive(Clone)]
#[non_exhaustive]
pub enum VaultAuth {
    /// A token given as is; it is never renewed or replaced.
    Token(Zeroizing<String>),
    /// AppRole login at `auth/{mount}/login`.
    AppRole {
        mount: String,
        role_id: String,
        secret_id: Zeroizing<String>,
    },
    /// Kubernetes login at `auth/{mount}/login`, with the service-account token read from `token_path`.
    Kubernetes {
        mount: String,
        role: String,
        token_path: PathBuf,
    },
}

impl fmt::Debug for VaultAuth {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            VaultAuth::Token(_) => f.debug_tuple("Token").field(&"[redacted]").finish(),
            VaultAuth::AppRole { mount, role_id, .. } => f
                .debug_struct("AppRole")
                .field("mount", mount)
                .field("role_id", role_id)
                .field("secret_id", &"[redacted]")
                .finish(),
            VaultAuth::Kubernetes {
                mount,
                role,
                token_path,
            } => f
                .debug_struct("Kubernetes")
                .field("mount", mount)
                .field("role", role)
                .field("token_path", token_path)
                .finish(),
        }
    }
}

/// Everything needed to reach Vault/OpenBao. Its `Debug` never shows a token or secret id.
#[derive(Debug)]
#[non_exhaustive]
pub struct VaultConfig {
    /// `https://…`, or `http://` on a loopback host only.
    pub addr: String,
    pub namespace: Option<String>,
    pub auth: VaultAuth,
    pub cacert: Option<PathBuf>,
    pub kv_mount: String,
    pub kv_prefix: String,
    pub transit_mount: String,
    pub transit_key: String,
    /// Per request; a PHP request waits on Vault, so it is always finite.
    pub timeout: Duration,
}

impl VaultConfig {
    /// Reads the configuration.
    ///
    /// # Errors
    ///
    /// [`SecretsError::Invalid`] naming the variable that is missing or wrong, never its value.
    pub fn from_env(env: &dyn Fn(&str) -> Option<String>) -> Result<VaultConfig, SecretsError> {
        let var = |name: &str| env(name).filter(|v| !v.is_empty());
        let either = |own: &str, standard: &str| var(own).or_else(|| var(standard));
        let required = |name: &str, value: Option<String>| {
            value.ok_or_else(|| SecretsError::Invalid(format!("{name} must be set")))
        };

        let addr = required(ADDR_ENV, either(ADDR_ENV, "VAULT_ADDR"))?;
        check_addr(&addr)?;

        let auth = match var(AUTH_ENV).as_deref() {
            None | Some("token") => VaultAuth::Token(Zeroizing::new(required(
                TOKEN_ENV,
                either(TOKEN_ENV, "VAULT_TOKEN"),
            )?)),
            Some("approle") => VaultAuth::AppRole {
                mount: var(AUTH_MOUNT_ENV).unwrap_or_else(|| "approle".to_owned()),
                role_id: required(ROLE_ID_ENV, var(ROLE_ID_ENV))?,
                secret_id: Zeroizing::new(required(SECRET_ID_ENV, var(SECRET_ID_ENV))?),
            },
            Some("kubernetes") => VaultAuth::Kubernetes {
                mount: var(AUTH_MOUNT_ENV).unwrap_or_else(|| "kubernetes".to_owned()),
                role: required(K8S_ROLE_ENV, var(K8S_ROLE_ENV))?,
                token_path: PathBuf::from(
                    var(K8S_TOKEN_PATH_ENV).unwrap_or_else(|| DEFAULT_K8S_TOKEN_PATH.to_owned()),
                ),
            },
            Some(_) => {
                return Err(SecretsError::Invalid(format!(
                    "{AUTH_ENV} must be token, approle or kubernetes"
                )));
            }
        };

        let timeout = match var(TIMEOUT_MS_ENV) {
            None => Duration::from_secs(5),
            Some(v) => match v.parse::<u64>() {
                Ok(ms) if ms > 0 => Duration::from_millis(ms),
                _ => {
                    return Err(SecretsError::Invalid(format!(
                        "{TIMEOUT_MS_ENV} must be a whole number of milliseconds above 0"
                    )));
                }
            },
        };

        Ok(VaultConfig {
            addr,
            namespace: either(NAMESPACE_ENV, "VAULT_NAMESPACE"),
            auth,
            cacert: either(CACERT_ENV, "VAULT_CACERT").map(PathBuf::from),
            kv_mount: var(KV_MOUNT_ENV).unwrap_or_else(|| "secret".to_owned()),
            kv_prefix: var(KV_PREFIX_ENV).unwrap_or_else(|| "speedyspec".to_owned()),
            transit_mount: var(TRANSIT_MOUNT_ENV).unwrap_or_else(|| "transit".to_owned()),
            transit_key: var(TRANSIT_KEY_ENV).unwrap_or_else(|| "speedyspec".to_owned()),
            timeout,
        })
    }
}

/// `https://` anywhere; `http://` only on a loopback host, so a token never crosses a network in cleartext.
fn check_addr(addr: &str) -> Result<(), SecretsError> {
    let refuse = || {
        SecretsError::Invalid(format!(
            "{ADDR_ENV} must be an https:// address, or http:// on a loopback host"
        ))
    };
    let lower = addr.to_ascii_lowercase();
    if let Some(rest) = lower.strip_prefix("https://") {
        return if host(rest).is_empty() {
            Err(refuse())
        } else {
            Ok(())
        };
    }
    let Some(rest) = lower.strip_prefix("http://") else {
        return Err(refuse());
    };
    if is_loopback(host(rest)) {
        Ok(())
    } else {
        Err(refuse())
    }
}

/// The host part of `host[:port][/path]`, with IPv6 brackets kept.
fn host(rest: &str) -> &str {
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    let authority = authority.rsplit('@').next().unwrap_or("");
    if authority.starts_with('[') {
        return authority
            .split(']')
            .next()
            .map_or("", |h| &authority[..=h.len()]);
    }
    authority.split(':').next().unwrap_or("")
}

fn is_loopback(host: &str) -> bool {
    if host == "localhost" || host == "[::1]" {
        return true;
    }
    host.parse::<std::net::Ipv4Addr>()
        .is_ok_and(|ip| ip.is_loopback())
}

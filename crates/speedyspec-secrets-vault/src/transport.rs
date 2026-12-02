//! How a request reaches Vault (Strategy): [`UreqTransport`] over `ureq` and rustls, or a fake in tests.

use std::fmt;
use std::io::Read;
use std::sync::Arc;

use speedyspec_secrets_contracts::{SecretsError, Zeroizing};
use ureq::Agent;
use ureq::tls::{Certificate, PemItem, RootCerts, TlsConfig, parse_pem};

use crate::client::{Method, VaultRequest, VaultResponse};
use crate::config::{CACERT_ENV, VaultConfig};

/// The largest answer read, in bytes.
pub const RESPONSE_LIMIT: usize = 1 << 20;

/// Why a request got no answer. It never carries the address, a header or a body.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum TransportError {
    /// No connection: refused, unreachable, or the host didn't resolve.
    Connect,
    /// No answer within the timeout.
    Timeout,
    /// The TLS handshake or certificate check failed.
    Tls,
    /// The answer was larger than [`RESPONSE_LIMIT`].
    TooLarge,
    /// Anything else between sending and reading the answer.
    Other,
}

impl fmt::Display for TransportError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            TransportError::Connect => "could not connect",
            TransportError::Timeout => "timed out",
            TransportError::Tls => "TLS failed",
            TransportError::TooLarge => "the answer was too large",
            TransportError::Other => "the request failed",
        })
    }
}

/// Sends one request to `/v1/{path}` and returns the answer, whatever its status.
pub trait VaultTransport {
    fn send(
        &self,
        req: &VaultRequest,
        token: Option<&str>,
        namespace: Option<&str>,
    ) -> Result<VaultResponse, TransportError>;
}

/// Real HTTP: `ureq` with rustls, Mozilla's roots or the configured CA bundle, and the configured timeout on every
/// request.
pub struct UreqTransport {
    agent: Agent,
    base: String,
}

impl UreqTransport {
    /// Builds the agent. Reads the CA bundle, if one is set; it never contacts Vault.
    ///
    /// # Errors
    ///
    /// [`SecretsError::Invalid`] naming [`CACERT_ENV`] when the bundle can't be read or holds no certificate.
    pub fn new(config: &VaultConfig) -> Result<UreqTransport, SecretsError> {
        let mut tls = TlsConfig::builder();
        if let Some(path) = &config.cacert {
            let bad = || {
                SecretsError::Invalid(format!(
                    "{CACERT_ENV} must name a readable PEM file of CA certificates ({})",
                    path.display()
                ))
            };
            let pem = std::fs::read(path).map_err(|_| bad())?;
            let certs: Vec<Certificate<'static>> = parse_pem(&pem)
                .filter_map(|item| match item {
                    Ok(PemItem::Certificate(c)) => Some(c),
                    _ => None,
                })
                .collect();
            if certs.is_empty() {
                return Err(bad());
            }
            tls = tls.root_certs(RootCerts::Specific(Arc::new(certs)));
        }
        // Never follow a redirect: the X-Vault-Token header would go wherever `Location` points, over plain http
        // too. A 3xx reaches the client as an answer it treats as unavailable.
        let https = config.addr.to_ascii_lowercase().starts_with("https://");
        let agent: Agent = Agent::config_builder()
            .max_redirects(0)
            .https_only(https)
            .http_status_as_error(false)
            .timeout_global(Some(config.timeout))
            .tls_config(tls.build())
            .build()
            .into();
        Ok(UreqTransport {
            agent,
            base: format!("{}/v1/", config.addr.trim_end_matches('/')),
        })
    }
}

impl VaultTransport for UreqTransport {
    fn send(
        &self,
        req: &VaultRequest,
        token: Option<&str>,
        namespace: Option<&str>,
    ) -> Result<VaultResponse, TransportError> {
        let mut url = format!("{}{}", self.base, req.path);
        let method = match req.method {
            Method::Get => "GET",
            Method::Post => "POST",
            Method::Delete => "DELETE",
            Method::List => {
                url.push_str("?list=true");
                "GET"
            }
        };
        let mut builder = ureq::http::Request::builder().method(method).uri(&url);
        if let Some(token) = token {
            builder = builder.header("X-Vault-Token", token);
        }
        if let Some(namespace) = namespace {
            builder = builder.header("X-Vault-Namespace", namespace);
        }
        // Borrowed straight from the request's zeroizing buffer: no copy of a body that may hold a data key.
        let body: &[u8] = match &req.body {
            Some(b) => {
                builder = builder.header("Content-Type", "application/json");
                b.as_slice()
            }
            None => &[],
        };
        let request = builder.body(body).map_err(|_| TransportError::Other)?;
        let mut response = self.agent.run(request).map_err(classify)?;
        let status = response.status().as_u16();
        // One allocation, sized up front: a buffer that grew would free its earlier copies (a data key, a token)
        // unwiped. Spare capacity is never exhausted, so `read_to_end` never reallocates.
        let mut buf = Zeroizing::new(Vec::with_capacity(RESPONSE_LIMIT + 1));
        response
            .body_mut()
            .with_config()
            .limit(RESPONSE_LIMIT as u64 + 1)
            .reader()
            .take(RESPONSE_LIMIT as u64 + 1)
            .read_to_end(&mut buf)
            .map_err(|_| TransportError::Other)?;
        if buf.len() > RESPONSE_LIMIT {
            return Err(TransportError::TooLarge);
        }
        Ok(VaultResponse { status, body: buf })
    }
}

fn classify(e: ureq::Error) -> TransportError {
    match e {
        ureq::Error::Timeout(_) => TransportError::Timeout,
        ureq::Error::Io(io) if io.kind() == std::io::ErrorKind::TimedOut => TransportError::Timeout,
        ureq::Error::HostNotFound | ureq::Error::ConnectionFailed | ureq::Error::Io(_) => {
            TransportError::Connect
        }
        ureq::Error::Tls(_)
        | ureq::Error::Rustls(_)
        | ureq::Error::Pem(_)
        | ureq::Error::TlsRequired => TransportError::Tls,
        _ => TransportError::Other,
    }
}

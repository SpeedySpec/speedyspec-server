//! The Vault Gateway: the address, the namespace, the token and login, and one mapping of failures.

use std::cell::RefCell;
use std::fmt;
use std::rc::Rc;

use speedyspec_secrets_contracts::{SecretsError, Zeroizing};

use crate::config::{VaultAuth, VaultConfig};
use crate::transport::VaultTransport;

/// The HTTP methods the adapters use. `List` is Vault's `LIST`, sent as `GET ?list=true`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Method {
    Get,
    Post,
    Delete,
    List,
}

/// One request to `/v1/{path}`. The body is JSON, held in memory zeroized on drop, since it may carry a data key.
pub struct VaultRequest {
    pub method: Method,
    pub path: String,
    pub body: Option<Zeroizing<Vec<u8>>>,
}

impl VaultRequest {
    pub fn new(
        method: Method,
        path: impl Into<String>,
        body: Option<Zeroizing<Vec<u8>>>,
    ) -> VaultRequest {
        VaultRequest {
            method,
            path: path.into(),
            body,
        }
    }

    /// A `POST` of `body` as JSON, written straight into a zeroizing buffer. Pass structs of borrowed `&str`s, so a
    /// secret is never copied into a plain `String` on the way.
    pub fn post(path: impl Into<String>, body: &impl serde::Serialize) -> VaultRequest {
        // Measured first, then written into one allocation of that size: a buffer that grew would free its earlier
        // copies (a data key, a secret id) unwiped. Writing these plain structs can't fail.
        let mut counter = ByteCount(0);
        let _ = serde_json::to_writer(&mut counter, body);
        let mut buf = Zeroizing::new(Vec::with_capacity(counter.0));
        let _ = serde_json::to_writer(&mut *buf, body);
        VaultRequest::new(Method::Post, path, Some(buf))
    }
}

/// Counts the bytes written to it, keeping none.
struct ByteCount(usize);

impl std::io::Write for ByteCount {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.0 += buf.len();
        Ok(buf.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

impl fmt::Debug for VaultRequest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("VaultRequest")
            .field("method", &self.method)
            .field("path", &self.path)
            .field("body", &self.body.as_ref().map(|_| "[redacted]"))
            .finish()
    }
}

/// Vault's answer. The body is zeroized on drop, since it may carry a data key.
pub struct VaultResponse {
    pub status: u16,
    pub body: Zeroizing<Vec<u8>>,
}

impl VaultResponse {
    /// The body as `T`, borrowing its strings from the zeroizing body, so a token or data key is never copied into
    /// a plain `String`; [`SecretsError::Unavailable`] when Vault didn't answer as Vault does.
    pub fn parse<'a, T: serde::Deserialize<'a>>(&'a self) -> Result<T, SecretsError> {
        serde_json::from_slice(&self.body).map_err(|_| {
            SecretsError::Unavailable("vault answered in an unexpected shape".to_owned())
        })
    }

    /// The body as JSON, for answers that carry nothing secret; [`SecretsError::Unavailable`] when it isn't JSON.
    pub fn json(&self) -> Result<serde_json::Value, SecretsError> {
        serde_json::from_slice(&self.body).map_err(|_| {
            SecretsError::Unavailable("vault answered with a body that isn't JSON".to_owned())
        })
    }

    /// Whether Vault's `errors` list mentions `text`.
    pub fn error_mentions(&self, text: &str) -> bool {
        self.json().is_ok_and(|v| {
            v["errors"].as_array().is_some_and(|errors| {
                errors
                    .iter()
                    .any(|e| e.as_str().is_some_and(|e| e.contains(text)))
            })
        })
    }
}

impl fmt::Debug for VaultResponse {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("VaultResponse")
            .field("status", &self.status)
            .field("body", &"[redacted]")
            .finish()
    }
}

/// Talks to Vault for the storage and keyring adapters. It logs in on first use, never at construction, so a
/// worker boots while Vault is down and its calls fail as [`SecretsError::Unavailable`] until Vault answers.
pub struct VaultClient {
    namespace: Option<String>,
    auth: VaultAuth,
    transport: Rc<dyn VaultTransport>,
    token: RefCell<Option<Zeroizing<String>>>,
}

impl fmt::Debug for VaultClient {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("VaultClient")
            .field("namespace", &self.namespace)
            .field("auth", &self.auth)
            .finish_non_exhaustive()
    }
}

impl VaultClient {
    pub fn new(config: &VaultConfig, transport: Rc<dyn VaultTransport>) -> VaultClient {
        VaultClient {
            namespace: config.namespace.clone(),
            auth: config.auth.clone(),
            transport,
            token: RefCell::new(match &config.auth {
                VaultAuth::Token(t) => Some(t.clone()),
                _ => None,
            }),
        }
    }

    /// Sends `req`.
    ///
    /// - `Ok(None)`: 404.
    /// - `Ok(Some(_))`: 2xx, or a 4xx other than 403 and 404, which the caller maps (check-and-set, Transit errors).
    ///
    /// # Errors
    ///
    /// [`SecretsError::Unavailable`] when Vault can't be reached, answers 5xx, refuses login, or answers 403 after
    /// one fresh login (a static token gets no second try). No error carries a token, a secret id or a body.
    pub fn call(&self, req: VaultRequest) -> Result<Option<VaultResponse>, SecretsError> {
        let response = self.send(&req)?;
        let response = if response.status == 403 && self.logs_in() {
            self.token.borrow_mut().take();
            self.send(&req)?
        } else {
            response
        };
        match response.status {
            200..=299 => Ok(Some(response)),
            403 => Err(SecretsError::Unavailable(
                "vault refused the token (403)".to_owned(),
            )),
            404 => Ok(None),
            400..=499 => Ok(Some(response)),
            status => Err(SecretsError::Unavailable(format!(
                "vault answered {status}"
            ))),
        }
    }

    fn logs_in(&self) -> bool {
        !matches!(self.auth, VaultAuth::Token(_))
    }

    /// One attempt, logging in first when there is no token.
    fn send(&self, req: &VaultRequest) -> Result<VaultResponse, SecretsError> {
        if self.token.borrow().is_none() {
            let token = self.login()?;
            *self.token.borrow_mut() = Some(token);
        }
        let token = self.token.borrow();
        self.transport
            .send(
                req,
                token.as_deref().map(String::as_str),
                self.namespace.as_deref(),
            )
            .map_err(|e| SecretsError::Unavailable(format!("vault: {e}")))
    }

    fn login(&self) -> Result<Zeroizing<String>, SecretsError> {
        #[derive(serde::Serialize)]
        struct AppRoleLogin<'a> {
            role_id: &'a str,
            secret_id: &'a str,
        }
        #[derive(serde::Serialize)]
        struct KubernetesLogin<'a> {
            role: &'a str,
            jwt: &'a str,
        }
        #[derive(serde::Deserialize)]
        struct Answer<'a> {
            #[serde(borrow)]
            auth: Auth<'a>,
        }
        #[derive(serde::Deserialize)]
        struct Auth<'a> {
            client_token: &'a str,
        }

        let req = match &self.auth {
            VaultAuth::Token(t) => return Ok(t.clone()),
            VaultAuth::AppRole {
                mount,
                role_id,
                secret_id,
            } => VaultRequest::post(
                format!("auth/{mount}/login"),
                &AppRoleLogin { role_id, secret_id },
            ),
            VaultAuth::Kubernetes {
                mount,
                role,
                token_path,
            } => {
                let jwt = std::fs::read_to_string(token_path)
                    .map(Zeroizing::new)
                    .map_err(|_| {
                        SecretsError::Unavailable(format!(
                            "could not read the Kubernetes service-account token at {}",
                            token_path.display()
                        ))
                    })?;
                VaultRequest::post(
                    format!("auth/{mount}/login"),
                    &KubernetesLogin {
                        role,
                        jwt: jwt.trim(),
                    },
                )
            }
        };
        let response = self
            .transport
            .send(&req, None, self.namespace.as_deref())
            .map_err(|e| SecretsError::Unavailable(format!("vault login: {e}")))?;
        if !(200..300).contains(&response.status) {
            return Err(SecretsError::Unavailable(format!(
                "vault login failed ({})",
                response.status
            )));
        }
        let answer: Answer<'_> = response
            .parse()
            .map_err(|_| SecretsError::Unavailable("vault login gave no token".to_owned()))?;
        Ok(Zeroizing::new(answer.auth.client_token.to_owned()))
    }
}

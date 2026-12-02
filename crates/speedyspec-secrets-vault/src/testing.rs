//! A fake transport for tests: it records every request and answers from a queue.

use std::cell::RefCell;
use std::collections::VecDeque;

use speedyspec_secrets_contracts::Zeroizing;

use crate::client::{Method, VaultRequest, VaultResponse};
use crate::transport::{TransportError, VaultTransport};

/// What a request carried, for assertions.
#[derive(Debug, Clone)]
pub struct Recorded {
    pub method: Method,
    pub path: String,
    pub body: Option<String>,
    pub token: Option<String>,
    pub namespace: Option<String>,
}

/// Answers requests in order; an empty queue answers as an unreachable server.
#[derive(Default)]
pub struct FakeTransport {
    answers: RefCell<VecDeque<Result<(u16, String), TransportError>>>,
    requests: RefCell<Vec<Recorded>>,
}

impl FakeTransport {
    pub fn new() -> FakeTransport {
        FakeTransport::default()
    }

    /// Queues an answer with `status` and the JSON `body`.
    pub fn answer(&self, status: u16, body: &str) {
        self.answers
            .borrow_mut()
            .push_back(Ok((status, body.to_owned())));
    }

    /// Queues a failure to reach Vault.
    pub fn fail(&self, error: TransportError) {
        self.answers.borrow_mut().push_back(Err(error));
    }

    /// Every request sent so far.
    pub fn requests(&self) -> Vec<Recorded> {
        self.requests.borrow().clone()
    }
}

impl VaultTransport for FakeTransport {
    fn send(
        &self,
        req: &VaultRequest,
        token: Option<&str>,
        namespace: Option<&str>,
    ) -> Result<VaultResponse, TransportError> {
        self.requests.borrow_mut().push(Recorded {
            method: req.method,
            path: req.path.clone(),
            body: req
                .body
                .as_ref()
                .map(|b| String::from_utf8_lossy(b).into_owned()),
            token: token.map(str::to_owned),
            namespace: namespace.map(str::to_owned),
        });
        let (status, body) = self
            .answers
            .borrow_mut()
            .pop_front()
            .unwrap_or(Err(TransportError::Connect))?;
        Ok(VaultResponse {
            status,
            body: Zeroizing::new(body.into_bytes()),
        })
    }
}

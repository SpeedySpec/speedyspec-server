//! The Rust side of PHP's `SpeedySpec\Secrets\Secret`: the request's plaintexts, by handle.
//!
//! `Secret` mirrors the proposal's `WP_Secret`
//! ([proposal](https://make.wordpress.org/core/2026/08/25/proposal-a-secrets-api-for-wordpress-7-2/),
//! [Trac #66187](https://core.trac.wordpress.org/ticket/66187)): `reveal()` and `fingerprint()`, and string, debug
//! and serialized forms that never show the value. It differs in where the value lives: the PHP object holds only a
//! handle and the fingerprint, so `var_export()`, an `(array)` cast or reflection find no plaintext; the plaintext
//! stays here, in zeroizing memory, until the request ends. Only `reveal()` copies it into PHP.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;

use speedyspec_secrets_contracts::Secret;

/// The request's revealed-on-demand secrets, by handle. Cleared (and so zeroized) at every request end.
#[derive(Default)]
pub(crate) struct SecretTable {
    next: Cell<i64>,
    held: RefCell<HashMap<i64, Secret>>,
}

impl SecretTable {
    /// Keeps `secret` for this request; its handle.
    pub(crate) fn add(&self, secret: Secret) -> i64 {
        let handle = self.next.get() + 1;
        self.next.set(handle);
        self.held.borrow_mut().insert(handle, secret);
        handle
    }

    /// Runs `f` over the plaintext behind `handle`; `None` when the handle is unknown (another request's).
    pub(crate) fn with<T>(&self, handle: i64, f: impl FnOnce(&[u8]) -> T) -> Option<T> {
        self.held.borrow().get(&handle).map(|s| f(s.reveal()))
    }

    /// Drops every secret, zeroizing it.
    pub(crate) fn clear(&self) {
        self.held.borrow_mut().clear();
    }
}

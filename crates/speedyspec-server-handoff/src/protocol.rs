//! The messages. The protocol changes only by adding messages, or optional fields older receivers ignore: receivers
//! skip messages they do not know, so every keeper keeps speaking every version that has shipped.

use std::net::SocketAddr;
use std::path::PathBuf;

use semver::Version;
use serde::{Deserialize, Serialize};

/// The protocol version this build speaks.
pub const PROTOCOL: u32 = 1;

/// From the keeper to a generation.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ToGeneration {
    /// The first message, carrying one fd per socket, in order.
    Hello {
        protocol: u32,
        config: PathBuf,
        sockets: Vec<SocketInfo>,
        role: GenerationRole,
        /// The keeper's QUIC reset key. A keeper too old to send one leaves the generation to make its own.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        quic_reset_key: Option<ResetKey>,
    },
    /// Start reading the UDP sockets (HTTP/3).
    StartUdp,
    /// Stop accepting, release UDP, keep serving open connections.
    Drain,
    /// The upgrade failed: serve again. `failed` is the version whose trial failed.
    Resume { failed: Option<Version> },
    /// Re-read the TLS certificates.
    ReloadCerts,
    /// Finish draining and exit.
    Shutdown,
    /// One control request line from `keeper.sock`.
    Control(String),
}

/// From a generation to the keeper.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ToKeeper {
    Ready {
        version: Version,
        protocol: u32,
    },
    UdpReleased,
    /// Switch to a kept server binary.
    Upgrade {
        version: Version,
        binary: PathBuf,
    },
    /// Hand off to a new generation of the confirmed binary, re-reading the config.
    Reload,
    /// The reply to a `Control` request.
    ControlReply(String),
    Exiting,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum SocketKind {
    Tcp,
    Udp,
}

/// What one passed socket is.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SocketInfo {
    pub kind: SocketKind,
    pub address: SocketAddr,
    /// Certificate and key PEM files, for TLS TCP and for UDP (HTTP/3).
    pub tls: Option<(PathBuf, PathBuf)>,
    /// For TCP: whether HTTP/3 is served on the same port (for `Alt-Svc`).
    pub http3: bool,
    /// The readiness probe listener (`/readyz`, `/livez` only).
    #[serde(default)]
    pub probe: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum GenerationRole {
    Managed,
    Immutable,
}

/// The secret a generation makes its QUIC stateless reset tokens from (RFC 9000 §10.3). The keeper makes one and
/// gives it to every generation, so a generation can reset a connection the one before it left: a client whose
/// upgrade close was lost reconnects at its next packet instead of waiting out its idle timeout.
#[derive(Clone, PartialEq, Eq)]
pub struct ResetKey([u8; 32]);

impl ResetKey {
    pub fn new(bytes: [u8; 32]) -> ResetKey {
        ResetKey(bytes)
    }

    pub fn as_bytes(&self) -> &[u8; 32] {
        &self.0
    }
}

/// Never prints the secret.
impl std::fmt::Debug for ResetKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("ResetKey(..)")
    }
}

/// As 64 lowercase hex digits.
impl Serialize for ResetKey {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let hex: String = self.0.iter().map(|b| format!("{b:02x}")).collect();
        serializer.serialize_str(&hex)
    }
}

impl<'de> Deserialize<'de> for ResetKey {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<ResetKey, D::Error> {
        let hex = String::deserialize(deserializer)?;
        let invalid = || serde::de::Error::custom("a QUIC reset key is 64 hex digits");
        if hex.len() != 64 || !hex.is_ascii() {
            return Err(invalid());
        }
        let mut bytes = [0u8; 32];
        for (i, byte) in bytes.iter_mut().enumerate() {
            *byte = u8::from_str_radix(&hex[2 * i..2 * i + 2], 16).map_err(|_| invalid())?;
        }
        Ok(ResetKey(bytes))
    }
}

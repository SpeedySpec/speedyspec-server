//! The member's database session, locked read-only for one request (P41): the members crate's own port, which the
//! runtime binds over its database engines.

/// The container key of the member's [`ReadOnlySession`].
pub const READ_ONLY_SESSION: &str = "SpeedySpec\\AdminMembers\\ReadOnlySession";

/// Locks the member's database session read-only for the rest of the request: a read-only grant on a read-write
/// connection, once its assertion is verified and before any handler or screen runs. The request's end restores the
/// connection's own access mode.
pub trait ReadOnlySession {
    /// Locks the session now.
    ///
    /// # Errors
    ///
    /// A fixed description (never SQL, credentials or server text) when the session could not be locked; the request
    /// must then be refused, not served.
    fn lock(&self) -> Result<(), &'static str>;
}

//! The pure access policy.

use speedyspec_admin_contracts::AdminError;
use speedyspec_admin_members_contracts::{
    Access, AssertedAccess, AssertionClaims, Connection, EffectiveRole, Grant, Member,
};

/// The hub user asking, with what the caller already knows about them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Viewer {
    /// The hub user id.
    pub user: u64,
    /// Whether the user is a network super admin (computed by the caller; the domain never calls PHP).
    pub super_admin: bool,
    /// The login.
    pub login: String,
    /// The email address.
    pub email: String,
    /// The display name.
    pub display_name: String,
}

/// What a request was admitted to.
// A short-lived value built once per request; boxing would only change the brief's public shape.
#[allow(clippy::large_enum_variant)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Admission {
    /// Not a member: one of the hub's own blogs.
    HubBlog {
        /// The blog id.
        blog: u64,
    },
    /// A database member: the claims the hub signs for the member's worker.
    Database {
        /// The member.
        member: Member,
        /// The unsigned assertion.
        assertion: AssertionClaims,
    },
    /// A token member: the hub calls its admin API.
    Token {
        /// The member.
        member: Member,
        /// Whether writes are refused.
        read_only: bool,
    },
}

/// A handler error with a stable code.
pub(crate) fn handler(code: &str, message: &str, status: u16) -> AdminError {
    AdminError::Handler {
        code: code.to_string(),
        message: message.to_string(),
        status,
    }
}

/// The role and access the viewer gets on the member.
///
/// A super admin needs no grant. A grant that is `read_only` restricts access even for a super admin who holds it.
/// A database member connected read-only is read-only for everyone. A token member's role is always `token`.
pub fn effective(
    viewer: &Viewer,
    member: &Member,
    grant: Option<&Grant>,
) -> Result<(EffectiveRole, AssertedAccess), AdminError> {
    if !viewer.super_admin && grant.is_none() {
        return Err(handler(
            "ss_admin_member_forbidden",
            "You have no access to this site.",
            403,
        ));
    }
    let role = match &member.connection {
        Connection::Database(_) if viewer.super_admin => EffectiveRole::SuperAdmin,
        Connection::Database(_) => {
            let slug = grant.and_then(|g| g.role.clone());
            EffectiveRole::Role(slug.unwrap_or_else(|| "administrator".to_string()))
        }
        Connection::Token(_) => EffectiveRole::Role("token".to_string()),
    };
    let access = if is_read_only(member, grant) {
        AssertedAccess::ReadOnly
    } else {
        AssertedAccess::ReadWrite
    };
    Ok((role, access))
}

/// How the member is listed: a token member, a connected network, or a single installation.
pub fn member_kind(member: &Member) -> &'static str {
    match &member.connection {
        Connection::Token(_) => "token",
        Connection::Database(_) if member.network.is_some() => "network",
        Connection::Database(_) => "installation",
    }
}

/// Whether the member's connection is a read-only database connection.
pub(crate) fn connection_read_only(member: &Member) -> bool {
    matches!(&member.connection, Connection::Database(db) if db.access == Access::ReadOnly)
}

/// The one read-only rule: a read-only database connection or a read-only grant.
pub fn is_read_only(member: &Member, grant: Option<&Grant>) -> bool {
    connection_read_only(member) || grant.is_some_and(|g| g.read_only)
}

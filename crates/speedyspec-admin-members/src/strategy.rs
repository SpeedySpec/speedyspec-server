//! One strategy per way to reach a member, and the read-only decorator.

use speedyspec_admin_contracts::AdminError;
use speedyspec_admin_members_contracts::{
    Access, AssertedAccess, AssertionClaims, Connection, Grant, InstallationId, LinkRequest, Member,
};

use crate::ASSERTION_TTL_SECS;
use crate::policy::{Admission, Viewer, effective, handler};

/// What the hub stamps on an assertion that the member and the grant do not decide.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AssertionContext {
    /// The hub's installation id.
    pub hub: InstallationId,
    /// The admin base the hub accepted for this request.
    pub admin_base: Option<String>,
    /// The unique token id.
    pub id: String,
}

/// Admits a viewer to one member in the way its connection needs.
pub trait ConnectionStrategy {
    /// The admission, or why the viewer may not.
    fn admit(
        &self,
        viewer: &Viewer,
        write: bool,
        blog: Option<u64>,
        now: i64,
    ) -> Result<Admission, AdminError>;
}

/// A member reached through its database: the hub signs an assertion for the member's worker.
pub struct DatabaseMember {
    member: Member,
    grant: Option<Grant>,
    link: Option<i64>,
    context: AssertionContext,
}

impl DatabaseMember {
    /// A strategy for a database member.
    pub fn new(
        member: Member,
        grant: Option<Grant>,
        link: Option<i64>,
        context: AssertionContext,
    ) -> Self {
        Self {
            member,
            grant,
            link,
            context,
        }
    }
}

impl ConnectionStrategy for DatabaseMember {
    fn admit(
        &self,
        viewer: &Viewer,
        _write: bool,
        blog: Option<u64>,
        now: i64,
    ) -> Result<Admission, AdminError> {
        let grant = self.grant.as_ref();
        let (role, access) = effective(viewer, &self.member, grant)?;
        let existing = grant.and_then(|g| g.local_login.clone());
        let read_only_connection = matches!(
            &self.member.connection,
            Connection::Database(db) if db.access == Access::ReadOnly
        );
        // A read-only connection cannot create a local user, so the hub user needs one already.
        if read_only_connection && self.link.is_none() && existing.is_none() {
            return Err(handler(
                "ss_admin_no_local_user",
                "This site is connected read-only and you have no local user on it.",
                403,
            ));
        }
        let link = match self.link {
            Some(_) => None,
            None => Some(LinkRequest {
                login: viewer.login.clone(),
                email: viewer.email.clone(),
                display_name: viewer.display_name.clone(),
                existing,
            }),
        };
        let assertion = AssertionClaims {
            hub: self.context.hub,
            audience: self.member.installation,
            hub_user: viewer.user,
            member: self.member.id,
            blog,
            local_user: self.link,
            link,
            role,
            access,
            grant_revision: grant.map_or(0, |g| g.revision),
            admin_base: self.context.admin_base.clone(),
            issued: now,
            expires: now + ASSERTION_TTL_SECS,
            id: self.context.id.clone(),
        };
        Ok(Admission::Database {
            member: self.member.clone(),
            assertion,
        })
    }
}

/// A member reached through its admin API with a bearer token.
pub struct TokenMember {
    member: Member,
    grant: Option<Grant>,
}

impl TokenMember {
    /// A strategy for a token member.
    pub fn new(member: Member, grant: Option<Grant>) -> Self {
        Self { member, grant }
    }
}

impl ConnectionStrategy for TokenMember {
    fn admit(
        &self,
        viewer: &Viewer,
        _write: bool,
        _blog: Option<u64>,
        _now: i64,
    ) -> Result<Admission, AdminError> {
        let (_, access) = effective(viewer, &self.member, self.grant.as_ref())?;
        Ok(Admission::Token {
            member: self.member.clone(),
            read_only: access == AssertedAccess::ReadOnly,
        })
    }
}

/// Refuses a write before the wrapped strategy runs.
pub struct ReadOnly<S: ConnectionStrategy>(pub S);

impl<S: ConnectionStrategy> ConnectionStrategy for ReadOnly<S> {
    fn admit(
        &self,
        viewer: &Viewer,
        write: bool,
        blog: Option<u64>,
        now: i64,
    ) -> Result<Admission, AdminError> {
        if write {
            return Err(handler(
                "ss_admin_read_only",
                "This site is read-only for you.",
                403,
            ));
        }
        self.0.admit(viewer, write, blog, now)
    }
}

/// The strategy for a member's connection, read-only when the connection or the grant is.
///
/// `link` is the local user the hub user is already linked to. `context` carries what the hub stamps on a database
/// member's assertion; a token member ignores it.
pub fn strategy_for(
    member: Member,
    grant: Option<Grant>,
    link: Option<i64>,
    context: AssertionContext,
) -> Box<dyn ConnectionStrategy> {
    let grant_read_only = grant.as_ref().is_some_and(|g| g.read_only);
    match &member.connection {
        Connection::Database(db) => {
            let read_only = db.access == Access::ReadOnly || grant_read_only;
            let strategy = DatabaseMember::new(member, grant, link, context);
            if read_only {
                Box::new(ReadOnly(strategy))
            } else {
                Box::new(strategy)
            }
        }
        Connection::Token(_) => {
            let strategy = TokenMember::new(member, grant);
            if grant_read_only {
                Box::new(ReadOnly(strategy))
            } else {
                Box::new(strategy)
            }
        }
    }
}

//! The member side of a connected installation: who the hub's assertion makes the current user, and the role it
//! gives them.
//!
//! [`sign_in`] (Application Service) reads the verified assertion: the local user carrying the hub user's link mark
//! (user meta [`LINK_META`] = [`link_mark`]) wherever the hub thinks it is; else, the user the grant names or a new
//! one ([`MemberRoles::link_or_create`]); then the grant's role, once per grant revision ([`MemberRoles::apply`]).
//! On a read-only connection nothing is created and no role is applied: a named local user is used as it is.
//!
//! [`WordPressMemberRoles`] is the [`MemberRoles`] of a WordPress member, WordPress's rules over the [`LocalUsers`]
//! port (its own port: the composition root adapts the member's users, meta, roles and super admins to it). A local
//! user is never found by its e-mail address, and a local user of the same login is never taken over: a new one is
//! `{login}-{n}` for the first free `n ≥ 2` (R4). A granted role the member does not define is refused, never
//! invented (R5).
//!
//! Patterns: Application Service ([`sign_in`]), Adapter ([`WordPressMemberRoles`] implements the contracts'
//! `MemberRoles` over [`LocalUsers`]), Identity Field (the link mark on the local user).

use std::fmt;
use std::rc::Rc;

use speedyspec_admin_members_contracts::{
    AssertionClaims, EffectiveRole, InstallationId, LinkRequest, MemberRoles, MembersError,
};

/// The user meta that marks a local user as a hub user's: [`link_mark`].
pub const LINK_META: &str = "speedyspec_hub_link";
/// The user meta that holds the grant revision whose role was last applied.
pub const GRANT_REVISION_META: &str = "speedyspec_hub_grant_revision";

/// The error code of a hub user with no usable local user.
const NO_LOCAL_USER: &str = "ss_admin_no_local_user";
/// How many logins `{login}-{n}` are tried before giving up.
const MAX_SUFFIX: u32 = 10_000;

/// The link mark of `hub_user` on `hub`: `{hub uuid}:{hub user}`.
pub fn link_mark(hub: &InstallationId, hub_user: u64) -> String {
    format!("{}:{hub_user}", hub.as_str())
}

/// A local user to create.
#[derive(Clone, PartialEq, Eq)]
pub struct NewLocalUser {
    pub login: String,
    pub email: String,
    pub display_name: String,
}

impl fmt::Debug for NewLocalUser {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("NewLocalUser")
            .field("login", &self.login)
            .finish_non_exhaustive()
    }
}

/// The member's users, as [`WordPressMemberRoles`] needs them (a port it owns). Every error is a [`MembersError`]
/// with a fixed description; `Unavailable { area: "users" }` when the users area is not bound.
pub trait LocalUsers {
    /// The user with this exact login.
    fn by_login(&self, login: &str) -> Result<Option<i64>, MembersError>;
    /// The lowest-id user carrying user meta `key` = `value`, across the whole installation.
    fn with_meta(&self, key: &str, value: &str) -> Result<Option<i64>, MembersError>;
    /// User meta `key` of `user` (its single value), `None` when unset.
    fn meta(&self, user: i64, key: &str) -> Result<Option<String>, MembersError>;
    /// Sets user meta `key` of `user` to `value`.
    fn set_meta(&self, user: i64, key: &str, value: &str) -> Result<(), MembersError>;
    /// Creates `user` with a random password nobody is told and no notification; its id.
    fn create(&self, user: &NewLocalUser) -> Result<i64, MembersError>;
    /// Whether the member defines `role`.
    fn role_exists(&self, role: &str) -> Result<bool, MembersError>;
    /// Gives `user` `role` and no other.
    fn set_role(&self, user: i64, role: &str) -> Result<(), MembersError>;
    /// Whether the member is a network.
    fn is_network(&self) -> Result<bool, MembersError>;
    /// Whether `user` is a super admin of the network.
    fn is_super_admin(&self, user: i64) -> Result<bool, MembersError>;
    /// `grant_super_admin( $user )`: the `site_admins` network option and its actions.
    fn grant_super_admin(&self, user: i64) -> Result<(), MembersError>;
    /// `revoke_super_admin( $user )`.
    fn revoke_super_admin(&self, user: i64) -> Result<(), MembersError>;
}

/// The 403 of a hub user with no usable local user.
fn no_local_user(message: String) -> MembersError {
    MembersError::LocalUser {
        code: NO_LOCAL_USER.into(),
        message,
    }
}

/// [`MemberRoles`] for a WordPress member over its [`LocalUsers`] (Adapter).
pub struct WordPressMemberRoles {
    users: Rc<dyn LocalUsers>,
    read_only: bool,
}

impl WordPressMemberRoles {
    /// The roles of a member whose users are `users`. On a `read_only` connection nothing is written: a named local
    /// user is used without its link mark, and no role is applied.
    pub fn new(users: Rc<dyn LocalUsers>, read_only: bool) -> Self {
        WordPressMemberRoles { users, read_only }
    }

    /// The first of `login`, `{login}-2`, `{login}-3`… that no local user has.
    fn free_login(&self, login: &str) -> Result<String, MembersError> {
        if self.users.by_login(login)?.is_none() {
            return Ok(login.to_owned());
        }
        for n in 2..=MAX_SUFFIX {
            let candidate = format!("{login}-{n}");
            if self.users.by_login(&candidate)?.is_none() {
                return Ok(candidate);
            }
        }
        Err(no_local_user(format!(
            "No free login was found for “{login}” on this site."
        )))
    }

    /// Gives `user` `role` only, when the member defines it.
    fn set_only(&self, user: i64, role: &str) -> Result<(), MembersError> {
        if !self.users.role_exists(role)? {
            return Err(no_local_user(format!(
                "This site has no role named “{role}”."
            )));
        }
        self.users.set_role(user, role)
    }
}

impl MemberRoles for WordPressMemberRoles {
    fn link_or_create(
        &self,
        request: &LinkRequest,
        hub: &InstallationId,
        hub_user: u64,
    ) -> Result<i64, MembersError> {
        if let Some(found) = self.find_link(hub, hub_user)? {
            return Ok(found);
        }
        let mark = link_mark(hub, hub_user);
        if let Some(existing) = &request.existing {
            let user = self.users.by_login(existing)?.ok_or_else(|| {
                no_local_user(format!("This site has no user “{existing}” to link."))
            })?;
            match self.users.meta(user, LINK_META)? {
                Some(other) if !other.is_empty() && other != mark => {
                    return Err(no_local_user(format!(
                        "The user “{existing}” on this site is linked to another hub user."
                    )));
                }
                _ => {}
            }
            if !self.read_only {
                self.users.set_meta(user, LINK_META, &mark)?;
            }
            return Ok(user);
        }
        if self.read_only {
            return Err(no_local_user(
                "This site is connected read-only and you have no local user on it.".into(),
            ));
        }
        let login = self.free_login(&request.login)?;
        let user = self.users.create(&NewLocalUser {
            login,
            email: request.email.clone(),
            display_name: request.display_name.clone(),
        })?;
        self.users.set_meta(user, LINK_META, &mark)?;
        Ok(user)
    }

    fn find_link(&self, hub: &InstallationId, hub_user: u64) -> Result<Option<i64>, MembersError> {
        self.users.with_meta(LINK_META, &link_mark(hub, hub_user))
    }

    /// Applies `role` when `grant_revision` differs from the one last applied (a grant removed and given again may
    /// start over), then records it. A super admin is granted super admin on a network and is an `administrator` on
    /// a single site; a role is that role only, so on a network it also revokes super admin.
    fn apply(
        &self,
        local_user: i64,
        role: &EffectiveRole,
        grant_revision: u64,
    ) -> Result<(), MembersError> {
        if self.read_only {
            return Ok(());
        }
        let revision = grant_revision.to_string();
        if self.users.meta(local_user, GRANT_REVISION_META)?.as_deref() == Some(revision.as_str()) {
            return Ok(());
        }
        let network = self.users.is_network()?;
        match role {
            EffectiveRole::SuperAdmin if network => self.users.grant_super_admin(local_user)?,
            EffectiveRole::SuperAdmin => self.set_only(local_user, "administrator")?,
            EffectiveRole::Role(role) => {
                self.set_only(local_user, role)?;
                if network && self.users.is_super_admin(local_user)? {
                    self.users.revoke_super_admin(local_user)?;
                }
            }
        }
        self.users
            .set_meta(local_user, GRANT_REVISION_META, &revision)
    }
}

/// Who an assertion signed in on the member.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MemberSignIn {
    /// The local user.
    pub user: i64,
    /// Whether the hub's link differs from it (none, or another user): the member tells the front, which records it.
    /// Never on a read-only connection: the member cannot mark the user there, so the hub keeps sending the named
    /// login instead of a link the member could not find again.
    pub record_link: bool,
}

/// The local user `claims` (verified) makes the current user, with the grant's role applied.
///
/// The user is the one carrying the hub user's link mark ([`MemberRoles::find_link`]); else the assertion's link
/// request is linked or created ([`MemberRoles::link_or_create`]; on a `read_only` connection only a named user,
/// which is used as it is). Then, on a read-write connection, the role is applied ([`MemberRoles::apply`]).
///
/// # Errors
///
/// `LocalUser` `ss_admin_no_local_user` when there is no local user and none can be made; whatever `roles` answers.
pub fn sign_in(
    roles: &dyn MemberRoles,
    claims: &AssertionClaims,
    read_only: bool,
) -> Result<MemberSignIn, MembersError> {
    let user = match roles.find_link(&claims.hub, claims.hub_user)? {
        Some(user) => user,
        None => {
            let request = claims
                .link
                .as_ref()
                .ok_or_else(|| no_local_user("You have no local user on this site.".into()))?;
            if read_only && request.existing.is_none() {
                return Err(no_local_user(
                    "This site is connected read-only and you have no local user on it.".into(),
                ));
            }
            roles.link_or_create(request, &claims.hub, claims.hub_user)?
        }
    };
    if !read_only {
        roles.apply(user, &claims.role, claims.grant_revision)?;
    }
    Ok(MemberSignIn {
        user,
        record_link: !read_only && claims.local_user != Some(user),
    })
}

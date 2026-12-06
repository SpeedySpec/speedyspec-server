//! The member side of a connected installation: who the hub's assertion makes the current user, and the role it
//! gives them.
//!
//! [`sign_in`] (Application Service) reads the verified assertion: the local user carrying the hub user's link mark
//! (user meta [`LINK_META`] = [`link_mark`]) wherever the hub thinks it is; else, the user the grant names or a new
//! one ([`MemberRoles::link_or_create`]); then the role the hub grants now ([`MemberGrantRoles::apply_issued`]).
//! On a read-only connection nothing is created and no role is applied: a named local user is used as it is.
//!
//! The member mirrors the hub's current grant (P37). What it last applied is one marker, user meta
//! [`GRANT_APPLIED_META`] = [`AppliedGrant`] (`{grv, role, iat}`): the assertion's role is applied when its grant
//! revision and role differ from the marker's and the assertion was not issued before the marker's. So a hub super
//! admin demoted to a role (the revision does not change), and a grant deleted and given again (its revision starts
//! at 1 again), both reach the member, and an older assertion still in flight never puts back a role a newer one
//! replaced.
//!
//! Super admin on a network member is the hub's only where the hub granted it (P39): granting it records
//! [`GRANTED_SUPER_ADMIN_META`], and a role revokes super admin only when that mark is there. A local super admin the
//! hub never granted (a named `existing` user) keeps it. When the network refuses to revoke it (its admin e-mail,
//! `$super_admins` in code), the role is applied anyway and the mark stays. When it refuses to grant it (`$super_admins`
//! in code), the user is an `administrator` instead, as on a single site (P40).
//!
//! [`WordPressMemberRoles`] is the [`MemberGrantRoles`] of a WordPress member, WordPress's rules over the
//! [`LocalUsers`] port (its own port: the composition root adapts the member's users, meta, roles and super admins
//! to it). A local user is never found by its e-mail address, and a local user of the same login is never taken over:
//! a new one is `{login}-{n}` for the first free `n ≥ 2` (R4). A granted role the member does not define is refused,
//! never invented (R5).
//!
//! Patterns: Application Service ([`sign_in`]), Adapter ([`WordPressMemberRoles`] implements the contracts'
//! `MemberRoles`, and [`MemberGrantRoles`], over [`LocalUsers`]), Identity Field (the link mark on the local user),
//! Memento ([`AppliedGrant`], what was applied, kept on the user).

use std::fmt;
use std::rc::Rc;

use speedyspec_admin_members_contracts::{
    AssertionClaims, EffectiveRole, InstallationId, LinkRequest, MemberRoles, MembersError,
};

/// The user meta that marks a local user as a hub user's: [`link_mark`].
pub const LINK_META: &str = "speedyspec_hub_link";
/// The user meta that holds the grant last applied: [`AppliedGrant`] as JSON.
pub const GRANT_APPLIED_META: &str = "speedyspec_hub_grant_applied";
/// The user meta (`1`) that marks super admin on a network member as the hub's grant.
pub const GRANTED_SUPER_ADMIN_META: &str = "speedyspec_hub_granted_super_admin";
/// The container key of the member's [`MemberGrantRoles`] (the members crate's own port; the contracts'
/// `MEMBER_ROLES` stays bound to the same object).
pub const MEMBER_GRANT_ROLES: &str = "SpeedySpec\\AdminMembers\\MemberGrantRoles";

/// The error code of a hub user with no usable local user.
const NO_LOCAL_USER: &str = "ss_admin_no_local_user";
/// How many logins `{login}-{n}` are tried before giving up.
const MAX_SUFFIX: u32 = 10_000;
/// The role name [`AppliedGrant`] records for [`EffectiveRole::SuperAdmin`].
const SUPER_ADMIN: &str = "super_admin";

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

/// What the member last applied of a hub grant (Memento), kept as user meta [`GRANT_APPLIED_META`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppliedGrant {
    /// The grant revision.
    pub grant_revision: u64,
    /// `super_admin`, or the role's slug.
    pub role: String,
    /// When the assertion that carried it was issued, Unix seconds.
    pub issued: i64,
}

impl AppliedGrant {
    /// The marker of `role` at `grant_revision`, issued at `issued`.
    pub fn new(role: &EffectiveRole, grant_revision: u64, issued: i64) -> Self {
        AppliedGrant {
            grant_revision,
            role: match role {
                EffectiveRole::SuperAdmin => SUPER_ADMIN.to_owned(),
                EffectiveRole::Role(role) => role.clone(),
            },
            issued,
        }
    }

    /// `{"grv":…,"role":…,"iat":…}`.
    pub fn to_json(&self) -> String {
        serde_json::json!({ "grv": self.grant_revision, "role": self.role, "iat": self.issued })
            .to_string()
    }

    /// The marker `json` holds; `None` when it is not one (then nothing was applied).
    pub fn from_json(json: &str) -> Option<Self> {
        let value: serde_json::Value = serde_json::from_str(json).ok()?;
        Some(AppliedGrant {
            grant_revision: value.get("grv")?.as_u64()?,
            role: value.get("role")?.as_str()?.to_owned(),
            issued: value.get("iat")?.as_i64()?,
        })
    }

    /// Whether `self` (an assertion's grant) is to be applied over `applied` (the marker): its revision and role
    /// differ, and it was not issued before the marker's.
    fn applies_over(&self, applied: Option<&AppliedGrant>) -> bool {
        applied.is_none_or(|applied| {
            (self.grant_revision, self.role.as_str())
                != (applied.grant_revision, applied.role.as_str())
                && self.issued >= applied.issued
        })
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
    /// Removes user meta `key` of `user`.
    fn delete_meta(&self, user: i64, key: &str) -> Result<(), MembersError>;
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
    /// `grant_super_admin( $user )`: the `site_admins` network option and its actions; `false` when the network
    /// refused (`$super_admins` in code), which the adapter logs with a fixed description.
    fn grant_super_admin(&self, user: i64) -> Result<bool, MembersError>;
    /// `revoke_super_admin( $user )`: `false` when the network refused (its admin e-mail, `$super_admins` in code),
    /// which the adapter logs with a fixed description.
    fn revoke_super_admin(&self, user: i64) -> Result<bool, MembersError>;
}

/// The contracts' [`MemberRoles`], with the assertion's issue time (the contracts' `apply` has none): what
/// [`sign_in`] applies through. The members crate's own port, at [`MEMBER_GRANT_ROLES`].
pub trait MemberGrantRoles: MemberRoles {
    /// Applies `role` granted at `grant_revision`, carried by an assertion issued at `issued`, when it differs from
    /// what was last applied and is not older (P37).
    fn apply_issued(
        &self,
        local_user: i64,
        role: &EffectiveRole,
        grant_revision: u64,
        issued: i64,
    ) -> Result<(), MembersError>;
}

/// The 403 of a hub user with no usable local user.
fn no_local_user(message: String) -> MembersError {
    MembersError::LocalUser {
        code: NO_LOCAL_USER.into(),
        message,
    }
}

/// [`MemberGrantRoles`] for a WordPress member over its [`LocalUsers`] (Adapter).
pub struct WordPressMemberRoles {
    users: Rc<dyn LocalUsers>,
    read_only: bool,
}

impl WordPressMemberRoles {
    /// The roles of a member whose users are `users`. On a `read_only` connection nothing is written: a named local
    /// user is used without its link mark, no user is created, and no role is applied.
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

    /// What was last applied to `user`.
    fn applied(&self, user: i64) -> Result<Option<AppliedGrant>, MembersError> {
        Ok(self
            .users
            .meta(user, GRANT_APPLIED_META)?
            .and_then(|json| AppliedGrant::from_json(&json)))
    }

    /// Applies `grant` when it is to be (see [`AppliedGrant`]), then records it. A super admin is granted super admin
    /// on a network (marked as the hub's when the user was not one already) and is an `administrator` on a single
    /// site. A role sets that role, and on a network revokes super admin only where the hub granted it.
    fn mirror(
        &self,
        user: i64,
        role: &EffectiveRole,
        grant: AppliedGrant,
    ) -> Result<(), MembersError> {
        if self.read_only || !grant.applies_over(self.applied(user)?.as_ref()) {
            return Ok(());
        }
        let network = self.users.is_network()?;
        match role {
            EffectiveRole::SuperAdmin if network => {
                // A local super admin already is one by the member's own choice: not the hub's to revoke later.
                if !self.users.is_super_admin(user)? {
                    if self.users.grant_super_admin(user)? {
                        self.users.set_meta(user, GRANTED_SUPER_ADMIN_META, "1")?;
                    } else {
                        // Super admins fixed in code: the most the member can give.
                        self.set_only(user, "administrator")?;
                    }
                }
            }
            EffectiveRole::SuperAdmin => self.set_only(user, "administrator")?,
            EffectiveRole::Role(role) => {
                self.set_only(user, role)?;
                let granted = self.users.meta(user, GRANTED_SUPER_ADMIN_META)?.is_some();
                // Refused (the network's admin e-mail, `$super_admins` in code): the role stands, the mark stays.
                if network && granted && self.users.revoke_super_admin(user)? {
                    self.users.delete_meta(user, GRANTED_SUPER_ADMIN_META)?;
                }
            }
        }
        self.users
            .set_meta(user, GRANT_APPLIED_META, &grant.to_json())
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
        // The one read-only check of a sign-in: nothing is created on a read-only connection.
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

    /// Applies `role` when `(grant_revision, role)` differs from what was last applied, with no issue time to order
    /// it by (the contracts' port carries none; [`MemberGrantRoles::apply_issued`] does): it is recorded as issued
    /// with the last applied one.
    fn apply(
        &self,
        local_user: i64,
        role: &EffectiveRole,
        grant_revision: u64,
    ) -> Result<(), MembersError> {
        let issued = self
            .applied(local_user)?
            .map_or(0, |applied| applied.issued);
        self.mirror(
            local_user,
            role,
            AppliedGrant::new(role, grant_revision, issued),
        )
    }
}

impl MemberGrantRoles for WordPressMemberRoles {
    fn apply_issued(
        &self,
        local_user: i64,
        role: &EffectiveRole,
        grant_revision: u64,
        issued: i64,
    ) -> Result<(), MembersError> {
        self.mirror(
            local_user,
            role,
            AppliedGrant::new(role, grant_revision, issued),
        )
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

/// The local user `claims` (verified) makes the current user, with the hub's current grant applied.
///
/// The user is the one carrying the hub user's link mark ([`MemberRoles::find_link`]); else the assertion's link
/// request is linked or created ([`MemberRoles::link_or_create`], which on a read-only connection only uses a named
/// user as it is). Then, on a read-write connection, the role is applied ([`MemberGrantRoles::apply_issued`]).
///
/// # Errors
///
/// `LocalUser` `ss_admin_no_local_user` when there is no local user and none can be made; whatever `roles` answers.
pub fn sign_in(
    roles: &dyn MemberGrantRoles,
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
            roles.link_or_create(request, &claims.hub, claims.hub_user)?
        }
    };
    if !read_only {
        roles.apply_issued(user, &claims.role, claims.grant_revision, claims.issued)?;
    }
    Ok(MemberSignIn {
        user,
        record_link: !read_only && claims.local_user != Some(user),
    })
}

//! The service the hub worker runs for the front.

use std::rc::Rc;

use speedyspec_admin_contracts::AdminError;
use speedyspec_admin_members_contracts::{
    AssertionClaims, InstallationId, MemberGrants, MemberId, MemberLinks, MemberRegistry,
    MembersError,
};
use speedyspec_wp_sites_contracts::MySites;
use speedyspec_wp_tokens_contracts::TokenScope;
use speedyspec_wp_users_contracts::UserId;

use crate::assertion::{ScopedAssertionSigner, new_token_id};
use crate::policy::{Admission, Viewer, handler};
use crate::strategy::{AssertionContext, strategy_for};

/// Decides whether a viewer may reach a site, and builds what the hub signs.
pub struct AdmitService {
    registry: Rc<dyn MemberRegistry>,
    grants: Rc<dyn MemberGrants>,
    links: Rc<dyn MemberLinks>,
    signer: Rc<dyn ScopedAssertionSigner>,
    sites: Option<Rc<dyn MySites>>,
    hub: InstallationId,
    clock: Rc<dyn Fn() -> i64>,
}

fn not_found() -> AdminError {
    handler("ss_admin_member_not_found", "No such site.", 404)
}

/// The request could not be signed: 500 `ss_admin_assertion_failed`.
fn unsigned() -> AdminError {
    handler(
        "ss_admin_assertion_failed",
        "The request could not be signed.",
        500,
    )
}

fn storage(e: MembersError) -> AdminError {
    match e {
        MembersError::Unavailable { area } => AdminError::Unavailable {
            area: area.to_string(),
        },
        _ => handler(
            "ss_admin_members_failed",
            "The connected sites could not be read.",
            500,
        ),
    }
}

impl AdmitService {
    /// A service over the ports; `clock` returns Unix seconds. `sites` is `None` when the sites area is unbound.
    pub fn new(
        registry: Rc<dyn MemberRegistry>,
        grants: Rc<dyn MemberGrants>,
        links: Rc<dyn MemberLinks>,
        signer: Rc<dyn ScopedAssertionSigner>,
        sites: Option<Rc<dyn MySites>>,
        hub: InstallationId,
        clock: Rc<dyn Fn() -> i64>,
    ) -> Self {
        Self {
            registry,
            grants,
            links,
            signer,
            sites,
            hub,
            clock,
        }
    }

    /// Signs the claims of a [`Admission::Database`], with the API token scopes the member holds the request to
    /// when a token authenticated it ([`crate::carried_scopes`]).
    pub fn sign(
        &self,
        claims: &AssertionClaims,
        scopes: Option<&[TokenScope]>,
    ) -> Result<String, AdminError> {
        self.signer
            .sign_scoped(claims, scopes)
            .map_err(|e| match e {
                MembersError::Unavailable { .. } => storage(e),
                // Too long to carry (a token of very many scopes), or no key for the audience.
                _ => unsigned(),
            })
    }

    /// Admits the viewer to `site`: one of the hub's own blogs or a member.
    ///
    /// `blog` addresses a blog inside a connected network; it is ignored for a hub blog.
    pub fn admit(
        &self,
        viewer: Option<&Viewer>,
        site: u64,
        blog: Option<u64>,
        write: bool,
        admin_base: Option<&str>,
    ) -> Result<Admission, AdminError> {
        let viewer =
            viewer.ok_or_else(|| handler("rest_not_logged_in", "You are not logged in.", 401))?;
        let is_member = self.registry.is_member(site).map_err(storage)?;
        if !is_member {
            return self.hub_blog(viewer, site);
        }
        let member = MemberId::new(site)
            .ok()
            .and_then(|id| self.registry.get(id).transpose())
            .transpose()
            .map_err(storage)?
            .ok_or_else(not_found)?;
        if blog.is_some() && member.network.is_none() {
            return Err(not_found());
        }
        let grant = self.grants.get(viewer.user, member.id).map_err(storage)?;
        let link = self.links.get(viewer.user, member.id).map_err(storage)?;
        let id = new_token_id().map_err(|_| unsigned())?;
        let context = AssertionContext {
            hub: self.hub,
            admin_base: admin_base.map(str::to_string),
            id,
        };
        strategy_for(member, grant, link, context).admit(viewer, write, blog, (self.clock)())
    }

    fn hub_blog(&self, viewer: &Viewer, site: u64) -> Result<Admission, AdminError> {
        let sites = self.sites.as_ref().ok_or_else(|| AdminError::Unavailable {
            area: "sites".to_string(),
        })?;
        if sites.site(site).is_none() {
            return Err(not_found());
        }
        // A hub user id beyond i64 cannot be a WordPress user, so it is on no blog.
        let on_blog = viewer.super_admin
            || i64::try_from(viewer.user)
                .is_ok_and(|id| sites.blogs_of_user(UserId(id)).iter().any(|s| s.id == site));
        if !on_blog {
            return Err(handler(
                "ss_admin_site_forbidden",
                "You are not a member of this site.",
                403,
            ));
        }
        Ok(Admission::HubBlog { blog: site })
    }
}

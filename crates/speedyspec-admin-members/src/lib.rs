//! Connected installations on the hub: who may do what on which member, and the signed identity assertion the
//! member's worker trusts.
//!
//! Depends only on contracts (the front wire among them) and the shared JWS crate; it never calls PHP. The caller precomputes
//! [`Viewer::super_admin`].
//!
//! On the member: [`sign_in`] makes the hub user's linked (or new) local user the current user and applies the grant's
//! role the hub grants now, through [`WordPressMemberRoles`] (a [`MemberGrantRoles`]) over the member's
//! [`LocalUsers`].
//!
//! Patterns: Strategy ([`ConnectionStrategy`], one per way to reach a member), Decorator ([`ReadOnly`]), Policy
//! ([`effective`]), Application Service ([`AdmitService`], [`sign_in`]), Adapter ([`WordPressMemberRoles`]
//! implements the contracts' `MemberRoles` over [`LocalUsers`]), Adapter ([`HmacAssertionSigner`] implements the
//! contracts' `AssertionSigner`), Registrar ([`registrar`]: the super admin's management routes, plain Rust over ports;
//! [`front_registrar`]: the routes only the runtime front calls, admit, launch and link), Port
//! ([`ReadOnlySession`]: the member's database session, locked read-only for one request).

mod admit;
mod assertion;
mod policy;
mod roles;
mod routes;
mod session;
mod strategy;

pub use admit::AdmitService;
pub use assertion::{ASSERTION_TTL_SECS, HmacAssertionSigner};
pub use policy::{Admission, Viewer, effective, is_read_only, member_kind};
pub use roles::{
    AppliedGrant, GRANT_APPLIED_META, GRANTED_SUPER_ADMIN_META, LINK_META, LocalUsers,
    MEMBER_GRANT_ROLES, MemberGrantRoles, MemberSignIn, NewLocalUser, WordPressMemberRoles,
    link_mark, sign_in,
};
pub use routes::{
    ADMIT_ROUTE, FrontPorts, FrontRequest, LAUNCH_ROUTE, LINK_ROUTE, MembersPorts, MembersStore,
    front_registrar, registrar,
};
pub use session::{READ_ONLY_SESSION, ReadOnlySession};
pub use strategy::{
    AssertionContext, ConnectionStrategy, DatabaseMember, READ_ONLY_CODE, READ_ONLY_MESSAGE,
    ReadOnly, TokenMember, is_write, read_only_refusal, strategy_for,
};

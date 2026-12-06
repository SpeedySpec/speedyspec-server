//! Connected installations on the hub: who may do what on which member, and the signed identity assertion the
//! member's worker trusts.
//!
//! Depends only on contracts (the front wire among them) and the shared JWS crate; it never calls PHP. The caller precomputes
//! [`Viewer::super_admin`].
//!
//! Patterns: Strategy ([`ConnectionStrategy`], one per way to reach a member), Decorator ([`ReadOnly`]), Policy
//! ([`effective`]), Application Service ([`AdmitService`]), Adapter ([`HmacAssertionSigner`] implements the
//! contracts' `AssertionSigner`), Registrar ([`registrar`]: the super admin's management routes, plain Rust over ports;
//! [`front_registrar`]: the routes only the runtime front calls, admit, launch and link).

mod admit;
mod assertion;
mod policy;
mod routes;
mod strategy;

pub use admit::AdmitService;
pub use assertion::{ASSERTION_TTL_SECS, HmacAssertionSigner};
pub use policy::{Admission, Viewer, effective, is_read_only, member_kind};
pub use routes::{
    ADMIT_ROUTE, FrontPorts, FrontRequest, LAUNCH_ROUTE, LINK_ROUTE, MembersPorts, MembersStore,
    front_registrar, registrar,
};
pub use strategy::{
    AssertionContext, ConnectionStrategy, DatabaseMember, ReadOnly, TokenMember, strategy_for,
};

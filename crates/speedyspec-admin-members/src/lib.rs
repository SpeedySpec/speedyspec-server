//! Connected installations on the hub: who may do what on which member, and the signed identity assertion the
//! member's worker trusts.
//!
//! Depends only on contracts and the shared JWS crate; it never calls PHP. The caller precomputes
//! [`Viewer::super_admin`].
//!
//! Patterns: Strategy ([`ConnectionStrategy`], one per way to reach a member), Decorator ([`ReadOnly`]), Policy
//! ([`effective`]), Application Service ([`AdmitService`]), Adapter ([`HmacAssertionSigner`] implements the
//! contracts' `AssertionSigner`), Registrar ([`registrar`]: the super admin's management routes, plain Rust over ports).

mod admit;
mod assertion;
mod policy;
mod routes;
mod strategy;

pub use admit::AdmitService;
pub use assertion::{ASSERTION_TTL_SECS, HmacAssertionSigner};
pub use policy::{Admission, Viewer, effective, is_read_only, member_kind};
pub use routes::{MembersPorts, MembersStore, registrar};
pub use strategy::{
    AssertionContext, ConnectionStrategy, DatabaseMember, ReadOnly, TokenMember, strategy_for,
};

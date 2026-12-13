//! Connected installations on the hub: who may do what on which member, and the signed identity assertion the
//! member's worker trusts.
//!
//! Depends only on contracts (the front wire among them), `serde_json` and the shared JWS crate; it never calls PHP or
//! the network. The caller precomputes [`Viewer::super_admin`].
//!
//! On the member: [`sign_in`] makes the hub user's linked (or new) local user the current user and applies the grant's
//! role the hub grants now, through [`WordPressMemberRoles`] (a [`MemberGrantRoles`]) over the member's
//! [`LocalUsers`].
//!
//! Patterns: Strategy ([`ConnectionStrategy`], one per way to reach a member), Decorator ([`ReadOnly`]), Policy
//! ([`effective`]), Application Service ([`AdmitService`], [`sign_in`]), Adapter ([`WordPressMemberRoles`]
//! implements the contracts' `MemberRoles` over [`LocalUsers`]), Adapter ([`HmacAssertionSigner`] implements the
//! contracts' `AssertionSigner`, and [`ScopedAssertionSigner`], which carries an API token's scopes to the member),
//! Registrar ([`registrar`]: the super admin's management routes, plain Rust over ports;
//! [`front_registrar`]: the routes only the runtime front calls, admit, launch and link, a token member's call
//! forwarded within admit; [`tokens_registrar`]: the caller's API tokens over the tokens contracts' port), Port
//! ([`ReadOnlySession`]: the member's database session, locked read-only for one request), Gateway ([`TokenGateway`]:
//! a token member's admin API, through the [`RemoteAdminApi`] port this crate owns).

mod admit;
mod assertion;
mod gateway;
mod policy;
mod roles;
mod routes;
mod session;
mod strategy;
mod token_scope;

pub use admit::AdmitService;
pub use assertion::{ASSERTION_TTL_SECS, HmacAssertionSigner, ScopedAssertionSigner, ScopedClaims};
pub use gateway::{
    ADMIN_BASE_HEADER, FORWARDED_REQUEST_HEADERS, ForwardedCall, REMOTE_NAMESPACE,
    REMOTE_RESPONSE_LIMIT, REMOTE_TIMEOUT, RETURNED_RESPONSE_HEADERS, RemoteAdminApi, RemoteReply,
    TokenGateway, remote_url,
};
pub use policy::{Admission, Viewer, effective, is_read_only, member_kind};
pub use roles::{
    AppliedGrant, GRANT_APPLIED_META, GRANTED_SUPER_ADMIN_META, LINK_META, LocalUsers,
    MEMBER_GRANT_ROLES, MemberGrantRoles, MemberSignIn, NewLocalUser, WordPressMemberRoles,
    link_mark, sign_in,
};
pub use routes::{
    ADMIT_ROUTE, FrontPorts, FrontRequest, LAUNCH_ROUTE, LINK_ROUTE, MembersPorts, MembersStore,
    RouteNamer, TokensPorts, front_registrar, registrar, tokens_registrar,
};
pub use session::{READ_ONLY_SESSION, ReadOnlySession};
pub use strategy::{
    AssertionContext, ConnectionStrategy, DatabaseMember, READ_ONLY_CODE, READ_ONLY_MESSAGE,
    ReadOnly, TokenMember, is_write, read_only_refusal, strategy_for,
};
pub use token_scope::{admit_allows, carried_scopes};

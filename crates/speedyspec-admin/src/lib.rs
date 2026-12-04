//! The admin route API behind `ss-admin-api/v1`: the page registry, the menu builder, the admin router and where a
//! redirect leads ([`redirect_target`]), the admin origin allow list's CORS answers ([`cors::CorsPolicy`]), and the text
//! the routes answer with ([`text`]).
//!
//! Depends only on contracts: `speedyspec-admin-contracts` for its ports, `speedyspec-operation-contracts` for
//! capabilities (`Identity`). PHP, the classic menu globals and transports are adapters in other crates.
//!
//! Patterns: Registry ([`MemoryPageRegistry`]); Composite (the menu tree); Strategy (each [`MenuSource`] is one way
//! to find menu entries; [`MenuBuilder`] merges them).
//!
//! [`MenuSource`]: speedyspec_admin_contracts::MenuSource

mod areas;
pub mod cors;
mod menu;
mod pages;
mod path_match;
mod redirect;
mod router;
mod routes;
pub mod text;

pub use areas::optional_port;
pub use menu::{MenuBuilder, is_core_page};
pub use pages::MemoryPageRegistry;
pub use path_match::parse_query;
pub use redirect::{
    ByteRedirectHelpers, ByteRedirectTarget, RedirectHelpers, absolute_redirect_url,
    absolute_redirect_url_bytes, redirect_target, redirect_target_bytes, remove_dot_segments,
    remove_dot_segments_bytes, safe_admin_path, safe_admin_path_bytes,
};
pub use router::{AdminRouter, RouteMatch};
pub use routes::MemoryRouteRegistry;

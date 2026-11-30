//! The admin route API behind `ss-admin-api/v1`: the page registry, the menu builder and the admin router.
//!
//! Depends only on contracts: `speedyspec-admin-contracts` for its ports, `speedyspec-operation-contracts` for
//! capabilities (`Identity`). PHP, the classic menu globals and transports are adapters in other crates.
//!
//! Patterns: Registry ([`MemoryPageRegistry`]); Composite (the menu tree); Strategy (each [`MenuSource`] is one way
//! to find menu entries; [`MenuBuilder`] merges them).
//!
//! [`MenuSource`]: speedyspec_admin_contracts::MenuSource

mod menu;
mod pages;

pub use menu::{MenuBuilder, PagesMenuSource};
pub use pages::MemoryPageRegistry;

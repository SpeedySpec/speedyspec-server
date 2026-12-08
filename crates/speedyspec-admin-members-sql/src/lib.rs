//! The hub's members, grants and links tables over the wpdb port.
//!
//! Patterns: a Repository per aggregate ([`SqlMemberRegistry`], [`SqlMemberGrants`], [`SqlMemberLinks`]) implementing
//! the contracts' ports, each with a Data Mapper from rows to the contracts' plain objects; a Unit of Work around the
//! statements that must commit together; a Strategy ([`BlogSequence`]) for the one statement that differs by engine;
//! and [`MembersSchema`], the schema's one owner. The domain objects know nothing of how they are stored.
//!
//! All tables sit under the hub's base prefix, network-wide like `wp_blogs`. Every statement goes through
//! `Wpdb::prepare`; no value is formatted into SQL text. A failure becomes a [`MembersError`] with a fixed
//! description: never SQL text, a table name or a driver message.
//!
//! [`MembersError`]: speedyspec_admin_members_contracts::MembersError

mod grants;
mod links;
mod registry;
mod schema;
mod sql;

pub use grants::SqlMemberGrants;
pub use links::SqlMemberLinks;
pub use registry::SqlMemberRegistry;
pub use schema::MembersSchema;
pub use sql::BlogSequence;

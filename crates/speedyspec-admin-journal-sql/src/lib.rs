#![doc = include_str!("../README.md")]
//!
//! The store creates its blog's table on first use; `migrate` covers the main site.
//!
//! Patterns: Repository ([`SqlJournalStore`]); Data Mapper ([`EntryMapper`]); Unit of Work
//! ([`SqlEntryTransaction`]); Gateway (every statement goes through the `Wpdb` port).

mod mapper;
mod schema;
mod store;
mod transaction;

pub use mapper::EntryMapper;
pub use schema::{JournalSchema, SCHEMA_VERSION, TABLE, VERSION_OPTION, create_table_sql};
pub use store::SqlJournalStore;
pub use transaction::SqlEntryTransaction;

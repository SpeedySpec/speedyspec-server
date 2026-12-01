//! The option, sitemeta and expired-transient repositories over `wp_options` and `wp_sitemeta`, through the `Wpdb`
//! port. Each method sends the statement WordPress 7.2's `option.php` sends for the same call, byte for byte (through
//! `wpdb::prepare`, `$wpdb->insert`, `update` and `delete`), so the `query` filter fires, `$wpdb->num_queries` counts
//! it and the filter, `$wpdb->last_query` and `$wpdb->queries` see WordPress's text. The engine layer translates that
//! MySQL text for SQLite and PostgreSQL.

mod expired;
mod like;
mod mapper;
mod repository;
mod sitemeta;

pub use expired::SqlExpiredTransients;
pub use mapper::OptionMapper;
pub use repository::SqlOptionRepository;
pub use sitemeta::{SitemetaMapper, SqlSitemetaRepository};

//! WordPress's Rewrite API in Rust.
//!
//! `WP_Rewrite`'s behaviour (its default structures, rule generation with every filter, endpoints, extra rules and
//! permastructs, storage in the `rewrite_rules` option) over the router's WordPress rule sets, and request-time
//! matching through the router. The state stays in a plain [`RewriteState`]: in PHP it lives in the `$wp_rewrite`
//! object plugins write to, and a [`RewriteStateSource`] moves it between the two.

mod generate;
pub mod memory;
mod messages;
mod ports;
mod reads;
mod registration;
mod routing;
mod server_rules;
mod service;
mod storage;
mod structures;

pub use generate::{HierarchyPageUris, page_uri_index};
pub use messages::*;
pub use ports::{
    FilteredRandomContentRedirects, OptionsRewriteOptions, rules_from_value, rules_to_value,
};
pub use reads::IndexPermalinks;
pub use registration::{EndpointQueryVar, RuleQuery};
pub use routing::{WpOutcome, WpRouting};
pub use service::{RewriteDeps, RewriteService};
pub use speedyspec_wp_rewrite_contracts::{
    Multisite, PageHierarchy, PageRow, PageUris, Permalinks, PostLookup, PostRef, PostStatusFlags,
    PostTypes, PublicQueryVars, QueryableTaxonomy, RandomContentRedirects, RandomablePostType,
    Rewrite, RewriteError, RewriteOptions, RewriteState, RewriteStateSource, SiteTranslations,
    SiteUrls, Taxonomies, UriIndex, ViewablePosts, WpLoaded, keys,
};

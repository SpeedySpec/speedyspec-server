//! WordPress's Rewrite API in Rust.
//!
//! `WP_Rewrite`'s behaviour (its default structures, rule generation with every filter, endpoints, extra rules and
//! permastructs, storage in the `rewrite_rules` option) over the router's WordPress rule sets, and request-time
//! matching through the router. The state stays in a plain [`RewriteState`]: in PHP it lives in the `$wp_rewrite`
//! object plugins write to, and a [`RewriteStateSource`] moves it between the two.

mod generate;
pub mod memory;
mod messages;
mod numeric_slugs;
mod ports;
mod reads;
mod rewrite_api;
mod registration;
mod routing;
mod rule_loop;
mod server_rules;
mod service;
mod storage;
mod structures;
mod url_to_postid;

pub use generate::page_uri_index;
pub use numeric_slugs::NumericSlugResolution;
pub use messages::*;
pub use ports::{
    FilteredRandomContentRedirects, OptionsRewriteOptions, rules_from_value, rules_to_value,
};
pub use reads::IndexPermalinks;
pub use rewrite_api::{RewriteApi, RewriteObject, ServiceRewriteObject};
pub use registration::{EndpointQueryVar, RuleQuery};
pub use routing::{WpOutcome, WpRouting};
pub use rule_loop::{
    LoopMatch, PregMatch, RawRule, RuleMatcher, RulesOutcome, matched_query, matches_map_with,
    verbose_page_index,
};
pub use service::{RewriteDeps, RewriteService};
pub use url_to_postid::{UrlParsing, UrlParts};
pub use speedyspec_wp_rewrite_contracts::{
    Multisite, PageHierarchy, PageRow, Permalinks, PostLookup, PostQuery, PostRef, PostStatusFlags, PostTypes,
    PublicQueryVars, QueryableTaxonomy, RandomContentRedirects, RandomablePostType, Rewrite,
    RewriteError, RewriteOptions, RewriteState, RewriteStateSource, SiteTranslations, SiteUrls,
    Taxonomies, UriIndex, ViewablePosts, WpLoaded, keys,
};

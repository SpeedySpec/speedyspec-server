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
mod options;
mod page_guard;
mod reads;
mod registration;
mod rewrite_api;
mod routing;
mod rule_loop;
mod server_rules;
mod service;
mod storage;
mod structures;
mod url_to_postid;

pub use generate::page_uri_index;
pub use messages::*;
pub use numeric_slugs::NumericSlugResolution;
pub use options::{
    FilteredRandomContentRedirects, OptionsRewriteOptions, rules_from_value, rules_to_value,
};
pub use page_guard::VerbosePageGuard;
pub use reads::IndexPermalinks;
pub use registration::{EndpointQueryVar, RuleQuery};
pub use rewrite_api::{RewriteApi, RewriteObject, ServiceRewriteObject};
pub use routing::{WpOutcome, WpRouting};
pub use rule_loop::{LoopMatch, RawRule, RulesOutcome, matched_query, verbose_page_index};
pub use service::{RewriteDeps, RewriteService};
pub use speedyspec_wp_rewrite_contracts::{
    Multisite, PageHierarchy, PageRow, Permalinks, PostLookup, PostQuery, PostRef, PostStatusFlags,
    PostTypes, PregMatch, PublicQueryVars, QueryableTaxonomy, RandomContentRedirects,
    RandomablePostType, Rewrite, RewriteError, RewriteOptions, RewriteState, RewriteStateSource,
    RuleMatcher, SiteTranslations, SiteUrls, Taxonomies, UriIndex, UrlParsing, UrlParts,
    ViewablePosts, WpLoaded, keys,
};

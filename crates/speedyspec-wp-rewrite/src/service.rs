use std::cell::Cell;
use std::rc::Rc;

use speedyspec_wp_hooks::WpHookApi;

use crate::WpRouting;
use speedyspec_wp_rewrite_contracts::{
    Multisite, PageHierarchy, Permalinks, PostLookup, PostTypes, PublicQueryVars,
    RandomContentRedirects, RewriteOptions, RewriteStateSource, RuleMatcher, SiteTranslations,
    SiteUrls, Taxonomies, UrlParsing, ViewablePosts, WpLoaded,
};

/// What the rewrite service needs from the rest of WordPress.
#[derive(Clone)]
pub struct RewriteDeps {
    pub options: Rc<dyn RewriteOptions>,
    /// `site_url()`, for the server rules.
    pub urls: Rc<dyn SiteUrls>,
    pub multisite: Rc<dyn Multisite>,
    pub loaded: Rc<dyn WpLoaded>,
    /// Reading pages, for `page_uri_index()`.
    pub hierarchy: Rc<dyn PageHierarchy>,
    pub post_types: Rc<dyn PostTypes>,
    pub taxonomies: Rc<dyn Taxonomies>,
    pub posts: Rc<dyn ViewablePosts>,
    pub random_content: Rc<dyn RandomContentRedirects>,
    pub translations: Rc<dyn SiteTranslations>,
    pub query_vars: Rc<dyn PublicQueryVars>,
    pub hooks: Rc<WpHookApi>,
    /// The canonical state: in PHP, the `$wp_rewrite` global. Work deferred to `wp_loaded` uses it.
    pub state: Rc<dyn RewriteStateSource>,
    /// PCRE, for the patterns Rust cannot answer for exactly (`using_index_permalinks()` with an unusual index, and
    /// rules no Rust engine compiles in `url_to_postid()`).
    pub pcre: Rc<dyn RuleMatcher>,
    /// Posts and post statuses, for `url_to_postid()` and `wp_resolve_numeric_slug_conflicts()`.
    pub post_lookup: Rc<dyn PostLookup>,
    /// `home_url()` and `set_url_scheme()`, for rule generation, the server rules and `url_to_postid()`.
    pub permalinks: Rc<dyn Permalinks>,
    /// PHP's `parse_url()` and `parse_str()`, for `url_to_postid()`.
    pub url_parsing: Rc<dyn UrlParsing>,
    /// Rule matching through the router, for `url_to_postid()`'s loop.
    pub routing: Rc<WpRouting>,
}

/// `WP_Rewrite`'s methods, each over a [`crate::RewriteState`] the caller holds.
pub struct RewriteService {
    pub(crate) deps: RewriteDeps,
    /// `flush_rules()`'s `static $do_hard_later`: a hard flush asked for before `wp_loaded`.
    pub(crate) do_hard_later: Rc<Cell<Option<bool>>>,
}

impl RewriteService {
    pub fn new(deps: RewriteDeps) -> RewriteService {
        RewriteService {
            deps,
            do_hard_later: Rc::new(Cell::new(None)),
        }
    }

    pub fn deps(&self) -> &RewriteDeps {
        &self.deps
    }
}

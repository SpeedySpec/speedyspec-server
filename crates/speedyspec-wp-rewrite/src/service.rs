use std::cell::Cell;
use std::rc::Rc;

use speedyspec_wp_hooks::WpHookApi;

use crate::RuleMatcher;
use speedyspec_wp_rewrite_contracts::{
    Multisite, PageHierarchy, PostTypes, PublicQueryVars, RandomContentRedirects, RewriteOptions,
    RewriteStateSource, SiteTranslations, SiteUrls, Taxonomies, ViewablePosts, WpLoaded,
};

/// What the rewrite service needs from the rest of WordPress.
#[derive(Clone)]
pub struct RewriteDeps {
    pub options: Rc<dyn RewriteOptions>,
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
    /// PCRE, for the patterns Rust cannot answer for exactly (`using_index_permalinks()` with an unusual index).
    pub pcre: Rc<dyn RuleMatcher>,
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

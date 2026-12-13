//! The Rewrite API other seams call ([`RewriteApi`], bound at `keys::REWRITE`), and the rewrite object
//! `url_to_postid()` reads from ([`RewriteObject`]).

use std::rc::Rc;

use speedyspec_routing::Rule;
use speedyspec_wp_rewrite_contracts::{Rewrite, RewriteError, RewriteState, RewriteStateSource};

use crate::{IndexPermalinks, RewriteService};

/// What `url_to_postid()` reads from `$wp_rewrite`, each read made when WordPress makes it (Strategy). In PHP, each
/// is a method call or property read on the live `$wp_rewrite` object, so a subclass's overrides run and nothing is
/// cached or written back.
pub trait RewriteObject {
    /// `$wp_rewrite->using_permalinks()`, as PHP's truthiness.
    fn using_permalinks(&self) -> Result<bool, RewriteError>;
    /// `$wp_rewrite->wp_rewrite_rules()`; empty when PHP's `empty()` holds for the result.
    fn wp_rewrite_rules(&self) -> Result<Vec<Rule>, RewriteError>;
    /// `$wp_rewrite->using_index_permalinks()`, as PHP's truthiness.
    fn using_index_permalinks(&self) -> Result<bool, RewriteError>;
    /// `$wp_rewrite->index`.
    fn index(&self) -> Result<String, RewriteError>;
    /// `$wp_rewrite->use_verbose_page_rules`, as PHP's truthiness.
    fn use_verbose_page_rules(&self) -> Result<bool, RewriteError>;
}

/// [`RewriteObject`] over the service and a state source, for Rust callers: each read loads the state at that moment,
/// and a method that changed it stores it back at once (Adapter).
pub struct ServiceRewriteObject {
    service: Rc<RewriteService>,
    source: Rc<dyn RewriteStateSource>,
}

impl ServiceRewriteObject {
    pub fn new(
        service: Rc<RewriteService>,
        source: Rc<dyn RewriteStateSource>,
    ) -> ServiceRewriteObject {
        ServiceRewriteObject { service, source }
    }

    fn state(&self) -> Result<RewriteState, RewriteError> {
        self.source.load()
    }
}

impl RewriteObject for ServiceRewriteObject {
    fn using_permalinks(&self) -> Result<bool, RewriteError> {
        Ok(self.service.using_permalinks(&self.state()?))
    }

    fn wp_rewrite_rules(&self) -> Result<Vec<Rule>, RewriteError> {
        let mut state = self.state()?;
        let before = state.clone();
        let rules = self
            .service
            .wp_rewrite_rules(&mut state, self.source.as_ref());
        if state != before {
            self.source.store(&state);
        }
        rules
    }

    fn using_index_permalinks(&self) -> Result<bool, RewriteError> {
        Ok(self.service.index_permalinks_answer(&self.state()?)? == Some(IndexPermalinks::Yes))
    }

    fn index(&self) -> Result<String, RewriteError> {
        Ok(self.state()?.index)
    }

    fn use_verbose_page_rules(&self) -> Result<bool, RewriteError> {
        Ok(self.state()?.use_verbose_page_rules)
    }
}

/// The [`Rewrite`] contract: the service, and the rewrite object each call reads (in PHP, `$wp_rewrite` through
/// PHP's dispatch).
pub struct RewriteApi {
    service: Rc<RewriteService>,
    object: Rc<dyn RewriteObject>,
}

impl RewriteApi {
    pub fn new(service: Rc<RewriteService>, object: Rc<dyn RewriteObject>) -> RewriteApi {
        RewriteApi { service, object }
    }
}

impl Rewrite for RewriteApi {
    fn using_permalinks(&self) -> Result<bool, RewriteError> {
        self.object.using_permalinks()
    }

    fn url_to_postid(&self, url: &str) -> Result<u64, RewriteError> {
        self.service.url_to_postid(self.object.as_ref(), url)
    }
}

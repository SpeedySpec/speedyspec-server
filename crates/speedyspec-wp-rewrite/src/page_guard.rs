//! The verbose page check `WP::parse_request` and `url_to_postid()` make for a matched rule.

use std::cell::RefCell;

use speedyspec_routing::{GuardAnswer, Rule, RuleGuard};
use speedyspec_wp_rewrite_contracts::{PostLookup, RewriteError};

use crate::RewriteObject;
use crate::rule_loop::verbose_page_index;

/// The verbose page check over the [`PostLookup`] port: when `$wp_rewrite->use_verbose_page_rules` is set (read at each
/// matched rule, as WordPress reads it), a rule whose query sets `pagename=$matches[N]` matches only when that page
/// exists with a status that is public, protected or private, or not excluded from search.
///
/// A failed read or lookup (a PHP exception, in PHP) is not an answer: the guard keeps the error and answers
/// `Unavailable`, which ends matching; the caller returns [`VerbosePageGuard::take_failure`], so the exception leaves
/// unchanged, as it leaves WordPress's loop.
pub struct VerbosePageGuard<'a> {
    object: &'a dyn RewriteObject,
    lookup: &'a dyn PostLookup,
    failure: RefCell<Option<RewriteError>>,
}

impl<'a> VerbosePageGuard<'a> {
    /// The check over `object` (`$wp_rewrite`) and `lookup`.
    pub fn new(object: &'a dyn RewriteObject, lookup: &'a dyn PostLookup) -> VerbosePageGuard<'a> {
        VerbosePageGuard {
            object,
            lookup,
            failure: RefCell::new(None),
        }
    }

    /// The failure that made the guard answer `Unavailable`, if any.
    pub fn take_failure(&self) -> Option<RewriteError> {
        self.failure.borrow_mut().take()
    }

    fn check_page(&self, path: &str) -> Result<bool, RewriteError> {
        let Some(post_status) = self.lookup.verbose_page_status(path)? else {
            return Ok(false);
        };
        // `get_post_status_object()` may answer null: every flag then reads as null, and the page passes.
        let status = self
            .lookup
            .post_status_object(&post_status)?
            .unwrap_or_default();
        Ok(status.public || status.protected || status.private || !status.exclude_from_search)
    }

    fn fail(&self, err: RewriteError) -> GuardAnswer {
        *self.failure.borrow_mut() = Some(err);
        GuardAnswer::Unavailable
    }
}

impl RuleGuard for VerbosePageGuard<'_> {
    fn check(&self, rule: &Rule, captures: &[Option<String>]) -> GuardAnswer {
        match self.object.use_verbose_page_rules() {
            Ok(true) => {}
            Ok(false) => return GuardAnswer::Accept,
            Err(err) => return self.fail(err),
        }
        let Some(index) = verbose_page_index(&rule.query) else {
            return GuardAnswer::Accept;
        };
        let path = captures.get(index).cloned().flatten().unwrap_or_default();
        match self.check_page(&path) {
            Ok(true) => GuardAnswer::Accept,
            Ok(false) => GuardAnswer::Reject,
            Err(err) => self.fail(err),
        }
    }
}

//! WordPress's rules at request time, matched through the router.

use std::rc::Rc;

use speedyspec_http::Method;
use speedyspec_router::{CompiledTable, RouteRequest, Router, RuleSlot, TableCache, WpSubject};
use speedyspec_routing::{Resolution, RouteMatch, Rule, RuleGuard, RuleMatch};

use crate::rule_loop::{
    RawRule, RuleMatcher, RulesOutcome, Step, Tries, anchors, try_rule, unanswered, wordpress_loop,
};
use crate::{RewriteError, RewriteOptions};

/// What matching a request against WordPress's rules gives `WP::parse_request`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WpOutcome {
    /// There are no rules (plain permalinks): `parse_request` does no permalink matching.
    NoRewrite,
    /// No rule matched: a 404 unless something else claims the request.
    NoMatch,
    Matched(RuleMatch),
    /// A rule matched whose guard only PHP can answer; PHP finishes from this rule.
    PendingGuard(usize),
    /// A rule no Rust engine compiles was reached; PHP matches from this rule.
    NeedsPhp(usize),
}

/// The `rewrite_rules` option as a router rule set, compiled once per distinct value and cached by fingerprint, so a
/// flush in any worker reaches this one at its next request without anything passing between them.
pub struct WpRouting {
    options: Rc<dyn RewriteOptions>,
    cache: Rc<TableCache>,
}

impl WpRouting {
    pub fn new(options: Rc<dyn RewriteOptions>, cache: Rc<TableCache>) -> WpRouting {
        WpRouting { options, cache }
    }

    /// The stored rules; `None` when the option is empty or not an array.
    pub fn rule_set(&self) -> Result<Option<Vec<Rule>>, RewriteError> {
        self.options.rules()
    }

    /// The compiled table for the stored rules, or `None` when there are none.
    pub fn table(&self) -> Result<Option<Rc<CompiledTable>>, RewriteError> {
        match self.rule_set()? {
            Some(rules) => self.table_for(rules).map(Some),
            None => Ok(None),
        }
    }

    fn table_for(&self, rules: Vec<Rule>) -> Result<Rc<CompiledTable>, RewriteError> {
        let mut router: Router<()> = Router::new();
        router.rules(RuleSlot::AfterRoutes, rules);
        let fingerprint = router
            .fingerprint()
            .map_err(|err| RewriteError::new(err.to_string()))?;
        self.cache
            .table(fingerprint, || router.data())
            .map_err(RewriteError::new)
    }

    /// Matches `subject` against the stored rules, as `parse_request` does.
    pub fn resolve(
        &self,
        subject: &WpSubject,
        guard: &dyn RuleGuard,
    ) -> Result<WpOutcome, RewriteError> {
        let Some(table) = self.table()? else {
            return Ok(WpOutcome::NoRewrite);
        };
        Ok(outcome(table.resolve(
            &request_for(subject),
            guard,
            &[],
            false,
        )))
    }

    /// Matches `subject` against `rules` (in PHP, the `$rewrite` array `parse_request` already holds) to the end, as
    /// `parse_request` does: the router first, and each rule no Rust engine compiles through `pcre`, after which the
    /// router resumes at the next rule. A guard that cannot answer is an error: nothing else can finish the loop.
    pub fn resolve_rules(
        &self,
        rules: Vec<Rule>,
        subject: &WpSubject,
        guard: &dyn RuleGuard,
        pcre: &dyn RuleMatcher,
    ) -> Result<RulesOutcome, RewriteError> {
        if rules.is_empty() {
            return Ok(RulesOutcome::NoRewrite);
        }
        let table = self.table_for(rules)?;
        let mut found = outcome(table.resolve(&request_for(subject), guard, &[], false));
        // The first rule that makes `$request_match` become `file/path`, found once.
        let mut anchor: Option<usize> = None;
        loop {
            match found {
                WpOutcome::NoRewrite | WpOutcome::NoMatch => return Ok(RulesOutcome::NoMatch),
                WpOutcome::Matched(m) => return Ok(RulesOutcome::Matched(m)),
                WpOutcome::PendingGuard(index) => {
                    let pattern = table.wordpress_rule(index).map(|r| r.pattern.clone());
                    return Err(unanswered(&pattern.unwrap_or_default()));
                }
                WpOutcome::NeedsPhp(index) => {
                    let Some(rule) = table.wordpress_rule(index) else {
                        return Ok(RulesOutcome::NoMatch);
                    };
                    let anchor = *anchor.get_or_insert_with(|| {
                        (0..)
                            .map_while(|i| table.wordpress_rule(i))
                            .position(|r| anchors(r.pattern.as_bytes(), subject))
                            .unwrap_or(usize::MAX)
                    });
                    let anchored;
                    let request_match = if index >= anchor {
                        anchored = format!("{}/{}", subject.requested_file, subject.requested_path);
                        anchored.as_str()
                    } else {
                        subject.requested_path.as_str()
                    };
                    let step = try_rule(
                        rule.pattern.as_bytes(),
                        rule.query.as_bytes(),
                        request_match,
                        pcre,
                        guard,
                        Tries::RawThenDecoded,
                    )?;
                    if let Step::Matched(m) = step {
                        return Ok(RulesOutcome::MatchedQuery(m));
                    }
                    found = match table.resume(subject, index + 1, guard) {
                        Some(next) => outcome(Resolution::Route(next)),
                        None => WpOutcome::NoMatch,
                    };
                }
            }
        }
    }

    /// Matches `path` against `rules` as `url_to_postid()`'s loop does: one `preg_match( "#^$match#", $request )` per
    /// rule, in order, on the path alone; each rule no Rust engine compiles through `pcre`, after which the router
    /// resumes at the next rule. A guard that cannot answer is an error.
    pub fn resolve_url(
        &self,
        rules: Vec<Rule>,
        path: &str,
        guard: &dyn RuleGuard,
        pcre: &dyn RuleMatcher,
    ) -> Result<RulesOutcome, RewriteError> {
        if rules.is_empty() {
            return Ok(RulesOutcome::NoRewrite);
        }
        let table = self.table_for(rules)?;
        let mut found = table.resolve_plain(path, 0, guard);
        loop {
            match found {
                None => return Ok(RulesOutcome::NoMatch),
                Some(RouteMatch::Rule(m)) => return Ok(RulesOutcome::Matched(m)),
                Some(RouteMatch::PendingGuard { rule_index }) => {
                    let pattern = table.wordpress_rule(rule_index).map(|r| r.pattern.clone());
                    return Err(unanswered(&pattern.unwrap_or_default()));
                }
                Some(RouteMatch::NeedsPhp { rule_index }) => {
                    let Some(rule) = table.wordpress_rule(rule_index) else {
                        return Ok(RulesOutcome::NoMatch);
                    };
                    let step = try_rule(
                        rule.pattern.as_bytes(),
                        rule.query.as_bytes(),
                        path,
                        pcre,
                        guard,
                        Tries::Raw,
                    )?;
                    if let Step::Matched(m) = step {
                        return Ok(RulesOutcome::MatchedQuery(m));
                    }
                    found = table.resolve_plain(path, rule_index + 1, guard);
                }
                Some(RouteMatch::Route { .. }) => return Ok(RulesOutcome::NoMatch),
            }
        }
    }

    /// Matches `subject` against rules the router cannot hold (a key that is not UTF-8): WordPress's whole loop from
    /// the first rule, every rule through `pcre`.
    pub fn resolve_raw_rules(
        &self,
        rules: &[RawRule],
        subject: &WpSubject,
        guard: &dyn RuleGuard,
        pcre: &dyn RuleMatcher,
    ) -> Result<RulesOutcome, RewriteError> {
        wordpress_loop(rules, subject, pcre, guard)
    }

    /// Continues from rule `from` after PHP rejected a pending guard.
    pub fn resume(
        &self,
        subject: &WpSubject,
        from: usize,
        guard: &dyn RuleGuard,
    ) -> Result<WpOutcome, RewriteError> {
        let Some(table) = self.table()? else {
            return Ok(WpOutcome::NoRewrite);
        };
        Ok(match table.resume(subject, from, guard) {
            Some(found) => outcome(Resolution::Route(found)),
            None => WpOutcome::NoMatch,
        })
    }
}

fn request_for(subject: &WpSubject) -> RouteRequest {
    RouteRequest {
        method: Method::Get,
        path: format!("/{}", subject.requested_path),
        wordpress: Some(subject.clone()),
    }
}

fn outcome(resolution: Resolution) -> WpOutcome {
    match resolution {
        Resolution::Route(RouteMatch::Rule(m)) => WpOutcome::Matched(m),
        Resolution::Route(RouteMatch::PendingGuard { rule_index }) => {
            WpOutcome::PendingGuard(rule_index)
        }
        Resolution::Route(RouteMatch::NeedsPhp { rule_index }) => WpOutcome::NeedsPhp(rule_index),
        _ => WpOutcome::NoMatch,
    }
}

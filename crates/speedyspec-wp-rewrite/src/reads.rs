//! `WP_Rewrite`'s small reads over a [`RewriteState`]: which permalink style is in use, and `preg_index()`.

use regex::bytes::RegexBuilder;
use speedyspec_wp_rewrite_contracts::{Rewrite, RewriteError, RewriteState};

use crate::rule_loop::php_empty;
use crate::{PregMatch, RewriteService};

/// `using_index_permalinks()`'s answer. WordPress returns `preg_match()`'s result, which is an integer or `false`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IndexPermalinks {
    /// The structure does not start with the index file (`preg_match` returned 0).
    No,
    /// The structure starts with the index file (`preg_match` returned 1).
    Yes,
    /// The index, unescaped, is not a valid pattern: `preg_match` returned `false`, after PHP's warning.
    InvalidPattern,
}

/// True when the unescaped index is a pattern Rust answers for exactly as PCRE does: letters, digits, `_`, `-` and
/// spaces stand for themselves in both, and `.` is any byte but a newline in both.
fn rust_answers_index(index: &str) -> bool {
    index
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b' ' | b'-'))
}

impl RewriteService {
    /// `WP_Rewrite::using_permalinks()`: a permalink structure is set (PHP's `empty()`: `"0"` is not one).
    pub fn using_permalinks(&self, s: &RewriteState) -> bool {
        !php_empty(s.permalink_structure.as_bytes())
    }

    /// `WP_Rewrite::using_index_permalinks()`: `preg_match( '#^/*' . $index . '#', $permalink_structure )`, with the
    /// index left unescaped, as WordPress does. An empty structure is [`IndexPermalinks::No`] here; the PHP binding
    /// answers it `false` before asking. An index Rust cannot answer for exactly goes to PCRE (the `pcre` port), whose
    /// `false` is [`IndexPermalinks::InvalidPattern`].
    pub fn using_index_permalinks(
        &self,
        s: &RewriteState,
    ) -> Result<IndexPermalinks, RewriteError> {
        if !self.using_permalinks(s) {
            return Ok(IndexPermalinks::No);
        }
        let pattern = format!("/*{}", s.index);
        if rust_answers_index(&s.index) {
            let re = RegexBuilder::new(&format!("^{pattern}"))
                .unicode(false)
                .build()
                .map_err(|err| RewriteError::new(err.to_string()))?;
            return Ok(if re.is_match(s.permalink_structure.as_bytes()) {
                IndexPermalinks::Yes
            } else {
                IndexPermalinks::No
            });
        }
        Ok(
            match self
                .deps
                .pcre
                .captures(pattern.as_bytes(), s.permalink_structure.as_bytes())?
            {
                PregMatch::Matched(_) => IndexPermalinks::Yes,
                PregMatch::NoMatch => IndexPermalinks::No,
                PregMatch::Failed => IndexPermalinks::InvalidPattern,
            },
        )
    }

    /// `WP_Rewrite::using_mod_rewrite_permalinks()`: permalinks without the index file in them.
    pub fn using_mod_rewrite_permalinks(&self, s: &RewriteState) -> Result<bool, RewriteError> {
        Ok(self.using_permalinks(s) && self.using_index_permalinks(s)? != IndexPermalinks::Yes)
    }

    /// `WP_Rewrite::preg_index()`: the replacement reference for capture `number` (`"0"` matches is empty, as PHP's
    /// `empty()` has it).
    pub fn preg_index(&self, s: &RewriteState, number: &str) -> String {
        if php_empty(s.matches.as_bytes()) {
            format!("${number}")
        } else {
            format!("${}[{number}]", s.matches)
        }
    }
}

impl Rewrite for RewriteService {
    fn using_permalinks(&self, s: &RewriteState) -> bool {
        RewriteService::using_permalinks(self, s)
    }

    /// Loads the state from the bound source (in PHP, `$wp_rewrite`), resolves the URL, and stores the state back
    /// when `wp_rewrite_rules()` changed it.
    fn url_to_postid(&self, url: &str) -> Result<u64, RewriteError> {
        let source = self.deps.state.clone();
        let mut state = source.load()?;
        let before = state.clone();
        let id = RewriteService::url_to_postid(self, &mut state, source.as_ref(), url);
        if state != before {
            source.store(&state);
        }
        id
    }
}

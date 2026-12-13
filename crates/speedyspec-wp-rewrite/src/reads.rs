//! `WP_Rewrite`'s small reads over a [`RewriteState`]: which permalink style is in use, and `preg_index()`.

use regex::bytes::RegexBuilder;
use speedyspec_wp_rewrite_contracts::{Rewrite, RewriteError, RewriteState};

use crate::RewriteService;

/// `using_index_permalinks()`'s answer. WordPress returns `preg_match()`'s result, which is an integer or `false`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IndexPermalinks {
    /// The structure does not start with the index file (`preg_match` returned 0).
    No,
    /// The structure starts with the index file (`preg_match` returned 1).
    Yes,
    /// The index, unescaped, is not a pattern Rust can answer for: PCRE decides, and warns as WordPress does.
    InvalidPattern,
}

impl RewriteService {
    /// `WP_Rewrite::using_permalinks()`: a permalink structure is set.
    pub fn using_permalinks(&self, s: &RewriteState) -> bool {
        !s.permalink_structure.is_empty()
    }

    /// `WP_Rewrite::using_index_permalinks()` for a non-empty structure: `preg_match( '#^/*' . $index . '#', ... )`,
    /// with the index left unescaped, as WordPress does. An empty structure is the caller's `false`.
    pub fn using_index_permalinks(&self, s: &RewriteState) -> IndexPermalinks {
        // A `#` in the index ends the PCRE pattern early; Rust cannot say what PCRE does with the rest.
        if s.index.contains('#') {
            return IndexPermalinks::InvalidPattern;
        }
        match RegexBuilder::new(&format!("^/*{}", s.index))
            .unicode(false)
            .build()
        {
            Ok(re) if re.is_match(s.permalink_structure.as_bytes()) => IndexPermalinks::Yes,
            Ok(_) => IndexPermalinks::No,
            Err(_) => IndexPermalinks::InvalidPattern,
        }
    }

    /// `WP_Rewrite::using_mod_rewrite_permalinks()`: permalinks without the index file in them. An index Rust cannot
    /// compile counts as not index permalinks here; the PHP binding asks PCRE instead.
    pub fn using_mod_rewrite_permalinks(&self, s: &RewriteState) -> bool {
        self.using_permalinks(s) && self.using_index_permalinks(s) != IndexPermalinks::Yes
    }

    /// `WP_Rewrite::preg_index()`: the replacement reference for capture `number`.
    pub fn preg_index(&self, s: &RewriteState, number: &str) -> String {
        if s.matches.is_empty() {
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

    fn url_to_postid(&self, _url: &str) -> Result<u64, RewriteError> {
        // Task 8 ports it.
        Err(RewriteError::new("url_to_postid is not ported yet"))
    }
}

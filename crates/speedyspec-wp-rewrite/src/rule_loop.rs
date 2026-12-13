//! WordPress's own rule loop from `WP::parse_request`, for the rules the router cannot match: a rule no Rust engine
//! compiles, or a rule set whose keys are not UTF-8. Each such rule is matched by a [`RuleMatcher`] (Strategy), which
//! in PHP is PCRE itself, so its semantics, warnings and capture arrays are PHP's own.

use speedyspec_router::WpSubject;
use speedyspec_router::wordpress::php_urldecode_bytes;
use speedyspec_routing::{GuardAnswer, Rule, RuleGuard};

use crate::RewriteError;

/// `preg_match()`'s three answers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PregMatch {
    /// `1`, with `$matches` (index 0 is the whole match). PHP leaves out trailing groups that did not take part.
    Matched(Vec<Option<Vec<u8>>>),
    /// `0`.
    NoMatch,
    /// `false`: the pattern is not valid PCRE (PHP has warned).
    Failed,
}

/// Matches one pattern as `preg_match( "#^$pattern#", $subject, $matches )` does (Strategy).
///
/// Patterns and subjects are bytes: rule keys need not be UTF-8, and a URL-decoded path often is not.
pub trait RuleMatcher {
    fn captures(&self, pattern: &[u8], subject: &[u8]) -> Result<PregMatch, RewriteError>;
}

/// A rule as PHP holds it, as bytes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RawRule {
    pub pattern: Vec<u8>,
    pub query: Vec<u8>,
}

/// A rule the loop matched: the rule and `matched_query` (`addslashes( WP_MatchesMapRegex::apply( ... ) )`). The
/// caller parses the query with PHP's own `parse_str()` for `perma_query_vars`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LoopMatch {
    pub matched_rule: Vec<u8>,
    pub matched_query: Vec<u8>,
}

/// What matching a request against a given rule set gives `WP::parse_request`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RulesOutcome {
    /// There are no rules: `parse_request` does no permalink matching.
    NoRewrite,
    /// No rule matched.
    NoMatch,
    /// The router matched a rule, its query variables parsed in Rust.
    Matched(speedyspec_routing::RuleMatch),
    /// WordPress's loop matched a rule; `perma_query_vars` is left to PHP's `parse_str()`.
    MatchedQuery(LoopMatch),
}

/// What trying one rule gives the loop.
pub(crate) enum Step {
    Matched(LoopMatch),
    /// No match, or the verbose page guard rejected the match: the loop goes on (`continue`).
    Next,
}

/// PHP's `empty()` for a string: `""` and `"0"`.
pub(crate) fn php_empty(value: &[u8]) -> bool {
    value.is_empty() || value == b"0"
}

/// True when rule `pattern` makes `$request_match` become `file/path` (it stays so for every later rule).
pub(crate) fn anchors(pattern: &[u8], subject: &WpSubject) -> bool {
    let file = subject.requested_file.as_bytes();
    !php_empty(file)
        && pattern.starts_with(file)
        && subject.requested_file != subject.requested_path
}

/// Which `preg_match()` calls a loop makes for one rule.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Tries {
    /// `parse_request`: the path, then the path URL-decoded.
    RawThenDecoded,
    /// `url_to_postid()`: the path alone.
    Raw,
}

/// The loop's body for one rule: `preg_match()` against `request_match` (then against it URL-decoded, for
/// [`Tries::RawThenDecoded`]), then the verbose page guard.
pub(crate) fn try_rule(
    pattern: &[u8],
    query: &[u8],
    request_match: &str,
    matcher: &dyn RuleMatcher,
    guard: &dyn RuleGuard,
    tries: Tries,
) -> Result<Step, RewriteError> {
    let captures = match matcher.captures(pattern, request_match.as_bytes())? {
        PregMatch::Matched(captures) => captures,
        PregMatch::NoMatch | PregMatch::Failed if tries == Tries::Raw => return Ok(Step::Next),
        // WordPress runs the second preg_match() whatever the first returned, so an invalid pattern warns twice.
        PregMatch::NoMatch | PregMatch::Failed => {
            match matcher.captures(pattern, &php_urldecode_bytes(request_match))? {
                PregMatch::Matched(captures) => captures,
                PregMatch::NoMatch | PregMatch::Failed => return Ok(Step::Next),
            }
        }
    };
    let rule = Rule {
        pattern: String::from_utf8_lossy(pattern).into_owned(),
        query: String::from_utf8_lossy(query).into_owned(),
    };
    let text: Vec<Option<String>> = captures
        .iter()
        .map(|c| c.as_ref().map(|c| String::from_utf8_lossy(c).into_owned()))
        .collect();
    match guard.check(&rule, &text) {
        GuardAnswer::Accept => Ok(Step::Matched(LoopMatch {
            matched_rule: pattern.to_vec(),
            matched_query: matched_query(query, &captures),
        })),
        GuardAnswer::Reject => Ok(Step::Next),
        GuardAnswer::Unavailable => Err(unanswered(&rule.pattern)),
    }
}

pub(crate) fn unanswered(pattern: &str) -> RewriteError {
    RewriteError::new(format!(
        "the rule guard could not answer for the matched rule {pattern:?}"
    ))
}

/// `parse_request`'s whole loop over `rules`, from the first rule: the empty path matches only the rule `$`;
/// otherwise each rule in order, `$request_match` becoming `file/path` once a rule begins with the requested file.
pub(crate) fn wordpress_loop(
    rules: &[RawRule],
    subject: &WpSubject,
    matcher: &dyn RuleMatcher,
    guard: &dyn RuleGuard,
) -> Result<RulesOutcome, RewriteError> {
    if rules.is_empty() {
        return Ok(RulesOutcome::NoRewrite);
    }
    if php_empty(subject.requested_path.as_bytes()) {
        // An empty request could only match against ^$ regex.
        return Ok(match rules.iter().find(|rule| rule.pattern == b"$") {
            Some(rule) => RulesOutcome::MatchedQuery(LoopMatch {
                matched_rule: b"$".to_vec(),
                matched_query: matched_query(&rule.query, &[Some(Vec::new())]),
            }),
            None => RulesOutcome::NoMatch,
        });
    }
    let anchored = format!("{}/{}", subject.requested_file, subject.requested_path);
    let mut request_match = subject.requested_path.as_str();
    for rule in rules {
        if anchors(&rule.pattern, subject) {
            request_match = &anchored;
        }
        if let Step::Matched(found) =
            try_rule(&rule.pattern, &rule.query, request_match, matcher, guard, Tries::RawThenDecoded)?
        {
            return Ok(RulesOutcome::MatchedQuery(found));
        }
    }
    Ok(RulesOutcome::NoMatch)
}

/// A matched rule's query as `parse_request` builds `matched_query`: `preg_replace( '!^.+\?!', '', $query )`, then
/// `addslashes( WP_MatchesMapRegex::apply( $query, $matches ) )`.
pub fn matched_query(query: &[u8], captures: &[Option<Vec<u8>>]) -> Vec<u8> {
    addslashes(&matches_map(after_question_mark(query), captures))
}

/// `preg_replace( '!^.+\?!', '', $query )`: greedy, and `.` stops at a newline, so everything through the last `?`
/// of the first line goes, unless that `?` is the first byte.
fn after_question_mark(query: &[u8]) -> &[u8] {
    let line_end = query
        .iter()
        .position(|&b| b == b'\n')
        .unwrap_or(query.len());
    match query[..line_end].iter().rposition(|&b| b == b'?') {
        Some(i) if i > 0 => &query[i + 1..],
        _ => query,
    }
}

/// `WP_MatchesMapRegex::apply()`: each `$matches[N]` (`N` not starting with `0`) replaced by the URL-encoded capture,
/// or by nothing when there is no capture `N`.
fn matches_map(subject: &[u8], captures: &[Option<Vec<u8>>]) -> Vec<u8> {
    matches_map_with(subject, |n| captures.get(n).and_then(Option::as_deref))
}

/// [`matches_map`] over captures looked up by index (a PHP array may have any integer key), byte for byte.
pub fn matches_map_with<'a>(
    subject: &[u8],
    capture: impl Fn(usize) -> Option<&'a [u8]>,
) -> Vec<u8> {
    const OPEN: &[u8] = b"$matches[";
    let mut out = Vec::with_capacity(subject.len());
    let mut i = 0;
    while i < subject.len() {
        if subject[i..].starts_with(OPEN) {
            let start = i + OPEN.len();
            let digits = subject[start..]
                .iter()
                .take_while(|b| b.is_ascii_digit())
                .count();
            let close = start + digits;
            if digits > 0 && subject[start] != b'0' && subject.get(close) == Some(&b']') {
                // PHP's (int) saturates; no capture array is that long.
                let index = std::str::from_utf8(&subject[start..close])
                    .ok()
                    .and_then(|d| d.parse::<usize>().ok())
                    .unwrap_or(usize::MAX);
                if let Some(value) = capture(index) {
                    out.extend_from_slice(&urlencode(value));
                }
                i = close + 1;
                continue;
            }
        }
        out.push(subject[i]);
        i += 1;
    }
    out
}

/// PHP's `urlencode()` over bytes: alphanumerics and `-_.` kept, space as `+`, every other byte as `%XX`.
fn urlencode(value: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(value.len());
    for &b in value {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' => out.push(b),
            b' ' => out.push(b'+'),
            _ => out.extend_from_slice(format!("%{b:02X}").as_bytes()),
        }
    }
    out
}

/// PHP's `addslashes()` over bytes: a backslash before `'`, `"` and `\`, and NUL as `\0`.
fn addslashes(value: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(value.len());
    for &b in value {
        match b {
            b'\'' | b'"' | b'\\' => out.extend_from_slice(&[b'\\', b]),
            0 => out.extend_from_slice(b"\\0"),
            b => out.push(b),
        }
    }
    out
}

/// `preg_match( '/pagename=\$matches\[([0-9]+)\]/', $query, $varmatch )`'s capture: the capture a verbose page rule
/// names as the page path.
pub fn verbose_page_index(query: &str) -> Option<usize> {
    const NEEDLE: &str = "pagename=$matches[";
    query.match_indices(NEEDLE).find_map(|(at, _)| {
        let start = at + NEEDLE.len();
        let digits = query[start..].bytes().take_while(u8::is_ascii_digit).count();
        (digits > 0 && query[start + digits..].starts_with(']'))
            .then(|| query[start..start + digits].parse().ok())
            .flatten()
    })
}

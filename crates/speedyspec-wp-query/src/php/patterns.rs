//! `preg_*` over PCRE2 (the static PHP's own version, `vendor/pcre2-sys`) with WordPress's exact patterns, in byte
//! mode as WordPress writes them (no `u` modifier).
//!
//! Each pattern is WordPress's literal, its delimiters dropped (PCRE2 takes the body), compiled once. The one
//! modifier among them, `i`, is written inline as `(?i)`, which PCRE2 reads as PHP reads the modifier.

use std::sync::OnceLock;

use pcre2::bytes::{Regex, RegexBuilder};
use speedyspec_php_serialize::semantics::to_php_string;
use speedyspec_php_serialize::{PhpKey, PhpValue};
use speedyspec_wp_query_contracts::{ObjectStrings, QueryError};

use super::type_error;
use crate::walk::interpolate;

/// A WordPress pattern, compiled on first use.
pub(crate) struct Pattern {
    /// The pattern as WordPress writes it, delimiters included (for the docs and the errors).
    pub(crate) source: &'static str,
    body: &'static str,
    compiled: OnceLock<Regex>,
}

impl Pattern {
    const fn new(source: &'static str, body: &'static str) -> Pattern {
        Pattern {
            source,
            body,
            compiled: OnceLock::new(),
        }
    }

    fn regex(&self) -> &Regex {
        self.compiled.get_or_init(|| {
            RegexBuilder::new()
                .jit_if_available(true)
                .build(self.body)
                .unwrap_or_else(|e| panic!("WordPress's pattern {} compiles: {e}", self.source))
        })
    }

    /// `preg_replace( $pattern, $replacement, $subject )` of bytes, `replacement` taken literally (no WordPress
    /// replacement here holds a back-reference).
    pub(crate) fn replace_bytes(
        &self,
        subject: &[u8],
        replacement: &[u8],
    ) -> Result<Vec<u8>, QueryError> {
        let mut out = Vec::with_capacity(subject.len());
        let mut last = 0;
        for found in self.regex().find_iter(subject) {
            let found = found.map_err(|e| QueryError::Thrown {
                class: "Error".into(),
                message: format!("preg_replace() of {} failed: {e}", self.source),
            })?;
            out.extend_from_slice(&subject[last..found.start()]);
            out.extend_from_slice(replacement);
            last = found.end();
        }
        out.extend_from_slice(&subject[last..]);
        Ok(out)
    }

    /// `preg_match( $pattern, $subject )` of bytes: whether it matches.
    pub(crate) fn is_match(&self, subject: &[u8]) -> Result<bool, QueryError> {
        self.regex()
            .is_match(subject)
            .map_err(|e| QueryError::Thrown {
                class: "Error".into(),
                message: format!("preg_match() of {} failed: {e}", self.source),
            })
    }

    /// `preg_match_all( $pattern, $subject, $matches )` of bytes: `$matches[0]`, every match in order.
    pub(crate) fn find_all(&self, subject: &[u8]) -> Result<Vec<Vec<u8>>, QueryError> {
        self.regex()
            .find_iter(subject)
            .map(|found| {
                found
                    .map(|m| m.as_bytes().to_vec())
                    .map_err(|e| QueryError::Thrown {
                        class: "Error".into(),
                        message: format!("preg_match_all() of {} failed: {e}", self.source),
                    })
            })
            .collect()
    }

    /// `preg_match( $pattern, $subject, $matches )` of bytes: `$matches[ $group ]` of the first match, `None` where
    /// nothing matches.
    pub(crate) fn capture(
        &self,
        subject: &[u8],
        group: usize,
    ) -> Result<Option<Vec<u8>>, QueryError> {
        let captures = self
            .regex()
            .captures(subject)
            .map_err(|e| QueryError::Thrown {
                class: "Error".into(),
                message: format!("preg_match() of {} failed: {e}", self.source),
            })?;
        Ok(captures.map(|c| c.get(group).map_or(Vec::new(), |m| m.as_bytes().to_vec())))
    }

    /// `preg_split( $pattern, $subject )` of bytes (no limit, no flags): the pieces between the matches, the empty
    /// ones included, as a list.
    pub(crate) fn split(&self, subject: &[u8]) -> Result<PhpValue, QueryError> {
        let mut pieces = Vec::new();
        let mut last = 0;
        for found in self.regex().find_iter(subject) {
            let found = found.map_err(|e| QueryError::Thrown {
                class: "Error".into(),
                message: format!("preg_split() of {} failed: {e}", self.source),
            })?;
            pieces.push(PhpValue::Str(subject[last..found.start()].to_vec()));
            last = found.end();
        }
        pieces.push(PhpValue::Str(subject[last..].to_vec()));
        Ok(super::list(pieces))
    }
}

/// `'|[^0-9,-]|'`: what `parse_query()` strips from `cat` (class-wp-query.php L897).
pub(crate) static CAT: Pattern = Pattern::new("|[^0-9,-]|", "[^0-9,-]");

/// `'/[,\s]+/'`: a comma or white space separated list (class-wp-meta-query.php L767, class-wp-query.php L1272).
pub(crate) static LIST: Pattern = Pattern::new("/[,\\s]+/", "[,\\s]+");

/// `'/[\s,]+/'`: `wp_parse_list()`'s separators (functions.php L5140), as `wp_parse_id_list()` splits a string.
pub(crate) static ID_LIST: Pattern = Pattern::new("/[\\s,]+/", "[\\s,]+");

/// `'|[^0-9]|'`: what `parse_query()` strips from `m` (L895).
pub(crate) static DIGITS: Pattern = Pattern::new("|[^0-9]|", "[^0-9]");

/// `'|[^a-z0-9_,-]|'`: what `parse_query()` strips from a string `post_status` (L1158).
pub(crate) static POST_STATUS: Pattern = Pattern::new("|[^a-z0-9_,-]|", "[^a-z0-9_,-]");

/// `'/^[^%]*%(?:postname)%/'`: a permalink structure whose first tag is `%postname%` (L1099).
pub(crate) static POSTNAME_FIRST: Pattern =
    Pattern::new("/^[^%]*%(?:postname)%/", "^[^%]*%(?:postname)%");

/// `'/[+]+/'`: a taxonomy query var's `+` separator (L1242).
pub(crate) static TERMS_AND: Pattern = Pattern::new("/[+]+/", "[+]+");

/// `'/[,]+/'`: a taxonomy query var's `,` separator (L1256).
pub(crate) static TERMS_IN: Pattern = Pattern::new("/[,]+/", "[,]+");

/// `'/[,\r\n\t ]+/'`: the `tag` list separator (L1358).
pub(crate) static TAGS_IN: Pattern = Pattern::new("/[,\\r\\n\\t ]+/", "[,\\r\\n\\t ]+");

/// `'/[+\r\n\t ]+/'`: the `tag` all-of separator (L1363).
pub(crate) static TAGS_AND: Pattern = Pattern::new("/[+\\r\\n\\t ]+/", "[+\\r\\n\\t ]+");

/// `'/".*?("|$)|((?<=[\t ",+])|^)[^\t ",+]+/'`: `parse_search()`'s tokenizer, a quoted phrase (to its closing quote
/// or the end) or a run of anything but tabs, spaces, quotes, commas and pluses (L1472).
pub(crate) static SEARCH_TOKENS: Pattern = Pattern::new(
    "/\".*?(\"|$)|((?<=[\\t \",+])|^)[^\\t \",+]+/",
    "\".*?(\"|$)|((?<=[\\t \",+])|^)[^\\t \",+]+",
);

/// `'/^".+"$/'`: a search term that is a quoted phrase (L1587).
pub(crate) static QUOTED_TERM: Pattern = Pattern::new("/^\".+\"$/", "^\".+\"$");

/// `'/^[a-z\-]$/i'`: a one-letter search term, or a dash (L1594).
pub(crate) static ONE_LETTER: Pattern = Pattern::new("/^[a-z\\-]$/i", "(?i)^[a-z\\-]$");

/// `'/(?:\s|^)\-/'`: a search holding an excluded term (L1670).
pub(crate) static EXCLUDED_TERM: Pattern = Pattern::new("/(?:\\s|^)\\-/", "(?:\\s|^)\\-");

/// `'/RAND\(([0-9]+)\)/i'`: `RAND()` with a seed in an orderby (L1767).
pub(crate) static RAND_SEED: Pattern =
    Pattern::new("/RAND\\(([0-9]+)\\)/i", "(?i)RAND\\(([0-9]+)\\)");

/// `preg_replace( $pattern, $replacement, $subject )` with `subject` as PHP takes an `array|string` parameter: an
/// array replaced entry by entry (keys kept, each entry converted as interpolation converts it: an array is
/// `Array`, a `Stringable` object its `__toString()`, any other object PHP's `Error`); a scalar or null converted
/// to a string; a `Stringable` object its `__toString()`, and any other object the `TypeError`.
pub(crate) fn preg_replace(
    strings: &dyn ObjectStrings,
    pattern: &Pattern,
    replacement: &[u8],
    subject: &PhpValue,
) -> Result<PhpValue, QueryError> {
    match subject {
        PhpValue::Array(items) => {
            let mut out: Vec<(PhpKey, PhpValue)> = Vec::with_capacity(items.len());
            for (key, value) in items {
                let text = interpolate(strings, value)?;
                out.push((
                    key.clone(),
                    PhpValue::Str(pattern.replace_bytes(&text, replacement)?),
                ));
            }
            Ok(PhpValue::Array(out))
        }
        PhpValue::Object { .. } | PhpValue::Custom { .. } | PhpValue::Enum { .. } => {
            let error = || type_error("preg_replace", 3, "subject", "array|string", subject);
            let text = match subject {
                PhpValue::Enum { .. } => return Err(error()),
                _ => strings.to_string(subject)?.ok_or_else(error)?,
            };
            Ok(PhpValue::Str(pattern.replace_bytes(&text, replacement)?))
        }
        other => Ok(PhpValue::Str(
            pattern.replace_bytes(&to_php_string(other), replacement)?,
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::php::{list, string};
    use crate::walk::NoObjectStrings;

    #[test]
    fn the_cat_pattern_strips_as_php_does() {
        let replace = |v: PhpValue| preg_replace(&NoObjectStrings, &CAT, b"", &v).unwrap();
        assert_eq!(replace(string("a1b,-2c")), string("1,-2"));
        assert_eq!(replace(string("%2C5")), string("25"));
        assert_eq!(
            replace(list(vec![string("1,a"), string(" -2")])),
            list(vec![string("1,"), string("-2")])
        );
        assert_eq!(
            replace(list(vec![list(vec![string("1")])])),
            list(vec![string("")])
        );
    }
}

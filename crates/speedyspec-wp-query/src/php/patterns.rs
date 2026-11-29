//! `preg_*` over PCRE2 (the static PHP's own version, `vendor/pcre2-sys`) with WordPress's exact patterns, in byte
//! mode as WordPress writes them (no `u` modifier).
//!
//! Each pattern is WordPress's literal, its delimiters dropped (PCRE2 takes the body; none of these has a
//! modifier), compiled once.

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
}

/// `'|[^0-9,-]|'`: what `parse_query()` strips from `cat` (class-wp-query.php L897).
pub(crate) static CAT: Pattern = Pattern::new("|[^0-9,-]|", "[^0-9,-]");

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

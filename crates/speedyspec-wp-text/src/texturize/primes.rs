//! `wptexturize_primes()`: tells primes (9′) from closing quotes.

use memchr::memmem;

use crate::preg::{Pattern, PregError, preg_replace};
use crate::strings::replace_one;

const FLAG: &[u8] = b"<!--wp-prime-or-quote-->";

/// The four patterns `wptexturize_primes()` builds for one needle and spaces fragment.
pub(crate) struct PrimePatterns {
    needle: Vec<u8>,
    quote: Pattern,
    prime: Pattern,
    flag_after_digit: Pattern,
    flag_no_digit: Pattern,
}

impl PrimePatterns {
    pub(crate) fn new(needle: &[u8], spaces: &[u8]) -> Result<PrimePatterns, PregError> {
        // WordPress puts the needle into both patterns as it is, unquoted.
        let mut quote = b"/".to_vec();
        quote.extend_from_slice(needle);
        quote.extend_from_slice(br"(?=\Z|[.,:;!?)}\-\]]|&gt;|");
        quote.extend_from_slice(spaces);
        quote.extend_from_slice(b")/");
        let mut prime = br"/(?<=\d)".to_vec();
        prime.extend_from_slice(needle);
        prime.push(b'/');
        Ok(PrimePatterns {
            needle: needle.to_vec(),
            quote: Pattern::try_php(&quote)?,
            prime: Pattern::try_php(&prime)?,
            flag_after_digit: Pattern::php(r"/(?<=\d)<!--wp-prime-or-quote-->/"),
            flag_no_digit: Pattern::php(r"/(?<!\d)<!--wp-prime-or-quote-->/"),
        })
    }
}

fn replace(
    pattern: &Pattern,
    text: Vec<u8>,
    replacement: &[u8],
) -> Result<(Vec<u8>, usize), PregError> {
    let (out, count) = preg_replace(pattern, &text, replacement, None)?;
    Ok((if count == 0 { text } else { out.into_owned() }, count))
}

fn count(haystack: &[u8], needle: &[u8]) -> usize {
    if needle.is_empty() {
        0
    } else {
        memmem::find_iter(haystack, needle).count()
    }
}

/// `wptexturize_primes( $haystack, $needle, $prime, $open_quote, $close_quote )`.
pub(crate) fn wptexturize_primes(
    haystack: &[u8],
    patterns: &PrimePatterns,
    prime: &[u8],
    open_quote: &[u8],
    close_quote: &[u8],
) -> Result<Vec<u8>, PregError> {
    let needle = &patterns.needle[..];
    let mut sentences: Vec<Vec<u8>> = Vec::new();
    let mut rest = haystack;
    // An empty separator would match forever; the public entry rejects it, as explode() does.
    debug_assert!(!open_quote.is_empty());
    while let Some(at) = memmem::find(rest, open_quote).filter(|_| !open_quote.is_empty()) {
        sentences.push(rest[..at].to_vec());
        rest = &rest[at + open_quote.len()..];
    }
    sentences.push(rest.to_vec());
    for (key, sentence) in sentences.iter_mut().enumerate() {
        if memmem::find(sentence, needle).is_none() {
            continue;
        }
        let mut s = std::mem::take(sentence);
        if key != 0 && count(&s, close_quote) == 0 {
            let (flagged, found) = replace(&patterns.quote, s, FLAG)?;
            s = flagged;
            if found > 1 {
                let (closed, closed_count) = replace(&patterns.flag_no_digit, s, close_quote)?;
                s = closed;
                if closed_count == 0 {
                    let flag_period = [FLAG, b"."].concat();
                    let pos = memmem::rfind(&s, &flag_period)
                        .or_else(|| memmem::rfind(&s, FLAG))
                        .unwrap_or(0);
                    s.splice(
                        pos..(pos + FLAG.len()).min(s.len()),
                        close_quote.iter().copied(),
                    );
                }
                s = replace(&patterns.prime, s, prime)?.0;
                s = replace(&patterns.flag_after_digit, s, prime)?.0;
                s = replace_one(&s, FLAG, close_quote).into_owned();
            } else if found == 1 {
                s = replace_one(&s, FLAG, close_quote).into_owned();
                s = replace(&patterns.prime, s, prime)?.0;
            } else {
                s = replace(&patterns.prime, s, prime)?.0;
            }
        } else {
            s = replace(&patterns.prime, s, prime)?.0;
            s = replace(&patterns.quote, s, close_quote)?.0;
        }
        if needle == b"\"" && memchr::memchr(b'"', &s).is_some() {
            s = replace_one(&s, b"\"", close_quote).into_owned();
        }
        *sentence = s;
    }
    Ok(sentences.join(open_quote))
}

/// `wptexturize_primes( $haystack, $needle, $prime, $open_quote, $close_quote )` for any needle, with `spaces` as
/// `wp_spaces_regexp()` gives it.
///
/// @param haystack
///     The text.
/// @param needle
///     The quote character (`'` or `"` in WordPress's own calls), put into the patterns unquoted, as WordPress does.
/// @param prime
///     The prime's replacement.
/// @param open_quote
///     The opening quote, which splits the text into sentences.
/// @param close_quote
///     The closing quote's replacement.
/// @param spaces
///     `wp_spaces_regexp()`.
/// @return
///     The text with primes and closing quotes; an error when the needle or spaces make an invalid pattern.
pub fn wptexturize_primes_with(
    haystack: &[u8],
    needle: &[u8],
    prime: &[u8],
    open_quote: &[u8],
    close_quote: &[u8],
    spaces: &[u8],
) -> Result<Vec<u8>, PrimesError> {
    // explode( $open_quote, $haystack ) rejects an empty separator before anything else runs.
    if open_quote.is_empty() {
        return Err(PrimesError::EmptyOpenQuote);
    }
    let patterns = PrimePatterns::new(needle, spaces).map_err(PrimesError::Preg)?;
    wptexturize_primes(haystack, &patterns, prime, open_quote, close_quote)
        .map_err(PrimesError::Preg)
}

/// Why `wptexturize_primes_with()` failed.
#[derive(Debug)]
pub enum PrimesError {
    /// `$open_quote` was empty: WordPress's `explode()` throws a `ValueError`.
    EmptyOpenQuote,
    /// A pattern built from `$needle` did not compile, or PCRE failed.
    Preg(PregError),
}

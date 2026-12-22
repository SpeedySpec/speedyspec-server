//! `wptexturize()`: curly quotes, dashes, ellipses and the rest, outside tags, shortcodes and code.

use std::borrow::Cow;

use speedyspec_wp_shortcode_contracts::{TagName, preg_quote, shortcode_tag_alternation};

use crate::preg::PregError;

mod hand;
mod pcre;
mod primes;
mod tables;

pub use hand::HandTexturizer;
pub use pcre::{PcreTexturizer, texturize_split_regex};
pub use primes::{PrimesError, wptexturize_primes_with};
pub use tables::TexturizeTables;

/// What one `wptexturize()` call reads besides its text: the filtered lists of elements and shortcodes to leave
/// alone, and the registered shortcode names.
pub struct TexturizeScope<'s> {
    /// `no_texturize_tags`, after its filter: string entries only.
    pub no_texturize_tags: &'s [Vec<u8>],
    /// `no_texturize_shortcodes`, after its filter: string entries only.
    pub no_texturize_shortcodes: &'s [Vec<u8>],
    /// The registered shortcodes, in registration order.
    pub shortcode_tags: &'s [TagName],
}

/// A way of running `wptexturize()` over prepared tables.
///
/// [`PcreTexturizer`] runs WordPress's own patterns and is the reference; a faster implementation must give the
/// same bytes.
pub trait Texturizer {
    /// Texturizes `text`.
    ///
    /// @param text
    ///     The text.
    /// @param tables
    ///     The translated replacement tables.
    /// @param scope
    ///     The lists and shortcode names for this call.
    /// @return
    ///     The texturized text, borrowed when nothing changed; an error when a pattern built from a filtered
    ///     spaces fragment fails.
    fn texturize<'a>(
        &self,
        text: &'a [u8],
        tables: &TexturizeTables,
        scope: &TexturizeScope<'_>,
    ) -> Result<Cow<'a, [u8]>, PregError>;
}

/// `_get_wptexturize_shortcode_regex()`: a pattern (no delimiters) for the registered shortcodes among `tags`.
///
/// @param tags
///     The shortcode names found in the text, in registration order.
/// @return
///     The pattern source.
pub fn texturize_shortcode_regex(tags: &[TagName]) -> Vec<u8> {
    shortcode_regex_around(&shortcode_tag_alternation(tags))
}

/// `_get_wptexturize_shortcode_regex( $tagnames )` for any names, as WordPress builds it: each name through
/// `preg_quote()`, joined with `|`.
///
/// @param names
///     The names, as strings.
/// @return
///     The pattern source (no delimiters).
pub fn texturize_shortcode_regex_for(names: &[Vec<u8>]) -> Vec<u8> {
    let alternation = names
        .iter()
        .map(|n| preg_quote(n))
        .collect::<Vec<_>>()
        .join(&b'|');
    shortcode_regex_around(&alternation)
}

fn shortcode_regex_around(alternation: &[u8]) -> Vec<u8> {
    let mut regex = br"\[[\/\[]?(?:".to_vec();
    regex.extend_from_slice(alternation);
    regex.extend_from_slice(br")(?=[\s\]\/])(?:[^\[\]<>]+|<[^\[\]>]*>)*+\]\]?");
    regex
}

/// What `_wptexturize_pushpop_element()` reads from an element or shortcode: whether it opens, and its name. `None`
/// when it closes and the stack is empty, where WordPress stops.
///
/// @param text
///     The element (`<code ...>`, `</code>`) or shortcode (`[x]`, `[/x]`).
/// @param stack_is_empty
///     Whether the stack of open elements is empty.
/// @return
///     `(opening, name)`.
pub fn pushpop_name(text: &[u8], stack_is_empty: bool) -> Option<(bool, &[u8])> {
    let (opening, offset) = if text.len() > 1 && text[1] != b'/' {
        (true, 1)
    } else if stack_is_empty {
        return None;
    } else {
        (false, 2)
    };
    let length = match memchr::memchr(b' ', text) {
        Some(space) => space as i64 - offset,
        None => -1,
    };
    Some((
        opening,
        speedyspec_wp_utf8::php_substr(text, offset, Some(length)),
    ))
}

/// `_wptexturize_pushpop_element()`: keeps the stack of open elements (or shortcodes) whose content is left alone.
pub(crate) fn pushpop_element(text: &[u8], stack: &mut Vec<Vec<u8>>, disabled: &[Vec<u8>]) {
    let Some((opening, tag)) = pushpop_name(text, stack.is_empty()) else {
        return;
    };
    if disabled.iter().any(|d| d == tag) {
        if opening {
            stack.push(tag.to_vec());
        } else if stack.last().is_some_and(|last| last == tag) {
            stack.pop();
        }
    }
}

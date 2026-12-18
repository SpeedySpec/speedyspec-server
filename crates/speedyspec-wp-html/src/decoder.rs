//! `WP_HTML_Decoder`.

use std::borrow::Cow;

use speedyspec_wp_html_contracts::{CaseSensitivity, DecodeContext, HtmlDecoding};
use speedyspec_wp_html_syntax as syntax;

/// `WP_HTML_Decoder`: every method is `speedyspec-wp-html-syntax`'s function of the same job.
#[derive(Clone, Copy, Debug, Default)]
pub struct Decoder;

impl HtmlDecoding for Decoder {
    fn decode<'a>(&self, context: DecodeContext, text: &'a [u8]) -> Cow<'a, [u8]> {
        syntax::decode(context, text)
    }

    fn read_character_reference(
        &self,
        context: DecodeContext,
        text: &[u8],
        at: usize,
    ) -> Option<(Vec<u8>, usize)> {
        syntax::read_character_reference(context, text, at)
    }

    fn code_point_to_utf8_bytes(&self, code_point: u32) -> Vec<u8> {
        syntax::code_point_to_utf8(code_point)
    }

    fn attribute_starts_with(
        &self,
        haystack: &[u8],
        search_text: &[u8],
        case_sensitivity: CaseSensitivity,
    ) -> bool {
        syntax::attribute_starts_with(haystack, search_text, case_sensitivity)
    }
}

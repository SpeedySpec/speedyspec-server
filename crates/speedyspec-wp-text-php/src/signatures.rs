//! WordPress's parameters for this crate's natives, as the pinned release (7.2-RC2) declares them: each name, and
//! for an optional parameter its default (the PHP constant expression WordPress writes), so PHP 8 named arguments
//! reach a native as they reach WordPress's function. `speedyspec-php-runtime`'s `native_signatures` test compares
//! every native with WordPress's declaration.

use speedyspec_php::ext_php_rs::builders::FunctionBuilder;
use speedyspec_php::native::{self, NativeError, Param};
use speedyspec_php_ext::Value;

/// A function's WordPress name (lowercase) and its parameters, in order: name, default when optional.
type Signature = (
    &'static str,
    &'static [(&'static str, Option<&'static str>)],
);

const SIGNATURES: &[Signature] = &[
    ("_autop_newline_preservation_helper", &[("matches", None)]),
    (
        "_sanitize_text_fields",
        &[("str", None), ("keep_newlines", Some("false"))],
    ),
    ("_deep_replace", &[("search", None), ("subject", None)]),
    ("_get_wptexturize_shortcode_regex", &[("tagnames", None)]),
    (
        "_get_wptexturize_split_regex",
        &[("shortcode_regex", Some("''"))],
    ),
    (
        "_split_str_by_whitespace",
        &[("text", None), ("goal", None)],
    ),
    (
        "_wp_specialchars",
        &[
            ("text", None),
            ("quote_style", Some("ENT_NOQUOTES")),
            ("charset", Some("false")),
            ("double_encode", Some("false")),
        ],
    ),
    ("_links_add_base", &[("m", None)]),
    ("_links_add_target", &[("m", None)]),
    ("_make_clickable_rel_attr", &[("url", None)]),
    ("_make_email_clickable_cb", &[("matches", None)]),
    ("_make_url_clickable_cb", &[("matches", None)]),
    ("_make_web_ftp_clickable_cb", &[("matches", None)]),
    ("_wp_iso_convert", &[("matches", None)]),
    (
        "antispambot",
        &[("email_address", None), ("hex_encoding", Some("0"))],
    ),
    ("backslashit", &[("value", None)]),
    ("balancetags", &[("text", None), ("force", Some("false"))]),
    ("capital_p_dangit", &[("text", None)]),
    (
        "convert_chars",
        &[("content", None), ("deprecated", Some("''"))],
    ),
    ("convert_invalid_entities", &[("content", None)]),
    ("convert_smilies", &[("text", None)]),
    ("ent2ncr", &[("text", None)]),
    ("esc_attr", &[("text", None)]),
    ("esc_html", &[("text", None)]),
    ("esc_js", &[("text", None)]),
    ("esc_textarea", &[("text", None)]),
    (
        "esc_url",
        &[
            ("url", None),
            ("protocols", Some("null")),
            ("_context", Some("'display'")),
        ],
    ),
    ("esc_url_raw", &[("url", None), ("protocols", Some("null"))]),
    ("esc_xml", &[("text", None)]),
    ("force_balance_tags", &[("text", None)]),
    (
        "format_for_editor",
        &[("text", None), ("default_editor", Some("null"))],
    ),
    (
        "format_to_edit",
        &[("content", None), ("rich_text", Some("false"))],
    ),
    ("get_html_split_regex", &[]),
    ("htmlentities2", &[("text", None)]),
    (
        "is_email",
        &[("email", None), ("deprecated", Some("false"))],
    ),
    (
        "links_add_base_url",
        &[
            ("content", None),
            ("base", None),
            ("attrs", Some("array( 'src', 'href' )")),
        ],
    ),
    (
        "links_add_target",
        &[
            ("content", None),
            ("target", Some("'_blank'")),
            ("tags", Some("array( 'a' )")),
        ],
    ),
    ("make_clickable", &[("text", None)]),
    ("maybe_hash_hex_color", &[("color", None)]),
    ("normalize_whitespace", &[("str", None)]),
    ("remove_accents", &[("text", None), ("locale", Some("''"))]),
    ("sanitize_email", &[("email", None)]),
    ("sanitize_file_name", &[("filename", None)]),
    ("sanitize_hex_color", &[("color", None)]),
    ("sanitize_hex_color_no_hash", &[("color", None)]),
    (
        "sanitize_html_class",
        &[("classname", None), ("fallback", Some("''"))],
    ),
    ("sanitize_key", &[("key", None)]),
    ("sanitize_locale_name", &[("locale_name", None)]),
    ("sanitize_mime_type", &[("mime_type", None)]),
    ("sanitize_sql_orderby", &[("orderby", None)]),
    ("sanitize_text_field", &[("str", None)]),
    ("sanitize_textarea_field", &[("str", None)]),
    (
        "sanitize_title",
        &[
            ("title", None),
            ("fallback_title", Some("''")),
            ("context", Some("'save'")),
        ],
    ),
    ("sanitize_title_for_query", &[("title", None)]),
    (
        "sanitize_title_with_dashes",
        &[
            ("title", None),
            ("raw_title", Some("''")),
            ("context", Some("'display'")),
        ],
    ),
    ("sanitize_trackback_urls", &[("to_ping", None)]),
    (
        "sanitize_url",
        &[("url", None), ("protocols", Some("null"))],
    ),
    (
        "sanitize_user",
        &[("username", None), ("strict", Some("false"))],
    ),
    ("seems_utf8", &[("str", None)]),
    ("shortcode_unautop", &[("text", None)]),
    ("tag_escape", &[("tag_name", None)]),
    ("trailingslashit", &[("value", None)]),
    ("translate_smiley", &[("matches", None)]),
    ("untrailingslashit", &[("value", None)]),
    ("url_shorten", &[("url", None), ("length", Some("35"))]),
    (
        "utf8_uri_encode",
        &[
            ("utf8_string", None),
            ("length", Some("0")),
            ("encode_ascii_characters", Some("false")),
        ],
    ),
    ("wp_basename", &[("path", None), ("suffix", Some("''"))]),
    (
        "wp_check_invalid_utf8",
        &[("text", None), ("strip", Some("false"))],
    ),
    (
        "wp_html_excerpt",
        &[("str", None), ("count", None), ("more", Some("null"))],
    ),
    ("wp_html_split", &[("input", None)]),
    ("wp_iso_descrambler", &[("subject", None)]),
    ("wp_make_link_relative", &[("link", None)]),
    ("wp_pre_kses_less_than", &[("content", None)]),
    ("wp_pre_kses_less_than_callback", &[("matches", None)]),
    ("wp_rel_callback", &[("matches", None), ("rel", None)]),
    ("wp_rel_nofollow", &[("text", None)]),
    ("wp_rel_nofollow_callback", &[("matches", None)]),
    ("wp_rel_ugc", &[("text", None)]),
    (
        "wp_replace_in_html_tags",
        &[("haystack", None), ("replace_pairs", None)],
    ),
    ("wp_slash", &[("value", None)]),
    ("wp_spaces_regexp", &[]),
    (
        "wp_specialchars_decode",
        &[("text", None), ("quote_style", Some("ENT_NOQUOTES"))],
    ),
    (
        "wp_strip_all_tags",
        &[("text", None), ("remove_breaks", Some("false"))],
    ),
    ("wp_targeted_link_rel", &[("text", None)]),
    ("wp_init_targeted_link_rel_filters", &[]),
    ("esc_sql", &[("data", None)]),
    ("wp_remove_targeted_link_rel_filters", &[]),
    ("wp_targeted_link_rel_callback", &[("matches", None)]),
    (
        "wp_trim_words",
        &[
            ("text", None),
            ("num_words", Some("55")),
            ("more", Some("null")),
        ],
    ),
    (
        "wp_truncate_slug",
        &[("slug", None), ("length", Some("200"))],
    ),
    ("wp_unslash", &[("value", None)]),
    ("wpautop", &[("text", None), ("br", Some("true"))]),
    ("wptexturize", &[("text", None), ("reset", Some("false"))]),
    (
        "wptexturize_primes",
        &[
            ("haystack", None),
            ("needle", None),
            ("prime", None),
            ("open_quote", None),
            ("close_quote", None),
        ],
    ),
    ("zeroise", &[("number", None), ("threshold", None)]),
];

/// WordPress's parameters for `name` (case-insensitive), as written; `None` when this crate declares no native
/// under that WordPress name.
pub(crate) fn signature(name: &str) -> Option<&'static [(&'static str, Option<&'static str>)]> {
    SIGNATURES
        .iter()
        .find(|(n, _)| n.eq_ignore_ascii_case(name))
        .map(|(_, params)| *params)
}

/// WordPress's parameters for `name`, as the native builder declares them.
pub(crate) fn params(name: &str) -> Option<Vec<Param>> {
    signature(name).map(|params| {
        params
            .iter()
            .map(|(param, default)| match default {
                Some(default) => Param::optional(param, default),
                None => Param::required(param),
            })
            .collect()
    })
}

/// The native `name` running `handler`, declaring WordPress's parameters when WordPress declares the function, so
/// named arguments reach it; a name of SpeedySpec's own takes any arguments.
pub(crate) fn declare(
    name: &str,
    handler: impl Fn(&[Value]) -> Result<Value, NativeError> + 'static,
) -> FunctionBuilder<'static> {
    match params(name) {
        Some(params) => native::function_with_params(name, &params, handler),
        None => native::function(name, handler),
    }
}

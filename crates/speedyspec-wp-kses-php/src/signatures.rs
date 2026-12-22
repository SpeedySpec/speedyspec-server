//! WordPress's parameters for the kses natives, as the pinned release (7.2-RC2) declares them in `kses.php` (and
//! `functions.php` for `wp_allowed_protocols()`): each name, a by-reference parameter's `&`, and an optional
//! parameter's default as WordPress writes it. `speedyspec-php-runtime`'s `native_signatures` test compares every
//! native with WordPress's declaration.

use speedyspec_php::native::Param;

/// One WordPress parameter.
#[derive(Clone, Copy)]
pub(crate) enum P {
    Required(&'static str),
    Optional(&'static str, &'static str),
    ByRef(&'static str),
}

impl P {
    const fn req(name: &'static str) -> P {
        P::Required(name)
    }

    const fn opt(name: &'static str, default: &'static str) -> P {
        P::Optional(name, default)
    }

    const fn by_ref(name: &'static str) -> P {
        P::ByRef(name)
    }

    fn param(self) -> Param {
        match self {
            P::Required(name) => Param::required(name),
            P::Optional(name, default) => Param::optional(name, default),
            P::ByRef(name) => Param::required(name).by_reference(),
        }
    }
}

const SIGNATURES: &[(&str, &[P])] = &[
    (
        "wp_kses",
        &[
            P::req("content"),
            P::req("allowed_html"),
            P::opt("allowed_protocols", "array()"),
        ],
    ),
    ("wp_kses_one_attr", &[P::req("attr"), P::req("element")]),
    ("wp_kses_allowed_html", &[P::opt("context", "''")]),
    (
        "_wp_kses_allow_note_mention_span",
        &[P::req("allowed"), P::req("context")],
    ),
    (
        "wp_kses_hook",
        &[
            P::req("content"),
            P::req("allowed_html"),
            P::req("allowed_protocols"),
        ],
    ),
    ("wp_kses_version", &[]),
    (
        "wp_kses_split",
        &[
            P::req("content"),
            P::req("allowed_html"),
            P::req("allowed_protocols"),
        ],
    ),
    ("wp_kses_uri_attributes", &[]),
    ("_wp_kses_split_callback", &[P::req("matches")]),
    (
        "wp_kses_split2",
        &[
            P::req("content"),
            P::req("allowed_html"),
            P::req("allowed_protocols"),
        ],
    ),
    (
        "wp_kses_attr",
        &[
            P::req("element"),
            P::req("attr"),
            P::req("allowed_html"),
            P::req("allowed_protocols"),
        ],
    ),
    (
        "wp_kses_attr_check",
        &[
            P::by_ref("name"),
            P::by_ref("value"),
            P::by_ref("whole"),
            P::req("vless"),
            P::req("element"),
            P::req("allowed_html"),
        ],
    ),
    (
        "wp_kses_hair",
        &[P::req("attr"), P::req("allowed_protocols")],
    ),
    ("wp_kses_attr_parse", &[P::req("element")]),
    ("wp_kses_hair_parse", &[P::req("attr")]),
    (
        "wp_kses_check_attr_val",
        &[
            P::req("value"),
            P::req("vless"),
            P::req("checkname"),
            P::req("checkvalue"),
        ],
    ),
    (
        "wp_kses_bad_protocol",
        &[P::req("content"), P::req("allowed_protocols")],
    ),
    (
        "wp_kses_no_null",
        &[P::req("content"), P::opt("options", "null")],
    ),
    ("wp_kses_stripslashes", &[P::req("content")]),
    ("wp_kses_array_lc", &[P::req("inarray")]),
    (
        "wp_kses_bad_protocol_once",
        &[
            P::req("content"),
            P::req("allowed_protocols"),
            P::opt("count", "1"),
        ],
    ),
    (
        "wp_kses_bad_protocol_once2",
        &[P::req("scheme"), P::req("allowed_protocols")],
    ),
    (
        "wp_kses_normalize_entities",
        &[P::req("content"), P::opt("context", "'html'")],
    ),
    ("wp_kses_named_entities", &[P::req("matches")]),
    ("wp_kses_xml_named_entities", &[P::req("matches")]),
    ("wp_kses_normalize_entities2", &[P::req("matches")]),
    ("wp_kses_normalize_entities3", &[P::req("matches")]),
    ("valid_unicode", &[P::req("i")]),
    ("wp_kses_decode_entities", &[P::req("content")]),
    ("_wp_kses_decode_entities_chr", &[P::req("matches")]),
    ("_wp_kses_decode_entities_chr_hexdec", &[P::req("matches")]),
    ("wp_filter_kses", &[P::req("data")]),
    ("wp_kses_data", &[P::req("data")]),
    ("wp_filter_post_kses", &[P::req("data")]),
    ("wp_kses_post", &[P::req("data")]),
    ("wp_kses_post_deep", &[P::req("data")]),
    ("wp_filter_nohtml_kses", &[P::req("data")]),
    ("kses_init_filters", &[]),
    ("kses_remove_filters", &[]),
    ("kses_init", &[]),
    (
        "safecss_filter_attr",
        &[P::req("css"), P::opt("deprecated", "''")],
    ),
    ("_wp_add_global_attributes", &[P::req("value")]),
    ("_wp_kses_allow_pdf_objects", &[P::req("url")]),
    (
        "_wp_kses_restricts_attribute_values",
        &[P::req("allowed_attributes")],
    ),
    (
        "_wp_kses_directive_binds_value_restricted_attribute",
        &[P::req("directive_name"), P::req("allowed_attributes")],
    ),
    ("wp_allowed_protocols", &[]),
];

/// WordPress's parameters for `name`, and how many a call must pass.
pub(crate) fn params(name: &str) -> (Vec<Param>, usize) {
    let params = SIGNATURES
        .iter()
        .find(|(n, _)| *n == name)
        .map_or(&[][..], |(_, params)| *params);
    let required = params
        .iter()
        .filter(|p| !matches!(p, P::Optional(..)))
        .count();
    (params.iter().map(|p| p.param()).collect(), required)
}

#[cfg(test)]
mod tests {
    use super::SIGNATURES;
    use crate::release::PORTED_FUNCTIONS;

    #[test]
    fn every_ported_function_has_a_signature() {
        let names: Vec<&str> = SIGNATURES.iter().map(|(n, _)| *n).collect();
        assert_eq!(names, PORTED_FUNCTIONS);
    }
}

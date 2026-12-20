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
    ("_wp_filter_taxonomy_base", &[("base", None)]),
    ("add_feed", &[("feedname", None), ("callback", None)]),
    (
        "add_permastruct",
        &[("name", None), ("struct", None), ("args", Some("array()"))],
    ),
    (
        "add_rewrite_endpoint",
        &[
            ("name", None),
            ("places", None),
            ("query_var", Some("true")),
        ],
    ),
    (
        "add_rewrite_rule",
        &[
            ("regex", None),
            ("query", None),
            ("after", Some("'bottom'")),
        ],
    ),
    (
        "add_rewrite_tag",
        &[("tag", None), ("regex", None), ("query", Some("''"))],
    ),
    ("flush_rewrite_rules", &[("hard", Some("true"))]),
    ("remove_permastruct", &[("name", None)]),
    ("remove_rewrite_tag", &[("tag", None)]),
    ("url_to_postid", &[("url", None)]),
    ("wp_flush_rewrite_rules_on_site_language_change", &[]),
    (
        "wp_resolve_numeric_slug_conflicts",
        &[("query_vars", Some("array()"))],
    ),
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

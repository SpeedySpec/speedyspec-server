//! WordPress's parameters for this crate's natives, as the pinned release (7.2-RC2) declares them: each name, and
//! for an optional parameter its default (the PHP constant expression WordPress writes), so PHP 8 named arguments
//! reach a native as they reach WordPress's function. `speedyspec-php-runtime`'s `native_signatures` test compares
//! every native with WordPress's declaration.

use speedyspec_hooks::Value;
use speedyspec_php::ext_php_rs::builders::FunctionBuilder;
use speedyspec_php::native::{self, NativeError, Param};

/// A function's WordPress name (lowercase) and its parameters, in order: name, default when optional.
type Signature = (
    &'static str,
    &'static [(&'static str, Option<&'static str>)],
);

const SIGNATURES: &[Signature] = &[
    (
        "add_allowed_options",
        &[("new_options", None), ("options", Some("''"))],
    ),
    (
        "add_settings_error",
        &[
            ("setting", None),
            ("code", None),
            ("message", None),
            ("type", Some("'error'")),
        ],
    ),
    (
        "add_settings_field",
        &[
            ("id", None),
            ("title", None),
            ("callback", None),
            ("page", None),
            ("section", Some("'default'")),
            ("args", Some("array()")),
        ],
    ),
    (
        "add_settings_section",
        &[
            ("id", None),
            ("title", None),
            ("callback", None),
            ("page", None),
            ("args", Some("array()")),
        ],
    ),
    ("do_settings_fields", &[("page", None), ("section", None)]),
    ("do_settings_sections", &[("page", None)]),
    (
        "get_settings_errors",
        &[("setting", Some("''")), ("sanitize", Some("false"))],
    ),
    ("option_update_filter", &[("options", None)]),
    (
        "settings_errors",
        &[
            ("setting", Some("''")),
            ("sanitize", Some("false")),
            ("hide_on_update", Some("false")),
        ],
    ),
    ("settings_fields", &[("option_group", None)]),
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

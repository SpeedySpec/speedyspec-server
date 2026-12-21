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
    ("_cleanup_header_comment", &[("str", None)]),
    ("_get_dropins", &[]),
    (
        "_get_plugin_data_markup_translate",
        &[
            ("plugin_file", None),
            ("plugin_data", None),
            ("markup", Some("true")),
            ("translate", Some("true")),
        ],
    ),
    ("_sort_uname_callback", &[("a", None), ("b", None)]),
    (
        "activate_plugin",
        &[
            ("plugin", None),
            ("redirect", Some("''")),
            ("network_wide", Some("false")),
            ("silent", Some("false")),
        ],
    ),
    (
        "activate_plugins",
        &[
            ("plugins", None),
            ("redirect", Some("''")),
            ("network_wide", Some("false")),
            ("silent", Some("false")),
        ],
    ),
    (
        "deactivate_plugins",
        &[
            ("plugins", None),
            ("silent", Some("false")),
            ("network_wide", Some("null")),
        ],
    ),
    ("get_dropins", &[]),
    (
        "get_file_data",
        &[
            ("file", None),
            ("default_headers", None),
            ("context", Some("''")),
        ],
    ),
    ("get_mu_plugins", &[]),
    (
        "get_plugin_data",
        &[
            ("plugin_file", None),
            ("markup", Some("true")),
            ("translate", Some("true")),
        ],
    ),
    ("get_plugin_files", &[("plugin", None)]),
    ("get_plugins", &[("plugin_folder", Some("''"))]),
    ("is_network_only_plugin", &[("plugin", None)]),
    ("is_plugin_active", &[("plugin", None)]),
    ("is_plugin_active_for_network", &[("plugin", None)]),
    ("is_plugin_inactive", &[("plugin", None)]),
    ("is_plugin_paused", &[("plugin", None)]),
    ("plugin_basename", &[("file", None)]),
    ("plugin_dir_path", &[("file", None)]),
    ("plugin_sandbox_scrape", &[("plugin", None)]),
    (
        "register_activation_hook",
        &[("file", None), ("callback", None)],
    ),
    (
        "register_deactivation_hook",
        &[("file", None), ("callback", None)],
    ),
    (
        "register_uninstall_hook",
        &[("file", None), ("callback", None)],
    ),
    (
        "resume_plugin",
        &[("plugin", None), ("redirect", Some("''"))],
    ),
    ("validate_active_plugins", &[]),
    ("validate_plugin", &[("plugin", None)]),
    ("validate_plugin_requirements", &[("plugin", None)]),
    (
        "wp_clean_plugins_cache",
        &[("clear_update_cache", Some("true"))],
    ),
    ("wp_get_plugin_error", &[("plugin", None)]),
    (
        "wp_get_plugin_file_editable_extensions",
        &[("plugin", None)],
    ),
    ("wp_register_plugin_realpath", &[("file", None)]),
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

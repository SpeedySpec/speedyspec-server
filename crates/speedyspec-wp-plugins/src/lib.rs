//! WordPress's plugin API rules, ported from `wp-includes/plugin.php` and `wp-admin/includes/plugin.php`.
//!
//! - [`PluginPaths`]: `plugin_basename()` and the `$wp_plugin_paths` real-path map.
//! - [`Catalog`]: `get_plugins()` (Cache-Aside over the `plugins`/`plugins` object cache entry),
//!   `get_plugin_data()`, `get_mu_plugins()`, `get_dropins()`, `_get_dropins()`, `get_plugin_files()`,
//!   `wp_get_plugin_file_editable_extensions()` and `wp_clean_plugins_cache()`, over the plugins contracts' driven
//!   ports.
//! - [`State`]: `is_plugin_active()` and its kin, `validate_plugin()`, `validate_plugin_requirements()`,
//!   `validate_active_plugins()`, `is_plugin_paused()` and `wp_get_plugin_error()`, over the [`ActiveList`]
//!   strategy ([`SiteList`] for `active_plugins`, [`NetworkMap`] for `active_sitewide_plugins`).
//! - [`Activation`]: `activate_plugin()`, `activate_plugins()`, `deactivate_plugins()`, `validate_active_plugins()`
//!   and `resume_plugin()`, over [`State`] and the `PluginCode` gateway.
//! - [`strnatcasecmp`]: PHP's natural-order comparison, which the catalog sorts with.
//! - [`version_compare`], [`is_wp_version_compatible`] and [`is_php_version_compatible`]: PHP's and WordPress's
//!   version checks.

mod activation;
mod catalog;
mod headers;
mod markup;
mod paths;
mod requirements;
mod sort;
mod state;
mod version;

pub use activation::{Activation, ActivationDeps, ActivationError, QueryArgs};
pub use catalog::{Basenames, Catalog, CatalogDeps, CatalogError, Throwables};
pub use headers::PluginHeaders;
pub use paths::{PluginPaths, dir_path, normalize_path};
pub use requirements::Requirements;
pub use sort::strnatcasecmp;
pub use state::{
    ActiveList, InvalidPlugin, NetworkMap, SiteList, State, StateDeps, StateError, WpErrors,
};
pub use version::{
    is_php_version_compatible, is_version_compatible, is_wp_version_compatible, version_compare,
};

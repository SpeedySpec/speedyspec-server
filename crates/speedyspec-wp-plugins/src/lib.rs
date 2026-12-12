//! WordPress's plugin API rules, ported from `wp-includes/plugin.php` and `wp-admin/includes/plugin.php`.
//!
//! - [`PluginPaths`]: `plugin_basename()` and the `$wp_plugin_paths` real-path map.
//! - [`Catalog`]: `get_plugins()` (Cache-Aside over the `plugins`/`plugins` object cache entry),
//!   `get_plugin_data()`, `get_mu_plugins()`, `get_dropins()`, `_get_dropins()`, `get_plugin_files()`,
//!   `wp_get_plugin_file_editable_extensions()` and `wp_clean_plugins_cache()`, over the plugins contracts' driven
//!   ports.
//! - [`strnatcasecmp`]: PHP's natural-order comparison, which the catalog sorts with.

mod catalog;
mod headers;
mod markup;
mod paths;
mod sort;

pub use catalog::{Basenames, Catalog, CatalogDeps, CatalogError, Throwables};
pub use headers::PluginHeaders;
pub use paths::{PluginPaths, dir_path, normalize_path};
pub use sort::strnatcasecmp;

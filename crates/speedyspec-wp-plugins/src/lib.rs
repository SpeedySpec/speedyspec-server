//! WordPress's plugin API rules, ported from `wp-includes/plugin.php` and `wp-admin/includes/plugin.php`.

mod paths;

pub use paths::{PluginPaths, dir_path, normalize_path};

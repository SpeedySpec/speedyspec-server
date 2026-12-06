//! What the package upload routes build on (`wp-includes/admin/package-uploads.php`): the overwrite comparison an
//! upload answers when its package is already installed ([`plugin_comparison`], [`theme_comparison`]), and the actions
//! shown after an install ([`plugin_install_actions`], [`theme_install_actions`]).

mod actions;
mod comparison;

pub use actions::{plugin_install_actions, theme_install_actions};
pub use comparison::{ComparisonRow, OverwriteComparison, plugin_comparison, theme_comparison};

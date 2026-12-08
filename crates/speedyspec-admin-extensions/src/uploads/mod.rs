//! What the package upload routes build on (`wp-includes/admin/package-uploads.php`): the overwrite comparison an
//! upload answers when its package is already installed ([`plugin_comparison`], [`theme_comparison`]), the actions
//! shown after an install ([`plugin_install_actions`], [`theme_install_actions`]), and the upload step itself: the
//! package stored, given back only to its owner, and installed (`install.rs`).

mod actions;
mod comparison;
pub(crate) mod install;

pub use actions::{plugin_install_actions, theme_install_actions};
pub use comparison::{ComparisonRow, OverwriteComparison, plugin_comparison, theme_comparison};

//! The extension routes' handlers, one module per route family, and the guarded write they share.

pub(crate) mod auto_updates;
pub(crate) mod file_editor;
pub(crate) mod fs_credentials;
pub(crate) mod guarded;
pub(crate) mod packages;
pub(crate) mod plugin_bulk;
pub(crate) mod plugin_install;
pub(crate) mod plugins;
pub(crate) mod theme_install;
pub(crate) mod themes;
pub(crate) mod uploads;

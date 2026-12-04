//! The settings errors port over the settings state.

use std::rc::Rc;

use speedyspec_wp_settings_contracts::{SettingsError, SettingsErrors};

use crate::SettingsState;

/// `add_settings_error()` and the errors added, for Rust callers.
pub struct WpSettingsErrors {
    pub state: Rc<dyn SettingsState>,
}

impl SettingsErrors for WpSettingsErrors {
    fn add(&self, error: SettingsError) {
        self.state.push_error(error);
    }

    /// The errors this request added (`$wp_settings_errors`). The `settings_errors` transient a redirect after
    /// `wp-admin/options.php` leaves is read only by the PHP function, as `get_settings_errors()` reads it there.
    fn all(&self) -> Vec<SettingsError> {
        self.state.errors()
    }
}

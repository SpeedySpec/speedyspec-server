//! The sections and fields port over the settings state.

use std::rc::Rc;

use speedyspec_wp_settings_contracts::{
    RenderedPart, SettingsField, SettingsSection, SettingsSections,
};

use crate::SettingsState;

/// Runs a registered section's or field's callback and captures what it prints (`_wp_admin_capture_settings_callback`):
/// a callback that throws or calls `wp_die()` gives no HTML and `error`. The PHP adapter implements it.
pub trait SettingsCallbacks {
    /// The callback of `$wp_settings_sections[ $page ][ $section ]`, given the section.
    fn section(&self, page: &str, section: &str) -> RenderedPart;

    /// The callback of `$wp_settings_fields[ $page ][ $section ][ $field ]`, given the field's `args`.
    fn field(&self, page: &str, section: &str, field: &str) -> RenderedPart;
}

/// The registered sections and fields, read from the state and rendered through the callbacks.
pub struct WpSettingsSections {
    pub state: Rc<dyn SettingsState>,
    pub callbacks: Rc<dyn SettingsCallbacks>,
}

impl SettingsSections for WpSettingsSections {
    fn sections(&self, page: &str) -> Vec<SettingsSection> {
        self.state.sections(page)
    }

    fn fields(&self, page: &str, section: &str) -> Vec<SettingsField> {
        self.state.fields(page, section)
    }

    fn render_section(&self, page: &str, section: &str) -> RenderedPart {
        self.callbacks.section(page, section)
    }

    fn render_field(&self, page: &str, section: &str, field: &str) -> RenderedPart {
        self.callbacks.field(page, section, field)
    }
}

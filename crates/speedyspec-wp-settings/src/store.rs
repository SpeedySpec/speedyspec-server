//! The settings state: the globals WordPress keeps the settings API in.

use speedyspec_wp_hooks_contracts::HookValue;
use speedyspec_wp_settings_contracts::{
    AllowedGroups, SettingsError, SettingsField, SettingsSection,
};

/// Repository over the settings globals: `$wp_settings_errors`, `$wp_settings_sections`, `$wp_settings_fields`,
/// `$new_allowed_options` (as `register_setting()` leaves it) and `$allowed_options`. Reads answer what the globals
/// hold now, so a plugin editing them directly is seen. The raw accessors let a caller set a global aside and put it
/// back (Memento).
pub trait SettingsState {
    /// `$wp_settings_errors`, each entry as a [`SettingsError`].
    fn errors(&self) -> Vec<SettingsError>;

    /// `$wp_settings_errors[] = array( ... )`.
    fn push_error(&self, error: SettingsError);

    /// `$wp_settings_sections[ $page ]`, in order.
    fn sections(&self, page: &str) -> Vec<SettingsSection>;

    /// `$wp_settings_fields[ $page ][ $section ]`, in order.
    fn fields(&self, page: &str, section: &str) -> Vec<SettingsField>;

    /// `$new_allowed_options` as it is (`Null` when unset).
    fn registered_raw(&self) -> HookValue;

    /// `$new_allowed_options = $value` (a variable referencing it, `$new_whitelist_options`, sees it too).
    fn set_registered_raw(&self, value: HookValue);

    /// `$allowed_options` as it is (`Null` when unset): `add_allowed_options()` without options works on it.
    fn allowed_global(&self) -> HookValue;

    /// `$allowed_options = $value`.
    fn set_allowed_global(&self, value: HookValue);

    /// `$new_allowed_options` as groups: the groups that are arrays, each with its names that are strings or numbers.
    fn registered_groups(&self) -> AllowedGroups {
        crate::allowed::groups_of(&self.registered_raw())
    }
}

//! The `settings` area's ports as the admin calls them: the allowed options run plugin filters (`allowed_options`,
//! `whitelist_options`) through the Hook API, where a `wp_die()` or an exception would otherwise reach the caller only
//! as a [`SettingsApiError`]. [`GuardedAllowedOptions`] (Decorator) runs each call guarded by the shell helpers, so
//! the die is kept for `ShellHelpers::take_failure()` and answered as the shell answers a dying helper.

use std::rc::Rc;

use speedyspec_wp_settings_contracts::{AllowedGroups, AllowedOptions, SettingsApiError};

use crate::PhpShellHelpers;

/// The allowed options, each call guarded by `helpers` (Decorator).
///
/// `helpers` must be the same instance the shell's ports answer `take_failure()` from (`ShellPorts::helpers`), or the
/// die is never seen. `AdminArea::shell_ports` binds `ShellPorts::settings_allowed` this way; the settings screens'
/// production `SettingsPorts::allowed` must be that same guarded port (`shell.settings_allowed`), not the container's
/// bare one.
pub struct GuardedAllowedOptions {
    pub inner: Rc<dyn AllowedOptions>,
    pub helpers: Rc<PhpShellHelpers>,
}

fn ending() -> SettingsApiError {
    SettingsApiError::Php("the script is ending".into())
}

impl AllowedOptions for GuardedAllowedOptions {
    fn allowed_options(&self) -> Result<AllowedGroups, SettingsApiError> {
        self.helpers
            .guard_port("wp_get_allowed_options()", ending, || {
                self.inner.allowed_options()
            })
    }

    fn classic_allowed_options(&self) -> Result<AllowedGroups, SettingsApiError> {
        self.helpers
            .guard_port("_wp_admin_classic_allowed_options()", ending, || {
                self.inner.classic_allowed_options()
            })
    }
}

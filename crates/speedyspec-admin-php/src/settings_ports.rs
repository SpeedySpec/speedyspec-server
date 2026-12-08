//! The `settings` area's ports as the admin calls them: the allowed options run plugin filters (`allowed_options`,
//! `whitelist_options`) through the Hook API, where a `wp_die()` or an exception would otherwise reach the caller only
//! as a [`SettingsApiError`]. [`GuardedAllowedOptions`] (Decorator) runs each call guarded by the shell helpers, so
//! the die is kept for `ShellHelpers::take_failure()` and answered as the shell answers a dying helper.
//!
//! A settings save's writes run plugin code too (`sanitize_option_*`, `pre_update_option*`, `update_option*`,
//! `updated_option`, and `add_option*` for a new option): [`GuardedOptions`] (Decorator) guards each write the same
//! way, whichever options API it wraps (WordPress's own functions or the native one), so the die is answered and the
//! save stops at it.

use std::rc::Rc;

use speedyspec_wp_hooks_contracts::HookValue;
use speedyspec_wp_options_contracts::{Options, OptionsError};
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

/// The options, each write guarded by `helpers` (Decorator); reads pass through.
///
/// A plugin's `wp_die()`, exception or `exit` in a write's hooks is kept for `ShellHelpers::take_failure()` and the
/// write fails, even when the options API underneath went on: the save stops there, so the options written before it
/// stay written and none after it is. While the script is ending, nothing is written. `helpers` must be the instance the
/// settings ports' `ShellPorts::helpers` answers `take_failure()` from.
pub struct GuardedOptions {
    pub inner: Rc<dyn Options>,
    pub helpers: Rc<PhpShellHelpers>,
}

impl GuardedOptions {
    fn write<T>(
        &self,
        what: &str,
        run: impl FnOnce() -> Result<T, OptionsError>,
    ) -> Result<T, OptionsError> {
        if crate::exit_answer::exiting() {
            return Err(OptionsError::Db("the script is ending".into()));
        }
        let (result, failure) = crate::shell::intercepted(what, run);
        match failure {
            None => result,
            Some(failure) => {
                self.helpers.keep_failure(failure);
                Err(result
                    .err()
                    .unwrap_or_else(|| OptionsError::Db(format!("{what} was interrupted"))))
            }
        }
    }
}

impl Options for GuardedOptions {
    fn get_option(
        &self,
        name: &str,
        default: Option<HookValue>,
    ) -> Result<HookValue, OptionsError> {
        self.inner.get_option(name, default)
    }

    fn add_option(
        &self,
        name: &str,
        value: HookValue,
        deprecated: HookValue,
        autoload: HookValue,
    ) -> Result<bool, OptionsError> {
        self.write("add_option()", || {
            self.inner.add_option(name, value, deprecated, autoload)
        })
    }

    fn update_option(
        &self,
        name: &str,
        value: HookValue,
        autoload: HookValue,
    ) -> Result<bool, OptionsError> {
        self.write("update_option()", || {
            self.inner.update_option(name, value, autoload)
        })
    }

    fn delete_option(&self, name: &str) -> Result<bool, OptionsError> {
        self.write("delete_option()", || self.inner.delete_option(name))
    }
}

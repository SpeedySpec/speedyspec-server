//! One read of the classic allowed options per save (Decorator over the `settings` area's [`AllowedOptions`]).
//!
//! The reference reads `_wp_admin_classic_allowed_options()` once, after `admin_init`. A save that may take the fast
//! path (nothing hooked on its route, so no `admin_init` callback can run in between) needs the group to learn its
//! options' hooks before it saves: it reads the list then ([`KeptAllowedOptions::read_and_keep`]), and the save's own
//! read is answered from that one, so the filters run once.

use std::cell::RefCell;
use std::rc::Rc;

use speedyspec_wp_settings_contracts::{AllowedGroups, AllowedOptions, SettingsApiError};

/// The allowed options, a classic list read early kept for the next classic read.
pub(crate) struct KeptAllowedOptions {
    inner: Rc<dyn AllowedOptions>,
    kept: RefCell<Option<AllowedGroups>>,
}

impl KeptAllowedOptions {
    pub(crate) fn new(inner: Rc<dyn AllowedOptions>) -> Self {
        KeptAllowedOptions {
            inner,
            kept: RefCell::new(None),
        }
    }

    /// `_wp_admin_classic_allowed_options()`, kept for the next [`AllowedOptions::classic_allowed_options`] (the
    /// save's) when it succeeds.
    pub(crate) fn read_and_keep(&self) -> Result<AllowedGroups, SettingsApiError> {
        let groups = self.inner.classic_allowed_options()?;
        *self.kept.borrow_mut() = Some(groups.clone());
        Ok(groups)
    }
}

impl AllowedOptions for KeptAllowedOptions {
    fn allowed_options(&self) -> Result<AllowedGroups, SettingsApiError> {
        self.inner.allowed_options()
    }

    /// The list kept by [`Self::read_and_keep`], once; else read.
    fn classic_allowed_options(&self) -> Result<AllowedGroups, SettingsApiError> {
        match self.kept.borrow_mut().take() {
            Some(groups) => Ok(groups),
            None => self.inner.classic_allowed_options(),
        }
    }
}

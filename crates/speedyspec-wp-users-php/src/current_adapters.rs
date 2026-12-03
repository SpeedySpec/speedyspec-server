//! The current user's defaults, bound at the contracts' keys: pluggable.php's three functions as ports
//! (`NativeCurrentUserSetter`, `NativeCurrentUserGetter`, `NativeLoggedInCheck`), and `NativeCurrentUser`, the Rust
//! surface over them, with [`Resolved`] for each.
//!
//! Each default is WordPress's body over the live globals ([`crate::current_native`]); each reaches the next
//! pluggable through its port, as WordPress calls the function, so a PHP binding at any key is seen from PHP and
//! from Rust. A Rust caller enters through `rust_entry`: an exception a callback throws is its error, and nothing
//! stays parked for the next call.

use speedyspec_php_serialize::PhpValue;
use speedyspec_wp_hooks_contracts::HookValue;
use speedyspec_wp_users_contracts::{
    CurrentUser, CurrentUserGetter, CurrentUserSetter, LoggedInCheck, UserError,
};

use crate::adapters::{Resolved, php_value, rust_entry, truthy};
use crate::current_native::{
    can_default, can_for_site_default, get_default, id_default, logged_in_default, set_default,
};
use crate::user_native::unavailable;

/// `wp_set_current_user()`'s default (pluggable.php L27-L51), bound at `CURRENT_USER_SETTER`.
pub struct NativeCurrentUserSetter;

impl CurrentUserSetter for NativeCurrentUserSetter {
    fn wp_set_current_user(
        &self,
        id: &HookValue,
        name: &HookValue,
    ) -> Result<HookValue, UserError> {
        rust_entry(|| set_default(id, name))
    }
}

/// `wp_get_current_user()`'s default, `_wp_get_current_user()` (user.php L3836-L3885), bound at
/// `CURRENT_USER_GETTER`.
pub struct NativeCurrentUserGetter;

impl CurrentUserGetter for NativeCurrentUserGetter {
    fn wp_get_current_user(&self) -> Result<HookValue, UserError> {
        rust_entry(get_default)
    }
}

/// `is_user_logged_in()`'s default (pluggable.php L1268-L1272): `exists()` on the getter's user, through PHP, bound
/// at `LOGGED_IN_CHECK`.
pub struct NativeLoggedInCheck;

impl LoggedInCheck for NativeLoggedInCheck {
    fn is_user_logged_in(&self) -> Result<bool, UserError> {
        rust_entry(logged_in_default)
    }
}

/// The current user from Rust, bound at `CURRENT_USER`: the three ports and the natives' defaults.
pub struct NativeCurrentUser;

fn shared() -> Result<std::rc::Rc<crate::Shared>, UserError> {
    crate::shared().map_err(|_| unavailable())
}

impl CurrentUser for NativeCurrentUser {
    fn current(&self) -> Result<HookValue, UserError> {
        rust_entry(|| shared()?.getter.wp_get_current_user())
    }

    fn id(&self) -> Result<i64, UserError> {
        rust_entry(id_default)
    }

    fn logged_in(&self) -> Result<bool, UserError> {
        rust_entry(|| shared()?.logged_in.is_user_logged_in())
    }

    fn set(&self, id: &HookValue, name: &HookValue) -> Result<HookValue, UserError> {
        rust_entry(|| shared()?.setter.wp_set_current_user(id, name))
    }

    fn can(&self, capability: &PhpValue, args: &[HookValue]) -> Result<bool, UserError> {
        rust_entry(|| Ok(truthy(&can_default(&php_value(capability)?, args)?)))
    }

    fn can_for_site(
        &self,
        site: &HookValue,
        capability: &PhpValue,
        args: &[HookValue],
    ) -> Result<bool, UserError> {
        rust_entry(|| {
            Ok(truthy(&can_for_site_default(
                site,
                &php_value(capability)?,
                args,
            )?))
        })
    }
}

impl CurrentUser for Resolved<dyn CurrentUser> {
    fn current(&self) -> Result<HookValue, UserError> {
        self.port().current()
    }

    fn id(&self) -> Result<i64, UserError> {
        self.port().id()
    }

    fn logged_in(&self) -> Result<bool, UserError> {
        self.port().logged_in()
    }

    fn set(&self, id: &HookValue, name: &HookValue) -> Result<HookValue, UserError> {
        self.port().set(id, name)
    }

    fn can(&self, capability: &PhpValue, args: &[HookValue]) -> Result<bool, UserError> {
        self.port().can(capability, args)
    }

    fn can_for_site(
        &self,
        site: &HookValue,
        capability: &PhpValue,
        args: &[HookValue],
    ) -> Result<bool, UserError> {
        self.port().can_for_site(site, capability, args)
    }
}

impl CurrentUserSetter for Resolved<dyn CurrentUserSetter> {
    fn wp_set_current_user(
        &self,
        id: &HookValue,
        name: &HookValue,
    ) -> Result<HookValue, UserError> {
        self.port().wp_set_current_user(id, name)
    }
}

impl CurrentUserGetter for Resolved<dyn CurrentUserGetter> {
    fn wp_get_current_user(&self) -> Result<HookValue, UserError> {
        self.port().wp_get_current_user()
    }
}

impl LoggedInCheck for Resolved<dyn LoggedInCheck> {
    fn is_user_logged_in(&self) -> Result<bool, UserError> {
        self.port().is_user_logged_in()
    }
}

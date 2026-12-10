//! WordPress's sessions and sign-in (pluggable.php, user.php and the session token classes, WordPress 7.2-RC2), as
//! rules over [`AuthPorts`].
//!
//! - [`sessions`]: `WP_Session_Tokens`' and `WP_User_Meta_Session_Tokens`' steps. A [`Session`](sessions::Session)
//!   is RC2's ordered PHP array, and [`Sessions`](sessions::Sessions) one user's set, read from and written to the
//!   `session_tokens` user meta row through the metadata API, so `added_user_meta`, `updated_user_meta` and
//!   `deleted_user_meta` fire as in WordPress.
//!
//! The rules hold no state. Like the keys' [`KeyPorts`](crate::KeyPorts), every port a rule reaches comes in one
//! [`AuthPorts`] per call, and a pluggable function is reached through its port, so a PHP rebinding is honoured.
//!
//! Patterns: Data Mapper ([`sessions::read`] and [`sessions::write`] between the meta row and the
//! [`Sessions`](sessions::Sessions)), Composed Method (`create()` as [`sessions::new_session`]'s named steps) and
//! Observer (`attach_session_information` and `random_password` through the Hook API).

pub mod sessions;

use speedyspec_wp_hooks_contracts::HookApi;
use speedyspec_wp_meta_contracts::Metadata;
use speedyspec_wp_users_contracts::{Microtime, Passwords, RequestValues};

/// Everything the session and sign-in rules reach, for one call.
pub struct AuthPorts<'a> {
    /// The Hook API, for `attach_session_information`.
    pub hooks: &'a dyn HookApi,
    /// The metadata API, with meta type `user`: `get_user_meta()`, `update_user_meta()` and `delete_user_meta()`.
    pub meta: &'a dyn Metadata,
    /// `time()`, as the integer part of phase 6's `microtime()`, so a recording freezes one clock.
    pub clock: &'a dyn Microtime,
    /// `wp_generate_password()`, which fires `random_password`.
    pub passwords: &'a dyn Passwords,
    /// `$_SERVER`.
    pub request: &'a dyn RequestValues,
}

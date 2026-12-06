//! What the users routes read and write through: the area ports (contracts; `None` is an area not converted yet),
//! the shell's helper and hook ports, the write-side ports, and the users routes' own small ports over PHP
//! ([`ColorSchemes`], [`ProfilePage`], [`PeopleHelpers`], [`FormHooks`]). Ports and Adapters: `speedyspec-admin-php`
//! adapts PHP to them.

use std::rc::Rc;

use speedyspec_admin::text::TextHelpers;
use speedyspec_admin_contracts::{BulkActions, WriteScope};
use speedyspec_admin_shell::{ShellFailure, ShellHelpers, ShellHooks};
use speedyspec_operation_contracts::Identity;
use speedyspec_php_serialize::PhpValue;
use speedyspec_wp_meta_contracts::Metadata;
use speedyspec_wp_options_contracts::Options;
use speedyspec_wp_sites_contracts::{LanguagePacks, Signups, SiteMembership};
use speedyspec_wp_users_contracts::{
    ApplicationPasswords, Capabilities, Locales, Mailer, PasswordReset, Passwords, Redacted,
    RoleWrites, UserId, UserQueries, UserSessions, UserWrites, Users,
};

use crate::FormErrors;

/// Everything a users route reads and writes through, resolved for one request.
#[derive(Clone)]
pub struct UsersPorts {
    /// `current_user_can()` / `user_can()` for the caller.
    pub identity: Rc<dyn Identity>,
    /// The metadata API (`get_user_meta()`, `update_user_meta()`, `delete_user_meta()` with the `user` type); always
    /// bound.
    pub meta: Rc<dyn Metadata>,
    /// The options API; always bound.
    pub options: Rc<dyn Options>,
    pub helpers: Rc<dyn ShellHelpers>,
    pub hooks: Rc<dyn ShellHooks>,
    /// The text helpers (`_wp_admin_rest_text_error()` and friends).
    pub text: Rc<dyn TextHelpers>,
    pub people: Rc<dyn PeopleHelpers>,
    /// The user forms' hooks `ShellHooks` cannot fire (by reference, and the filter swaps).
    pub form_hooks: Rc<dyn FormHooks>,
    /// `_wp_admin_rest_write()`: every write runs inside it, with the prefix `user`.
    pub writes_scope: Rc<dyn WriteScope>,
    /// `wp_admin_bulk_in_screen()` for the `users` screen.
    pub bulk: Rc<dyn BulkActions>,
    pub color_schemes: Rc<dyn ColorSchemes>,
    pub profile_page: Rc<dyn ProfilePage>,
    /// The verifier of the request's session: the JWT claims' `session`, else the sha256 of
    /// `wp_get_session_token()`; `None` for an application password (or no session at all).
    pub current_session: Option<String>,
    /// `is_multisite()`.
    pub multisite: bool,
    /// `get_current_blog_id()`.
    pub current_blog: u64,
    /// The users read surface (`get_userdata()`).
    pub users: Option<Rc<dyn Users>>,
    pub writes: Option<Rc<dyn UserWrites>>,
    pub queries: Option<Rc<dyn UserQueries>>,
    pub capabilities: Option<Rc<dyn Capabilities>>,
    pub passwords: Option<Rc<dyn Passwords>>,
    pub mailer: Option<Rc<dyn Mailer>>,
    pub role_writes: Option<Rc<dyn RoleWrites>>,
    pub sessions: Option<Rc<dyn UserSessions>>,
    pub app_passwords: Option<Rc<dyn ApplicationPasswords>>,
    pub reset: Option<Rc<dyn PasswordReset>>,
    pub membership: Option<Rc<dyn SiteMembership>>,
    pub signups: Option<Rc<dyn Signups>>,
    pub language_packs: Option<Rc<dyn LanguagePacks>>,
    /// `switch_to_user_locale()` and `restore_previous_locale()`: unbound, mails are written in the site's locale.
    pub locales: Option<Rc<dyn Locales>>,
}

/// The registered admin color schemes.
pub trait ColorSchemes {
    /// The keys of `$_wp_admin_css_colors` after `_wp_admin_register_core_color_schemes()` (core's schemes are
    /// registered when `fresh` is missing; a route does not fire `admin_init`, which registers them in the classic
    /// admin). Plugin code can run while core's are registered: a die or an exception there is kept for
    /// `ShellHelpers::take_failure`, as a helper's is, so the write stops before it stores anything.
    fn registered(&self) -> Vec<String>;
}

/// The classic `IS_PROFILE_PAGE` constant.
pub trait ProfilePage {
    /// `_wp_admin_define_profile_page( $own )`: defines `IS_PROFILE_PAGE` as `own` when it is not defined yet. True
    /// when it is (now or before) `own`; false when this request already defined it the other way.
    fn define(&self, own: bool) -> bool;
}

/// The WordPress helpers the users routes need beyond [`ShellHelpers`], implemented in `speedyspec-admin-php` over
/// PHP. A helper whose filters fail answers empty and reports the failure through `ShellHelpers::take_failure`.
pub trait PeopleHelpers {
    /// `get_edit_user_link( $user )`.
    fn get_edit_user_link(&self, user: UserId) -> String;
    /// `self_admin_url( $path )`.
    fn self_admin_url(&self, path: &str) -> String;
    /// `sanitize_user( $login, $strict )`.
    fn sanitize_user(&self, login: &str, strict: bool) -> String;
    /// `sanitize_url( $url )`.
    fn sanitize_url(&self, url: &str) -> String;
    /// `is_email( $s )` is truthy.
    fn is_email(&self, s: &str) -> bool;
    /// `site_url()`.
    fn site_url(&self) -> String;
    /// `wp_specialchars_decode( $s )`.
    fn wp_specialchars_decode(&self, s: &str) -> String;
    /// `wp_specialchars_decode( $s, ENT_QUOTES )`: quotes decoded too (`&#039;`, `&quot;`), as a site name is.
    fn wp_specialchars_decode_quotes(&self, s: &str) -> String;
    /// `date_i18n( $format, $timestamp )`.
    fn date_i18n(&self, format: &str, timestamp: i64) -> String;
    /// `wp_allowed_protocols()`.
    fn allowed_protocols(&self) -> Vec<String>;
    /// `translate_user_role( $name )`.
    fn translate_user_role(&self, name: &str) -> String;
    /// `wp_rand()`.
    fn wp_rand(&self) -> i64;
    /// `time()`.
    fn now(&self) -> i64;
    /// `get_available_languages()`: the installed locales.
    fn available_languages(&self) -> Vec<String>;
}

/// A filter the Add User form swaps in for the length of its signup (`wp_admin_create_user()`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FormFilter {
    /// `__return_false`.
    ReturnFalse,
    /// A callback answering this text (the invitation text `_wp_admin_user_invitation_text()` gives for the role).
    Text(String),
}

/// The hook calls of the user forms that [`ShellHooks`] cannot make: the two actions fired by reference
/// (`do_action_ref_array()`), whose callbacks change what they are given, and the filter swaps of the multisite Add
/// User form (`has_filter()`, `add_filter()`, `remove_filter()`). Implemented in `speedyspec-admin-php` (the users
/// crate's own port, as the shell's traits stay as they are).
///
/// A callback that dies or throws answers its [`ShellFailure`], also reported to the write running it.
pub trait FormHooks {
    /// `do_action_ref_array( 'check_passwords', array( $user_login, &$pass1, &$pass2 ) )`: the two passwords as the
    /// callbacks left them.
    fn check_passwords(
        &self,
        login: &str,
        pass1: &Redacted,
        pass2: &Redacted,
    ) -> Result<(Redacted, Redacted), ShellFailure>;
    /// `do_action_ref_array( 'user_profile_update_errors', array( &$errors, $update, &$user ) )`, `errors` given as a
    /// `WP_Error` and `user` (an array of the user's fields) as a `stdClass`: the errors and the user's fields as the
    /// callbacks left them (the errors grouped by code, as `WP_Error` keeps them).
    fn profile_update_errors(
        &self,
        errors: &FormErrors,
        update: bool,
        user: &PhpValue,
    ) -> Result<(FormErrors, PhpValue), ShellFailure>;
    /// `has_filter( $hook, $callback )` is truthy, for a named function.
    fn has_filter(&self, hook: &str, callback: &str) -> bool;
    /// `add_filter( $hook, $filter )`, at the default priority.
    fn add_filter(&self, hook: &str, filter: &FormFilter);
    /// `remove_filter( $hook, $filter )`.
    fn remove_filter(&self, hook: &str, filter: &FormFilter);
}

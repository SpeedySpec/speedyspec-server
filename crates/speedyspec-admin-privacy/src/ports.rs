//! What the privacy routes read and write through: the area ports (contracts; `None` is an area not converted yet),
//! the shell's helper and hook ports, the write-side ports, and the privacy routes' own small ports
//! ([`PrivacyRequestList`], [`PrivacyHelpers`]). Ports and Adapters: `speedyspec-admin-php` adapts PHP to them.

use std::collections::BTreeMap;
use std::rc::Rc;

use speedyspec_admin::text::TextHelpers;
use speedyspec_admin_contracts::{PrivacyStep, WriteScope};
use speedyspec_admin_shell::{ShellHelpers, ShellHooks};
use speedyspec_operation_contracts::{Identity, Value};
use speedyspec_wp_posts_contracts::{PostWrites, Posts};
use speedyspec_wp_privacy_contracts::{PersonalDataPages, RequestType, UserRequests};
use speedyspec_wp_users_contracts::Users;

/// Everything a privacy route reads and writes through, resolved for one request.
#[derive(Clone)]
pub struct PrivacyPorts {
    /// `current_user_can()` for the caller.
    pub identity: Rc<dyn Identity>,
    pub helpers: Rc<dyn ShellHelpers>,
    pub hooks: Rc<dyn ShellHooks>,
    /// The text helpers (`_wp_admin_inline_markup()`, `_wp_admin_rest_text_error()`).
    pub text: Rc<dyn TextHelpers>,
    /// `_wp_admin_rest_write()`: every write runs inside it, with the prefix `privacy`.
    pub writes_scope: Rc<dyn WriteScope>,
    /// The exporter and eraser steps' bracket (`_wp_admin_privacy_rest_step()`).
    pub step: Rc<dyn PrivacyStep>,
    /// `get_post()`: always bound.
    pub posts: Rc<dyn Posts>,
    /// `wp_delete_post()`, for the bulk Delete.
    pub post_writes: Option<Rc<dyn PostWrites>>,
    /// `get_user_by( 'login' )`, for Add's username.
    pub users: Option<Rc<dyn Users>>,
    /// The personal data requests.
    pub requests: Option<Rc<dyn UserRequests>>,
    /// Core's exporter and eraser steps.
    pub pages: Option<Rc<dyn PersonalDataPages>>,
    /// The list a write answers with; unbound until the People pages exist (see [`PrivacyRequestList`]).
    pub list: Option<Rc<dyn PrivacyRequestList>>,
    /// The WordPress helpers the privacy routes need beyond [`ShellHelpers`].
    pub privacy_helpers: Rc<dyn PrivacyHelpers>,
}

/// The `list` of the answer (`wp_admin_get_privacy_requests()`'s `list`): the request list of the screen of `kind`,
/// for the scalar `query` given. `None` is `null`, as the reference answers when the list cannot be read.
///
/// Unbound until the People pages exist: the answer then gives `list: null` plus `unavailable: ["privacy-list"]`.
pub trait PrivacyRequestList {
    fn list(&self, kind: RequestType, query: &BTreeMap<String, String>) -> Option<Value>;
}

/// The WordPress helpers the privacy routes need beyond [`ShellHelpers`], implemented in `speedyspec-admin-php` over
/// PHP. A helper whose filters fail answers empty (or false) and reports the failure through
/// `ShellHelpers::take_failure`.
pub trait PrivacyHelpers {
    /// `is_email( $text )` is truthy.
    fn is_email(&self, text: &str) -> bool;
    /// `_n( $single, $plural, $number )`.
    fn translate_plural(&self, single: &str, plural: &str, number: u64) -> String;
}

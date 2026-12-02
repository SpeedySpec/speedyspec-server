//! The ports the capability rules read through, gathered for one call.

use speedyspec_php_serialize::PhpValue;
use speedyspec_wp_hooks_contracts::HookApi;
use speedyspec_wp_options_contracts::{NetworkOptions, Options};
use speedyspec_wp_users_contracts::{
    CapabilityPosts, CapabilityTerms, Comments, Constants, FileMods, Notices, ObjectMeta, Sites,
    Translator, UserLookup,
};

/// Everything `map_meta_cap()` and the super-admin functions read, for one call.
pub struct CapabilityPorts<'a> {
    /// The Hook API, for `map_meta_cap`, the `auth_*` meta filters and the super-admin actions.
    pub hooks: &'a dyn HookApi,
    /// `get_option()`.
    pub options: &'a dyn Options,
    /// `get_site_option()` and `update_site_option()`.
    pub network: &'a dyn NetworkOptions,
    /// Posts, post types and statuses.
    pub posts: &'a dyn CapabilityPosts,
    /// Terms and taxonomies.
    pub terms: &'a dyn CapabilityTerms,
    /// Comments.
    pub comments: &'a dyn Comments,
    /// Object subtypes and protected meta keys.
    pub meta: &'a dyn ObjectMeta,
    /// `wp_is_file_mod_allowed()`.
    pub file_mods: &'a dyn FileMods,
    /// `wp-config.php`'s constants.
    pub constants: &'a dyn Constants,
    /// The site and network.
    pub sites: &'a dyn Sites,
    /// The users.
    pub users: &'a dyn UserLookup,
    /// `__()`.
    pub translator: &'a dyn Translator,
    /// `_doing_it_wrong()` and the deprecation notices.
    pub notices: &'a dyn Notices,
    /// The `$super_admins` global, when it is set (`get_super_admins()` reads it before `site_admins`).
    pub super_admins: Option<PhpValue>,
}

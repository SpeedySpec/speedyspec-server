//! WordPress's users rules, free of PHP (capabilities.php, class-wp-roles.php, class-wp-role.php, class-wp-user.php
//! and user.php, WordPress 7.2-RC2).
//!
//! - [`roles`]: `WP_Roles`' methods as pure steps on a [`RolesState`](speedyspec_wp_users_contracts::RolesState).
//!   The caller runs the hooks and creates the `WP_Role` objects, and saves when a step answers
//!   [`RoleWrite::Save`].
//! - [`OptionRoleStore`]: the [`RoleStore`](speedyspec_wp_users_contracts::RoleStore) over the options contracts
//!   (Repository), and [`RolesMapper`] (Data Mapper) between the stored array and a
//!   [`RoleSet`](speedyspec_wp_users_contracts::RoleSet). [`RoleReader`] reads roles from Rust.
//! - [`MapMetaCap`]: `map_meta_cap()` as a table of rules (Strategy), each a Composed Method of reads through
//!   [`CapabilityPorts`], with its filters through the Hook API (Observer).
//! - [`has_cap_start`] and [`has_cap_finish`]: `WP_User::has_cap()`'s Specification around the `user_has_cap`
//!   filter.
//! - The super admins ([`super_admins`], [`is_super_admin`], [`grant_super_admin`], [`revoke_super_admin`]) and the
//!   `user_has_cap` defaults ([`grant_install_languages`], [`grant_resume_extensions`], [`grant_site_health`]).
//!
//! - Reading users: [`get_data_by`] over [`UserReadPorts`], the user caches ([`update_user_caches`],
//!   [`clean_user_cache`], [`cache_users`], [`non_cached_ids`], [`set_users_last_changed`]),
//!   [`sanitize_user_field`], [`UserDataMapper`] between a cached entry and a
//!   [`User`](speedyspec_wp_users_contracts::User), and [`NativeUsers`], the Rust read surface.
//!
//! - `WP_User`'s role and capability methods as pure steps ([`role_caps`], [`set_role_start`] and the rest), the
//!   site membership steps ([`capability_site_ids`], [`member_key`], [`new_primary`]) and the author reassignment
//!   ([`reassign_author`], a Table Data Gateway).
//!
//! - The current user: [`keeps_current_user`] (`wp_set_current_user()`'s early exit), [`current_user_step`]
//!   (`_wp_get_current_user()`'s order over a [`CurrentUserShape`]) and [`userdata_globals`] (`setup_userdata()`'s
//!   globals from [`UserdataFacts`]).
//!
//! - The user query ([`prepare_query`], a Builder of the five clauses over [`UserQueryPorts`]), with
//!   [`UserQuerySteps`] as the Template Method's hook a PHP subclass fills and [`RustSteps`] as RC2's own steps;
//!   [`query`] runs it through the salted `user-queries` cache, and [`NativeUserQueries`] and [`NativeUserCounts`] are
//!   the Rust surfaces of the query and user.php's counting functions.
//!
//! - The keys (pluggable.php): [`salt`] (`wp_salt()`'s key lookup over [`KeyPorts`], with a [`SaltCache`] per
//!   request), [`hash`] (`wp_hash()`), [`hmac_hex`] and [`generate_key`]; the nonces ([`nonce_tick`],
//!   [`create_nonce`], [`verify_nonce`], with PHP 8's arithmetic and [`php_concat`]) and the referer checks
//!   ([`check_admin_referer`], [`check_ajax_referer`]), each reaching the other pluggables through their ports.
//!
//! - The sessions ([`sessions`], class-wp-session-tokens.php and class-wp-user-meta-session-tokens.php): a new
//!   [`Session`] in RC2's key order with its token, and one user's [`Sessions`] read from and written to the
//!   `session_tokens` user meta row, over [`AuthPorts`], with [`UserMetaSessions`] as the default
//!   [`SessionManager`](speedyspec_wp_users_contracts::SessionManager) port; the auth cookies ([`cookies`]:
//!   generate, parse, validate, set and clear), the cookie constants ([`constants`]) and the `Set-Cookie` line PHP
//!   writes ([`set_cookie_line`]).
//!
//! Patterns: Repository ([`OptionRoleStore`]), Data Mapper ([`RolesMapper`]), Strategy (the `map_meta_cap` table),
//! Specification (`has_cap`), Composed Method (each rule), Observer (the hooks), Command (each role step answers the
//! write it needs rather than doing it), Identity Map (the user caches), Data Mapper ([`UserDataMapper`]), Composed
//! Method over a fixed lookup order (`wp_salt()`'s keys: constants, secret, one-time import, generate), and for HMAC
//! a Rust fast path for `md5`, `sha1` and `sha256`, with the `HashHmac` port for every other algorithm.

mod auth;
mod caches;
mod counts;
mod current;
mod get_data_by;
mod grants;
mod has_cap;
mod keys;
mod map_meta_cap;
mod membership;
mod php;
mod ports;
mod reassign;
mod role_store;
mod roles;
mod roles_mapper;
mod sanitize;
mod super_admins;
mod user_caps;
mod user_data;
mod user_query;
mod values;
mod writes;

pub use auth::sessions::{
    SESSION_TOKENS, Session, Sessions, USER_META_SESSION_TOKENS, UserMetaSessions,
};
pub use auth::{
    AuthPorts, NoSessionManagers, SessionManagers, SignInSteps, StandIns, constants, cookies,
    redirect, sessions, set_cookie_line, sign_in,
};
pub use caches::{
    UserCacheKeys, cache_users, clean_user_cache, non_cached_ids, set_users_last_changed,
    update_user_caches,
};
pub use counts::NativeUserCounts;
pub use current::{
    CurrentUserShape, CurrentUserStep, UserdataFacts, current_user_step, keeps_current_user,
    userdata_globals,
};
pub use get_data_by::{NativeUsers, UserReadPorts, UserWritePorts, get_data_by};
pub use grants::{
    grant_install_languages, grant_resume_extensions, grant_site_health, site_health_needs_check,
};
pub use has_cap::{HasCapStart, has_cap_finish, has_cap_start};
pub use keys::{
    KEYS_UNAVAILABLE, KeyPorts, PASSWORD_CHARS, PlainProperties, PropertyReader, SaltAnswer,
    SaltCache, check_admin_referer, check_ajax_referer, create_nonce, ensure, generate_key, hash,
    hmac_hex, nonce_tick, php_concat, salt, verify_nonce,
};
pub use map_meta_cap::{MapMetaCap, Reenter};
pub use membership::{
    capability_site_ids, is_spammy, member_key, new_primary, single_site_blogs, site_entries,
};
pub use php::sprintf;
pub use ports::CapabilityPorts;
pub use reassign::reassign_author;
pub use role_store::{OptionRoleStore, RoleReader};
pub use roles::{
    RoleWrite, add_cap, add_role, finish_add_role, normalize_capabilities, remove_cap, remove_role,
    role_entries, role_key, role_names,
};
pub use roles_mapper::RolesMapper;
pub use sanitize::{back_compat_keys, sanitize_user_field};
pub use super_admins::{grant_super_admin, is_super_admin, revoke_super_admin, super_admins};
pub use user_caps::{
    SetRoleActions, add_cap_change, add_role_change, level_reduction, remove_cap_change,
    remove_role_change, role_caps, set_role_actions, set_role_start, valid_site_id,
};
pub use user_data::UserDataMapper;
pub use user_query::{
    NativeUserQueries, RustSteps, UserQueryPorts, UserQueryRoles, UserQuerySteps,
    default_search_columns, esc_like, fill_query_vars, get_salted, get_search_sql, last_changed,
    parse_id_list, parse_order, prepare_query, query, sanitize_key, search_wild, set_salted,
};
pub use writes::{
    UserWriteSteps, UserWritingPorts, add_magic_quotes, additional_user_keys, addslashes,
    create_user, delete_user, editable_roles, email_exists, insert_user, mb_len, mb_prefix,
    new_user_email_admin_notice, register_new_user, register_persisted_preferences_meta,
    send_confirmation_on_profile_email, send_new_user_notifications, set_password, stripslashes,
    update_user, username_exists, validate_username, wp_slash, wp_unslash,
};

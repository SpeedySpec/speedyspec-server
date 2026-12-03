//! `WP_User_Query` (class-wp-user-query.php, WordPress 7.2-RC2) as rules free of PHP.
//!
//! - [`prepare_query`] builds the five clauses in RC2's order (Builder), reaching the meta and date queries, posts and
//!   wpdb's text helpers through [`UserQueryPorts`].
//! - [`UserQuerySteps`] is the Template Method's hook: each step stands for a `$this->…` call RC2 makes, so a PHP
//!   subclass's override runs; [`RustSteps`] is RC2's own body of every step.
//! - The pure rules: [`fill_query_vars`], [`parse_order`], [`sanitize_key`], [`parse_id_list`], [`esc_like`],
//!   [`search_wild`] and [`default_search_columns`].

mod cache;
mod clauses;
mod orderby;
mod run;
mod search;
mod steps;
mod vars;

use speedyspec_php_serialize::PhpValue;
use speedyspec_wp_db_contracts::Wpdb;
use speedyspec_wp_hooks_contracts::{HookApi, HookValue};
use speedyspec_wp_object_cache_contracts::ObjectCache;
use speedyspec_wp_options_contracts::NetworkOptions;
use speedyspec_wp_users_contracts::{
    ActionCounts, CountSchedule, Formatting, Microtime, Notices, Sites, SqlText, Translator,
    UserCacheWarmer, UserError, UserQueryClauses, UserQueryPosts, UserQueryState,
};

pub(crate) use cache::md5_hex;
pub use cache::{get_salted, last_changed, set_salted};
pub use clauses::prepare_query;
pub use run::{NativeUserQueries, query};
pub(crate) use run::{get_col, get_results_n, get_var};
pub use search::{default_search_columns, get_search_sql, search_wild};
pub use steps::RustSteps;
pub use vars::{esc_like, fill_query_vars, parse_id_list, parse_order, sanitize_key};

/// Everything the user query and the counts reach, for one call.
pub struct UserQueryPorts<'a> {
    /// The Hook API: the query's actions and filters, `sanitize_key`, the counts' filters.
    pub hooks: &'a dyn HookApi,
    /// `$wpdb`.
    pub wpdb: &'a dyn Wpdb,
    /// `wp_cache_*`: the `user-queries` and `post-queries` groups and the last-changed values.
    pub cache: &'a dyn ObjectCache,
    /// `get_network_option()` and `update_network_option()` (`user_count`).
    pub network: &'a dyn NetworkOptions,
    /// The site and network.
    pub sites: &'a dyn Sites,
    /// `_doing_it_wrong()`, `_deprecated_argument()` and `wp_trigger_error()`.
    pub notices: &'a dyn Notices,
    /// `__()`.
    pub translator: &'a dyn Translator,
    /// `wp_parse_args()`.
    pub formatting: &'a dyn Formatting,
    /// `WP_Meta_Query` and `WP_Date_Query`.
    pub clauses: &'a dyn UserQueryClauses,
    /// `get_posts_by_author_sql()` and `get_post_types()`.
    pub posts: &'a dyn UserQueryPosts,
    /// wpdb's placeholder escape and `esc_sql()`.
    pub sql: &'a dyn SqlText,
    /// `did_action()`.
    pub actions: &'a dyn ActionCounts,
    /// cron.php and `wp_installing()`.
    pub schedule: &'a dyn CountSchedule,
    /// `cache_users()`.
    pub warmer: &'a dyn UserCacheWarmer,
    /// `microtime()`, the last-changed values.
    pub clock: &'a dyn Microtime,
    /// `$wp_roles`.
    pub roles: &'a dyn UserQueryRoles,
}

/// The `$wp_roles` reads the query and the counts make.
pub trait UserQueryRoles {
    /// `wp_roles()->get_names()` (user.php L1414-L1420, L3796-L3802). `site` is the site the caller switched to
    /// around this call (the rules switch), or null for none.
    fn names(&self, site: &PhpValue) -> Result<PhpValue, UserError>;
    /// `$wp_roles->for_site( $blog_id ); $wp_roles->roles` (class-wp-user-query.php L458-L459).
    fn roles_for_site(&self, blog_id: u64) -> Result<PhpValue, UserError>;
}

/// The steps RC2 calls on `$this` (Template Method). A PHP subclass's override is what runs; [`RustSteps`] is RC2's
/// own body of each.
pub trait UserQuerySteps {
    /// The object hooks receive as `$this` (null for a Rust-only caller).
    fn owner(&self) -> &HookValue;
    /// `$this->fill_query_vars( $args )` (L92-L127).
    fn fill_query_vars(&self, args: &PhpValue) -> Result<PhpValue, UserError>;
    /// `$this->parse_order( $order )` (L1114-L1124).
    fn parse_order(&self, order: &PhpValue) -> Result<PhpValue, UserError>;
    /// `$this->parse_orderby( $orderby )` (L993-L1039); it may append to `query_from`.
    fn parse_orderby(
        &self,
        state: &mut UserQueryState,
        orderby: &PhpValue,
    ) -> Result<PhpValue, UserError>;
    /// `$this->get_search_sql( $search, $columns, $wild )` (L941-L958).
    fn get_search_sql(
        &self,
        search: &PhpValue,
        columns: &PhpValue,
        wild: &PhpValue,
    ) -> Result<PhpValue, UserError>;
    /// `$this->get( $query_var )` (L912-L914).
    fn get(&self, state: &UserQueryState, var: &PhpValue) -> Result<PhpValue, UserError>;
    /// `$this->generate_cache_key( $qv, $sql )` (L1053-L1062).
    fn generate_cache_key(&self, qv: &PhpValue, sql: &[u8]) -> Result<PhpValue, UserError>;
    /// `$this->get_cache_last_changed( $qv )` (L1072-L1104).
    fn get_cache_last_changed(&self, qv: &PhpValue) -> Result<PhpValue, UserError>;
    /// `new WP_User( $id, '', $blog_id )` (L889-L893), `$id` as the results hold it (a `users_pre_query` answer may
    /// hold live objects); a Rust caller gets the id.
    fn new_user(&self, id: &HookValue, blog_id: &PhpValue) -> Result<HookValue, UserError>;
    /// `if ( isset( $results[0]->ID ) ) { foreach ( $results as $result ) { $result->id = $result->ID; } }`
    /// (L880-L884) on the very rows, live objects included: the rows after, or `None` when nothing changed.
    fn copy_ids(&self, results: &HookValue) -> Result<Option<HookValue>, UserError>;
    /// `$this->meta_query = new WP_Meta_Query()` (L379): the object the later steps read.
    fn set_meta_query(&self, state: &mut UserQueryState, meta: &HookValue)
    -> Result<(), UserError>;
    /// `apply_filters_ref_array( 'users_pre_query', array( null, &$this ) )` (L808), with the object's state read
    /// back after: the filter's answer.
    fn users_pre_query(&self, state: &mut UserQueryState) -> Result<HookValue, UserError>;
    /// `$this->results = $results`: the object's results, which may hold live objects.
    fn set_results(&self, state: &mut UserQueryState, results: HookValue) -> Result<(), UserError>;
    /// Before a filter that receives `$this` (`user_search_columns`, `get_meta_sql`, `found_users_query`): the
    /// object is brought up to the state.
    fn before_hook(&self, state: &UserQueryState) -> Result<(), UserError>;
    /// After such a filter: the state is read back from the object.
    fn after_hook(&self, state: &mut UserQueryState) -> Result<(), UserError>;
    /// `do_action_ref_array( 'pre_get_users', array( &$this ) )` (L277), with the object's state read back after.
    fn pre_get_users(&self, state: &mut UserQueryState) -> Result<(), UserError>;
    /// `do_action_ref_array( 'pre_user_query', array( &$this ) )` (L772), with the object's state read back after.
    fn pre_user_query(&self, state: &mut UserQueryState) -> Result<(), UserError>;
}

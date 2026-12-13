//! The PHP twins of the users ports, and [`PhpBound`], the adapter that makes a PHP implementation of any of them
//! the Rust port.
//!
//! `#[php_port]` declares each interface at the start of every request. A PHP object implementing one, bound in the
//! container at the port's key (the contracts' keys), replaces the default binding for the request. Values cross as
//! PHP holds them; "nothing" is `null` or `false`; facts are arrays keyed as the contracts' fields
//! (`post()` answers `array( 'ID' => …, 'post_type' => …, … )`). An exception the object throws is parked and reaches
//! the caller as the same object.
//!
//! Patterns: Adapter ([`PhpBound`] for every port), Bridge (one adapter type, one twin per port).

#![allow(missing_docs)]

use std::rc::Rc;

use speedyspec_php_ext::{Key, PhpObject, PortError, Value, php_port};
use speedyspec_php_serialize::PhpValue;
use speedyspec_php_serialize::semantics::{is_empty, to_php_int, to_php_string};
use speedyspec_wp_hooks_contracts::HookValue;
use speedyspec_wp_users::UserDataMapper;
use speedyspec_wp_users_contracts::{
    ActionCounts, BlockContextFacts, CacheCleaners, Capabilities, CapabilityPosts, CapabilityTerms,
    Comments, Constants, CountSchedule, CurrentUser, CurrentUserGetter, CurrentUserSetter,
    FileMods, Formatting, LoggedInCheck, Microtime, Notices, ObjectMeta, PostFacts, PostTypeFacts,
    RoleEntry, RoleSet, RoleStore, Roles, SiteFacts, SiteId, Sites, SqlText, StatusFacts,
    TermFacts, Translator, USER_QUERY_PROPERTIES, User, UserByField, UserById, UserCacheWarmer,
    UserChanges, UserCounts, UserError, UserField, UserId, UserLookup, UserQueries,
    UserQueryClauses, UserQueryPosts, UserQueryState, UserRepository, Users,
};

use crate::adapters::{block_facts, failed, post_facts, site_facts, status_facts, type_facts};
use crate::codec::{Thrown, from_php, string, to_php};
use speedyspec_wp_users_contracts::{
    AdminNotices, AuthCookieRefresh, ErrorObjects, Links, Locales, Mailer, MetaRegistration,
    NewUserNotification, PasswordSetter, Passwords, RequestValues, Urls, UserPostTypeFacts,
    UserPosts, UserWriteError, UserWriteResult, UserWrites,
};
use speedyspec_wp_users_contracts::{
    AdminRefererCheck, AjaxRefererCheck, Die, HashHmac, KeyedHasher, NonceCreator, NonceTick,
    NonceVerifier, Redirects, SaltSource, SessionTokenSource,
};
use speedyspec_wp_users_contracts::{
    ApplicationPasswordLookup, AuthCookieClearer, AuthCookieGenerator, AuthCookieParser,
    AuthCookieSetter, AuthCookieValidator, AuthRedirect, Authenticator, Logout, ResponseCookies,
    SessionManager, SetCookie,
};

#[php_port(name = "SpeedySpec\\WpUsers\\RoleStore")]
pub trait RoleStoreTwin {
    fn load(&self, site: Value, key: Value) -> Result<Value, PortError>;
    fn save(
        &self,
        site: Value,
        key: Value,
        roles: Value,
        autoload: Value,
    ) -> Result<Value, PortError>;
}

#[php_port(name = "SpeedySpec\\WpUsers\\Roles")]
pub trait RolesTwin {
    fn roles(&self, site: Value) -> Result<Value, PortError>;
    fn role(&self, site: Value, name: Value) -> Result<Value, PortError>;
}

#[php_port(name = "SpeedySpec\\WpUsers\\Capabilities")]
pub trait CapabilitiesTwin {
    fn map_meta_cap(&self, cap: Value, user_id: Value, args: Value) -> Result<Value, PortError>;
    fn is_super_admin(&self, user: Value) -> Result<Value, PortError>;
    fn user_can(&self, user: Value, capability: Value, args: Value) -> Result<Value, PortError>;
    fn author_can(&self, post: Value, capability: Value, args: Value) -> Result<Value, PortError>;
    fn user_can_for_site(
        &self,
        user: Value,
        site: Value,
        capability: Value,
        args: Value,
    ) -> Result<Value, PortError>;
}

#[php_port(name = "SpeedySpec\\WpUsers\\CapabilityPosts")]
pub trait CapabilityPostsTwin {
    fn post(&self, post: Value) -> Result<Value, PortError>;
    fn post_status(&self, post: Value) -> Result<Value, PortError>;
    fn status_object(&self, name: Value) -> Result<Value, PortError>;
    fn post_type(&self, name: Value) -> Result<Value, PortError>;
    fn trash_meta_status(&self, id: Value) -> Result<Value, PortError>;
    fn edit_post_cap_for_block_binding(&self, post_type: Value) -> Result<Value, PortError>;
    fn block_editor_context(&self, context: Value) -> Result<Value, PortError>;
    fn meta_cap_alias(&self, cap: Value) -> Result<Value, PortError>;
}

#[php_port(name = "SpeedySpec\\WpUsers\\CapabilityTerms")]
pub trait CapabilityTermsTwin {
    fn term(&self, id: Value) -> Result<Value, PortError>;
    fn taxonomy_cap(&self, taxonomy: Value, name: Value) -> Result<Value, PortError>;
}

#[php_port(name = "SpeedySpec\\WpUsers\\Comments")]
pub trait CommentsTwin {
    fn comment_post_id(&self, id: Value) -> Result<Value, PortError>;
}

#[php_port(name = "SpeedySpec\\WpUsers\\ObjectMeta")]
pub trait ObjectMetaTwin {
    fn subtype(&self, object_type: Value, id: Value) -> Result<Value, PortError>;
    fn is_protected(&self, key: Value, object_type: Value) -> Result<Value, PortError>;
}

#[php_port(name = "SpeedySpec\\WpUsers\\FileMods")]
pub trait FileModsTwin {
    fn allowed(&self, context: Value) -> Result<Value, PortError>;
}

#[php_port(name = "SpeedySpec\\WpUsers\\Constants")]
pub trait ConstantsTwin {
    fn is_true(&self, name: Value) -> Result<Value, PortError>;
    fn is_defined(&self, name: Value) -> Result<Value, PortError>;
    /// `constant( $name )`, or `null` (or `false`) when it isn't defined.
    fn value(&self, name: Value) -> Result<Value, PortError>;
    /// `define( $name, $value )` when it isn't defined: whether it defined it.
    fn define(&self, name: Value, value: Value) -> Result<Value, PortError>;
}

#[php_port(name = "SpeedySpec\\WpUsers\\Sites")]
pub trait SitesTwin {
    fn is_multisite(&self) -> Result<Value, PortError>;
    fn current_blog_id(&self) -> Result<Value, PortError>;
    fn blog_prefix(&self, site: Value) -> Result<Value, PortError>;
    fn blog_option(&self, site: Value, name: Value, default: Value) -> Result<Value, PortError>;
    fn update_blog_option(
        &self,
        site: Value,
        name: Value,
        value: Value,
    ) -> Result<Value, PortError>;
    fn base_prefix(&self) -> Result<Value, PortError>;
    fn switch_to_blog(&self, site: Value) -> Result<Value, PortError>;
    fn restore_current_blog(&self) -> Result<Value, PortError>;
    fn site(&self, id: Value) -> Result<Value, PortError>;
    fn sites(&self, ids: Value, all: Value) -> Result<Value, PortError>;
    fn is_main_site(&self) -> Result<Value, PortError>;
    fn is_large_network_users(&self) -> Result<Value, PortError>;
    fn current_network_id(&self) -> Result<Value, PortError>;
    fn is_user_spammy(&self, user: Value) -> Result<Value, PortError>;
    /// `array( 'path' => …, 'domain' => …, 'cookie_domain' => … )`, or `null` without a network.
    fn network(&self) -> Result<Value, PortError>;
    fn is_subdomain_install(&self) -> Result<Value, PortError>;
}

#[php_port(name = "SpeedySpec\\WpUsers\\UserLookup")]
pub trait UserLookupTwin {
    fn user_login(&self, user: Value) -> Result<Value, PortError>;
    fn has_cap(&self, user: Value, cap: Value) -> Result<Value, PortError>;
    fn user_can(&self, user_id: Value, cap: Value) -> Result<Value, PortError>;
    fn current_user_id(&self) -> Result<Value, PortError>;
    fn current_user(&self) -> Result<Value, PortError>;
}

#[php_port(name = "SpeedySpec\\WpUsers\\Translator")]
pub trait TranslatorTwin {
    fn translate(&self, text: Value, context: Value) -> Result<Value, PortError>;
}

#[php_port(name = "SpeedySpec\\WpUsers\\Notices")]
pub trait NoticesTwin {
    fn doing_it_wrong(
        &self,
        function: Value,
        message: Value,
        version: Value,
    ) -> Result<Value, PortError>;
    fn deprecated_function(
        &self,
        function: Value,
        version: Value,
        replacement: Value,
    ) -> Result<Value, PortError>;
    fn deprecated_hook(
        &self,
        hook: Value,
        version: Value,
        replacement: Value,
    ) -> Result<Value, PortError>;
    fn deprecated_argument(
        &self,
        function: Value,
        version: Value,
        message: Value,
    ) -> Result<Value, PortError>;
    fn trigger_error(
        &self,
        function: Value,
        message: Value,
        level: Value,
    ) -> Result<Value, PortError>;
}

/// `wp_users`. `find_by()` gets the field's name (`id`, `slug`, `email` or `login`) and the value as a string, and
/// answers the row (an array or an object of its columns) or `null`; `find_many()` gets a list of ints and answers a
/// list of rows. `insert()` gets the row (an array of columns) and answers the new id; `update()` gets the id and the
/// changed columns; `delete()` answers whether a row went; `nicename_owner()` answers the id of the other user that
/// has the nicename, or `null`.
#[php_port(name = "SpeedySpec\\WpUsers\\UserRepository")]
pub trait UserRepositoryTwin {
    fn engine(&self) -> Result<Value, PortError>;
    fn find_by(&self, field: Value, value: Value) -> Result<Value, PortError>;
    fn find_many(&self, ids: Value) -> Result<Value, PortError>;
    fn insert(&self, row: Value) -> Result<Value, PortError>;
    fn update(&self, id: Value, changes: Value) -> Result<Value, PortError>;
    fn delete(&self, id: Value) -> Result<Value, PortError>;
    fn nicename_owner(&self, nicename: Value, login: Value) -> Result<Value, PortError>;
}

/// The users read surface. `data_by()` answers the cache entry (a `stdClass`) or `false`; `user_by()` gets the
/// field's name and the value, and answers the row or `null`.
#[php_port(name = "SpeedySpec\\WpUsers\\Users")]
pub trait UsersTwin {
    fn data_by(&self, field: Value, value: Value) -> Result<Value, PortError>;
    fn user_by(&self, field: Value, value: Value) -> Result<Value, PortError>;
}

/// `get_userdata()`: a `WP_User` or `false`.
#[php_port(name = "SpeedySpec\\WpUsers\\UserById")]
pub trait UserByIdTwin {
    fn get_userdata(&self, user_id: Value) -> Result<Value, PortError>;
}

/// `get_user_by()`: a `WP_User` or `false`.
#[php_port(name = "SpeedySpec\\WpUsers\\UserByField")]
pub trait UserByFieldTwin {
    fn get_user_by(&self, field: Value, value: Value) -> Result<Value, PortError>;
}

/// `cache_users()`.
#[php_port(name = "SpeedySpec\\WpUsers\\UserCacheWarmer")]
pub trait UserCacheWarmerTwin {
    fn cache_users(&self, ids: Value) -> Result<Value, PortError>;
}

/// The current user from Rust (`wp_get_current_user()`, `get_current_user_id()`, `is_user_logged_in()`,
/// `wp_set_current_user()`, `current_user_can()` and `current_user_can_for_site()`); the arguments come as a list.
#[php_port(name = "SpeedySpec\\WpUsers\\CurrentUser")]
pub trait CurrentUserTwin {
    fn current(&self) -> Result<Value, PortError>;
    fn id(&self) -> Result<Value, PortError>;
    fn logged_in(&self) -> Result<Value, PortError>;
    fn set(&self, id: Value, name: Value) -> Result<Value, PortError>;
    fn can(&self, capability: Value, args: Value) -> Result<Value, PortError>;
    fn can_for_site(&self, site: Value, capability: Value, args: Value)
    -> Result<Value, PortError>;
}

/// `wp_set_current_user()`: the global `$current_user` after `set_current_user`.
#[php_port(name = "SpeedySpec\\WpUsers\\CurrentUserSetter")]
pub trait CurrentUserSetterTwin {
    fn wp_set_current_user(&self, id: Value, name: Value) -> Result<Value, PortError>;
}

/// `wp_get_current_user()`: the current `WP_User`.
#[php_port(name = "SpeedySpec\\WpUsers\\CurrentUserGetter")]
pub trait CurrentUserGetterTwin {
    fn wp_get_current_user(&self) -> Result<Value, PortError>;
}

/// `is_user_logged_in()`.
#[php_port(name = "SpeedySpec\\WpUsers\\LoggedInCheck")]
pub trait LoggedInCheckTwin {
    fn is_user_logged_in(&self) -> Result<Value, PortError>;
}

/// The operation contracts' `Identity`, bound at `IDENTITY`: `user` is the id or `null` for anonymous, `args` the
/// neutral arguments as a list. A failure denies.
#[php_port(name = "SpeedySpec\\WpUsers\\Identity")]
pub trait IdentityTwin {
    fn can(&self, user: Value, capability: Value, args: Value) -> Result<Value, PortError>;
}

/// `sanitize_user()` and the escapers.
#[php_port(name = "SpeedySpec\\WpUsers\\Formatting")]
pub trait FormattingTwin {
    fn sanitize_user(&self, name: Value, strict: Value) -> Result<Value, PortError>;
    fn esc_html(&self, text: Value) -> Result<Value, PortError>;
    fn esc_attr(&self, text: Value) -> Result<Value, PortError>;
    fn esc_url(&self, url: Value) -> Result<Value, PortError>;
    fn esc_js(&self, text: Value) -> Result<Value, PortError>;
    fn parse_args(&self, args: Value) -> Result<Value, PortError>;
    fn sanitize_title(&self, title: Value) -> Result<Value, PortError>;
    fn is_email(&self, email: Value) -> Result<Value, PortError>;
    fn specialchars_decode(&self, text: Value) -> Result<Value, PortError>;
    fn sanitize_text_field(&self, text: Value) -> Result<Value, PortError>;
}

/// `WP_User_Query` and `get_users()`. A query's state crosses as an array of its eleven properties; `prepare_query()`
/// and `query()` answer the new state, and `parse_orderby()` answers `array( $term, $state )`.
#[php_port(name = "SpeedySpec\\WpUsers\\UserQueries")]
pub trait UserQueriesTwin {
    fn fill_query_vars(&self, args: Value) -> Result<Value, PortError>;
    fn prepare_query(&self, state: Value, owner: Value, query: Value) -> Result<Value, PortError>;
    fn query(&self, state: Value, owner: Value) -> Result<Value, PortError>;
    fn get_search_sql(
        &self,
        search: Value,
        columns: Value,
        wild: Value,
    ) -> Result<Value, PortError>;
    fn parse_orderby(&self, state: Value, orderby: Value) -> Result<Value, PortError>;
    fn get_users(&self, args: Value) -> Result<Value, PortError>;
}

/// user.php's counting functions.
#[php_port(name = "SpeedySpec\\WpUsers\\UserCounts")]
pub trait UserCountsTwin {
    fn count_users(&self, strategy: Value, site_id: Value) -> Result<Value, PortError>;
    fn get_user_count(&self, network_id: Value) -> Result<Value, PortError>;
    fn is_large_user_count(&self, network_id: Value) -> Result<Value, PortError>;
    fn maybe_update_user_counts(&self, network_id: Value) -> Result<Value, PortError>;
    fn update_user_counts(&self, network_id: Value) -> Result<Value, PortError>;
    fn schedule_update_user_counts(&self) -> Result<Value, PortError>;
    fn users_with_no_role(&self, site_id: Value) -> Result<Value, PortError>;
    fn count_user_posts(
        &self,
        user_id: Value,
        post_type: Value,
        public_only: Value,
    ) -> Result<Value, PortError>;
    fn count_many_users_posts(
        &self,
        users: Value,
        post_type: Value,
        public_only: Value,
    ) -> Result<Value, PortError>;
}

/// `WP_Meta_Query` and `WP_Date_Query`.
#[php_port(name = "SpeedySpec\\WpUsers\\UserQueryClauses")]
pub trait UserQueryClausesTwin {
    fn new_meta_query(&self) -> Result<Value, PortError>;
    fn meta_parse_query_vars(&self, meta: Value, qv: Value) -> Result<Value, PortError>;
    fn meta_queries(&self, meta: Value) -> Result<Value, PortError>;
    fn set_meta_queries(&self, meta: Value, queries: Value) -> Result<Value, PortError>;
    fn meta_get_sql(
        &self,
        meta: Value,
        primary_table: Value,
        context: Value,
    ) -> Result<Value, PortError>;
    fn meta_has_or_relation(&self, meta: Value) -> Result<Value, PortError>;
    fn meta_clauses(&self, meta: Value) -> Result<Value, PortError>;
    fn date_query_sql(&self, date_query: Value) -> Result<Value, PortError>;
}

/// `get_posts_by_author_sql()` and `get_post_types( array( 'public' => true ) )`.
#[php_port(name = "SpeedySpec\\WpUsers\\UserQueryPosts")]
pub trait UserQueryPostsTwin {
    fn posts_by_author_sql(
        &self,
        post_type: Value,
        full: Value,
        author: Value,
        public_only: Value,
    ) -> Result<Value, PortError>;
    fn public_post_types(&self) -> Result<Value, PortError>;
}

/// wpdb's placeholder escape and `esc_sql()`.
#[php_port(name = "SpeedySpec\\WpUsers\\SqlText")]
pub trait SqlTextTwin {
    fn placeholder_escape(&self) -> Result<Value, PortError>;
    fn remove_placeholder_escape(&self, text: Value) -> Result<Value, PortError>;
    fn esc_sql(&self, data: Value) -> Result<Value, PortError>;
}

/// `did_action()`.
#[php_port(name = "SpeedySpec\\WpUsers\\ActionCounts")]
pub trait ActionCountsTwin {
    fn did_action(&self, name: Value) -> Result<Value, PortError>;
}

/// `wp_next_scheduled()`, `wp_schedule_event()`, `wp_installing()` and `time()`.
#[php_port(name = "SpeedySpec\\WpUsers\\CountSchedule")]
pub trait CountScheduleTwin {
    fn next_scheduled(&self, hook: Value) -> Result<Value, PortError>;
    fn schedule_event(
        &self,
        timestamp: Value,
        recurrence: Value,
        hook: Value,
    ) -> Result<Value, PortError>;
    fn installing(&self) -> Result<Value, PortError>;
    fn time(&self) -> Result<Value, PortError>;
}

/// `microtime()`: `"0.12345600 1700000000"`.
#[php_port(name = "SpeedySpec\\WpUsers\\Microtime")]
pub trait MicrotimeTwin {
    fn microtime(&self) -> Result<Value, PortError>;
}

/// `clean_post_cache()` and `clean_bookmark_cache()`.
#[php_port(name = "SpeedySpec\\WpUsers\\CacheCleaners")]
pub trait CacheCleanersTwin {
    fn clean_post_cache(&self, id: Value) -> Result<Value, PortError>;
    fn clean_bookmark_cache(&self, id: Value) -> Result<Value, PortError>;
}

/// A PHP object bound at a users port's key, as that port.
pub struct PhpBound(PhpObject);

impl PhpBound {
    pub fn new(object: PhpObject) -> PhpBound {
        PhpBound(object)
    }

    fn raw(&self, method: &str, args: Vec<Value>) -> Result<Value, UserError> {
        let callable = Value::Array(vec![
            (Key::Int(0), self.0.value().clone()),
            (Key::Int(1), Value::Str(method.to_owned())),
        ]);
        speedyspec_php::call_catching(&callable, &args)
            .map(|v| v.read().into_owned())
            .map_err(|failure| failed(Thrown(failure.exception)))
    }

    fn call(&self, method: &str, args: Vec<Value>) -> Result<PhpValue, UserError> {
        let answer = self.raw(method, args)?;
        from_php(&answer).map_err(failed)
    }

    fn none(&self, method: &str, args: Vec<Value>) -> Result<(), UserError> {
        self.raw(method, args).map(|_| ())
    }

    fn yes(&self, method: &str, args: Vec<Value>) -> Result<bool, UserError> {
        Ok(!is_empty(&self.call(method, args)?))
    }

    fn maybe(&self, method: &str, args: Vec<Value>) -> Result<Option<PhpValue>, UserError> {
        Ok(match self.call(method, args)? {
            PhpValue::Null | PhpValue::Bool(false) => None,
            other => Some(other),
        })
    }
}

fn php(value: &PhpValue) -> Result<Value, UserError> {
    to_php(value).map_err(failed)
}

fn site(id: SiteId) -> Value {
    Value::Int(id.0 as i64)
}

/// `args` as a PHP list.
fn list(args: &[HookValue]) -> Value {
    Value::Array(
        args.iter()
            .cloned()
            .enumerate()
            .map(|(i, v)| (Key::Int(i as i64), v))
            .collect(),
    )
}

impl RoleStore for PhpBound {
    fn load(&self, s: SiteId, key: &[u8]) -> Result<PhpValue, UserError> {
        self.call("load", vec![site(s), string(key)])
    }

    fn save(
        &self,
        s: SiteId,
        key: &[u8],
        roles: &PhpValue,
        autoload: Option<bool>,
    ) -> Result<(), UserError> {
        let autoload = autoload.map_or(Value::Null, Value::Bool);
        self.none("save", vec![site(s), string(key), php(roles)?, autoload])
    }
}

impl Roles for PhpBound {
    fn roles(&self, s: SiteId) -> Result<RoleSet, UserError> {
        Ok(RoleSet::from_php(&self.call("roles", vec![site(s)])?))
    }

    fn role(&self, s: SiteId, name: &[u8]) -> Result<Option<RoleEntry>, UserError> {
        let found = self.call("role", vec![site(s), string(name)])?;
        if !matches!(found, PhpValue::Array(_)) {
            return Ok(None);
        }
        let set = RoleSet::from_php(&PhpValue::Array(vec![(
            speedyspec_php_serialize::PhpKey::Int(0),
            found,
        )]));
        Ok(set.0.into_iter().next().map(|(_, entry)| entry))
    }
}

impl Capabilities for PhpBound {
    fn map_meta_cap(
        &self,
        cap: &PhpValue,
        user_id: &PhpValue,
        args: &[HookValue],
    ) -> Result<HookValue, UserError> {
        self.raw("map_meta_cap", vec![php(cap)?, php(user_id)?, list(args)])
    }

    fn is_super_admin(&self, user: &PhpValue) -> Result<bool, UserError> {
        self.yes("is_super_admin", vec![php(user)?])
    }

    fn user_can(
        &self,
        user: &HookValue,
        capability: &PhpValue,
        args: &[HookValue],
    ) -> Result<bool, UserError> {
        self.yes("user_can", vec![user.clone(), php(capability)?, list(args)])
    }

    fn author_can(
        &self,
        post: &HookValue,
        capability: &PhpValue,
        args: &[HookValue],
    ) -> Result<bool, UserError> {
        self.yes(
            "author_can",
            vec![post.clone(), php(capability)?, list(args)],
        )
    }

    fn user_can_for_site(
        &self,
        user: &HookValue,
        s: &PhpValue,
        capability: &PhpValue,
        args: &[HookValue],
    ) -> Result<bool, UserError> {
        self.yes(
            "user_can_for_site",
            vec![user.clone(), php(s)?, php(capability)?, list(args)],
        )
    }
}

impl CapabilityPosts for PhpBound {
    fn post(&self, post: &HookValue) -> Result<Option<PostFacts>, UserError> {
        Ok(post_facts(self.call("post", vec![post.clone()])?))
    }

    fn post_status(&self, post: &HookValue) -> Result<Option<Vec<u8>>, UserError> {
        Ok(self
            .maybe("post_status", vec![post.clone()])?
            .map(|v| to_php_string(&v)))
    }

    fn status_object(&self, name: &[u8]) -> Result<Option<StatusFacts>, UserError> {
        Ok(status_facts(
            self.call("status_object", vec![string(name)])?,
        ))
    }

    fn post_type(&self, name: &[u8]) -> Result<Option<PostTypeFacts>, UserError> {
        Ok(type_facts(self.call("post_type", vec![string(name)])?))
    }

    fn trash_meta_status(&self, id: i64) -> Result<PhpValue, UserError> {
        self.call("trash_meta_status", vec![Value::Int(id)])
    }

    fn edit_post_cap_for_block_binding(&self, post_type: &[u8]) -> Result<PhpValue, UserError> {
        self.call("edit_post_cap_for_block_binding", vec![string(post_type)])
    }

    fn block_editor_context(&self, context: &HookValue) -> Result<BlockContextFacts, UserError> {
        Ok(block_facts(
            self.call("block_editor_context", vec![context.clone()])?,
        ))
    }

    fn meta_cap_alias(&self, cap: &PhpValue) -> Result<Option<PhpValue>, UserError> {
        self.maybe("meta_cap_alias", vec![php(cap)?])
    }
}

impl CapabilityTerms for PhpBound {
    fn term(&self, id: i64) -> Result<Option<TermFacts>, UserError> {
        Ok(match self.call("term", vec![Value::Int(id)])? {
            found @ PhpValue::Array(_) => {
                let field = |name: &str| match &found {
                    PhpValue::Array(items) => speedyspec_php_serialize::semantics::get(items, name)
                        .cloned()
                        .unwrap_or(PhpValue::Null),
                    _ => PhpValue::Null,
                };
                Some(TermFacts {
                    term_id: to_php_int(&field("term_id")),
                    taxonomy: to_php_string(&field("taxonomy")),
                })
            }
            _ => None,
        })
    }

    fn taxonomy_cap(&self, taxonomy: &[u8], name: &[u8]) -> Result<Option<PhpValue>, UserError> {
        self.maybe("taxonomy_cap", vec![string(taxonomy), string(name)])
    }
}

impl Comments for PhpBound {
    fn comment_post_id(&self, id: &HookValue) -> Result<Option<PhpValue>, UserError> {
        self.maybe("comment_post_id", vec![id.clone()])
    }
}

impl ObjectMeta for PhpBound {
    fn subtype(&self, object_type: &str, id: i64) -> Result<Vec<u8>, UserError> {
        Ok(to_php_string(&self.call(
            "subtype",
            vec![Value::Str(object_type.into()), Value::Int(id)],
        )?))
    }

    fn is_protected(&self, key: &PhpValue, object_type: &str) -> Result<bool, UserError> {
        self.yes(
            "is_protected",
            vec![php(key)?, Value::Str(object_type.into())],
        )
    }
}

impl FileMods for PhpBound {
    fn allowed(&self, context: &str) -> Result<bool, UserError> {
        self.yes("allowed", vec![Value::Str(context.into())])
    }
}

impl Constants for PhpBound {
    fn is_true(&self, name: &str) -> Result<bool, UserError> {
        self.yes("is_true", vec![Value::Str(name.into())])
    }

    fn is_defined(&self, name: &str) -> Result<bool, UserError> {
        self.yes("is_defined", vec![Value::Str(name.into())])
    }

    fn value(&self, name: &str) -> Result<Option<PhpValue>, UserError> {
        self.maybe("value", vec![Value::Str(name.into())])
    }

    fn define(&self, name: &str, value: &PhpValue) -> Result<bool, UserError> {
        self.yes("define", vec![Value::Str(name.into()), php(value)?])
    }
}

impl Sites for PhpBound {
    fn is_multisite(&self) -> Result<bool, UserError> {
        self.yes("is_multisite", Vec::new())
    }

    fn current_blog_id(&self) -> Result<u64, UserError> {
        Ok(to_php_int(&self.call("current_blog_id", Vec::new())?).max(0) as u64)
    }

    fn blog_prefix(&self, s: u64) -> Result<Vec<u8>, UserError> {
        Ok(to_php_string(
            &self.call("blog_prefix", vec![Value::Int(s as i64)])?,
        ))
    }

    fn blog_option(&self, s: u64, name: &[u8], default: &PhpValue) -> Result<PhpValue, UserError> {
        self.call(
            "blog_option",
            vec![Value::Int(s as i64), string(name), php(default)?],
        )
    }

    fn update_blog_option(&self, s: u64, name: &[u8], value: &PhpValue) -> Result<bool, UserError> {
        self.yes(
            "update_blog_option",
            vec![Value::Int(s as i64), string(name), php(value)?],
        )
    }

    fn base_prefix(&self) -> Result<Vec<u8>, UserError> {
        Ok(to_php_string(&self.call("base_prefix", Vec::new())?))
    }

    fn switch_to_blog(&self, s: &PhpValue) -> Result<bool, UserError> {
        self.yes("switch_to_blog", vec![php(s)?])
    }

    fn restore_current_blog(&self) -> Result<bool, UserError> {
        self.yes("restore_current_blog", Vec::new())
    }

    fn site(&self, id: i64) -> Result<Option<SiteFacts>, UserError> {
        Ok(site_facts(&self.call("site", vec![Value::Int(id)])?))
    }

    fn sites(&self, ids: &[i64], all: bool) -> Result<Vec<SiteFacts>, UserError> {
        let ids = Value::Array(
            ids.iter()
                .enumerate()
                .map(|(i, id)| (Key::Int(i as i64), Value::Int(*id)))
                .collect(),
        );
        Ok(match self.call("sites", vec![ids, Value::Bool(all)])? {
            PhpValue::Array(found) => found.iter().filter_map(|(_, s)| site_facts(s)).collect(),
            _ => Vec::new(),
        })
    }

    fn is_main_site(&self) -> Result<bool, UserError> {
        self.yes("is_main_site", Vec::new())
    }

    fn is_large_network_users(&self) -> Result<bool, UserError> {
        self.yes("is_large_network_users", Vec::new())
    }

    fn current_network_id(&self) -> Result<u64, UserError> {
        Ok(to_php_int(&self.call("current_network_id", Vec::new())?).max(0) as u64)
    }

    fn is_user_spammy(&self, user: &HookValue) -> Result<bool, UserError> {
        self.yes("is_user_spammy", vec![user.clone()])
    }

    fn network(&self) -> Result<Option<speedyspec_wp_users_contracts::Network>, UserError> {
        let Some(PhpValue::Array(items)) = self.maybe("network", Vec::new())? else {
            return Ok(None);
        };
        let text = |name: &[u8]| {
            items
                .iter()
                .find(|(k, _)| matches!(k, speedyspec_php_serialize::PhpKey::Str(s) if s == name))
                .map(|(_, v)| String::from_utf8_lossy(&to_php_string(v)).into_owned())
                .unwrap_or_default()
        };
        Ok(Some(speedyspec_wp_users_contracts::Network {
            path: text(b"path"),
            domain: text(b"domain"),
            cookie_domain: text(b"cookie_domain"),
        }))
    }

    fn is_subdomain_install(&self) -> Result<bool, UserError> {
        self.yes("is_subdomain_install", Vec::new())
    }
}

impl UserLookup for PhpBound {
    fn user_login(&self, user: &PhpValue) -> Result<Option<Vec<u8>>, UserError> {
        Ok(self
            .maybe("user_login", vec![php(user)?])?
            .map(|v| to_php_string(&v)))
    }

    fn has_cap(&self, user: &PhpValue, cap: &[u8]) -> Result<bool, UserError> {
        self.yes("has_cap", vec![php(user)?, string(cap)])
    }

    fn user_can(&self, user_id: &PhpValue, cap: &[u8]) -> Result<bool, UserError> {
        self.yes("user_can", vec![php(user_id)?, string(cap)])
    }

    fn current_user_id(&self) -> Result<i64, UserError> {
        Ok(to_php_int(&self.call("current_user_id", Vec::new())?))
    }

    fn current_user(&self) -> Result<HookValue, UserError> {
        self.raw("current_user", Vec::new())
    }
}

impl Translator for PhpBound {
    fn translate(&self, text: &str, context: Option<&str>) -> Result<String, UserError> {
        let context = context.map_or(Value::Null, |c| Value::Str(c.into()));
        let answer = self.call("translate", vec![Value::Str(text.into()), context])?;
        Ok(String::from_utf8_lossy(&to_php_string(&answer)).into_owned())
    }
}

impl Notices for PhpBound {
    fn doing_it_wrong(
        &self,
        function: &str,
        message: &str,
        version: &str,
    ) -> Result<(), UserError> {
        self.none(
            "doing_it_wrong",
            [function, message, version]
                .map(|s| Value::Str(s.into()))
                .to_vec(),
        )
    }

    fn deprecated_function(
        &self,
        function: &str,
        version: &str,
        replacement: &str,
    ) -> Result<(), UserError> {
        self.none(
            "deprecated_function",
            [function, version, replacement]
                .map(|s| Value::Str(s.into()))
                .to_vec(),
        )
    }

    fn deprecated_hook(
        &self,
        hook: &str,
        version: &str,
        replacement: &str,
    ) -> Result<(), UserError> {
        self.none(
            "deprecated_hook",
            [hook, version, replacement]
                .map(|s| Value::Str(s.into()))
                .to_vec(),
        )
    }

    fn deprecated_argument(
        &self,
        function: &str,
        version: &str,
        message: &str,
    ) -> Result<(), UserError> {
        self.none(
            "deprecated_argument",
            [function, version, message]
                .map(|s| Value::Str(s.into()))
                .to_vec(),
        )
    }

    fn trigger_error(&self, function: &str, message: &str, level: i64) -> Result<(), UserError> {
        self.none(
            "trigger_error",
            vec![
                Value::Str(function.into()),
                Value::Str(message.into()),
                Value::Int(level),
            ],
        )
    }
}

/// A field's name as the twins pass it.
fn field_name(field: UserField) -> Value {
    Value::Str(
        match field {
            UserField::Id => "id",
            UserField::Slug => "slug",
            UserField::Email => "email",
            UserField::Login => "login",
        }
        .into(),
    )
}

/// A row a PHP implementation answered (an array or an object of its columns), as a [`User`].
fn row(value: PhpValue) -> Option<User> {
    let data = match value {
        PhpValue::Array(properties) => PhpValue::Object {
            class: "stdClass".into(),
            properties,
        },
        object @ PhpValue::Object { .. } => object,
        _ => return None,
    };
    UserDataMapper::from_data(&data)
}

impl UserRepository for PhpBound {
    fn engine(&self) -> String {
        self.call("engine", Vec::new())
            .map(|v| String::from_utf8_lossy(&to_php_string(&v)).into_owned())
            .unwrap_or_default()
    }

    fn find_by(&self, field: UserField, value: &[u8]) -> Result<Option<User>, UserError> {
        Ok(self
            .maybe("find_by", vec![field_name(field), string(value)])?
            .and_then(row))
    }

    fn find_many(&self, ids: &[UserId]) -> Result<Vec<User>, UserError> {
        let list = Value::Array(
            ids.iter()
                .enumerate()
                .map(|(i, id)| (Key::Int(i as i64), Value::Int(id.0)))
                .collect(),
        );
        Ok(match self.call("find_many", vec![list])? {
            PhpValue::Array(rows) => rows.into_iter().filter_map(|(_, r)| row(r)).collect(),
            _ => Vec::new(),
        })
    }

    fn insert(&self, row: &UserChanges) -> Result<UserId, UserError> {
        Ok(UserId(to_php_int(
            &self.call("insert", vec![columns(row)?])?,
        )))
    }

    fn update(&self, id: UserId, changes: &UserChanges) -> Result<(), UserError> {
        self.none("update", vec![Value::Int(id.0), columns(changes)?])
    }

    fn delete(&self, id: UserId) -> Result<bool, UserError> {
        self.yes("delete", vec![Value::Int(id.0)])
    }

    fn nicename_owner(&self, nicename: &[u8], login: &[u8]) -> Result<Option<UserId>, UserError> {
        Ok(self
            .maybe("nicename_owner", vec![string(nicename), string(login)])?
            .map(|id| UserId(to_php_int(&id))))
    }
}

/// A column map as the array the repository twin gets.
fn columns(changes: &UserChanges) -> Result<Value, UserError> {
    let mut items = Vec::new();
    for (column, value) in &changes.0 {
        items.push((
            Key::Str(String::from_utf8_lossy(column).into_owned()),
            php(value)?,
        ));
    }
    Ok(Value::Array(items))
}

impl Users for PhpBound {
    fn data_by(&self, field: &PhpValue, value: &PhpValue) -> Result<Option<PhpValue>, UserError> {
        self.maybe("data_by", vec![php(field)?, php(value)?])
    }

    fn user_by(&self, field: UserField, value: &[u8]) -> Result<Option<User>, UserError> {
        Ok(self
            .maybe("user_by", vec![field_name(field), string(value)])?
            .and_then(row))
    }
}

impl UserById for PhpBound {
    fn get_userdata(&self, user_id: &HookValue) -> Result<HookValue, UserError> {
        self.raw("get_userdata", vec![user_id.clone()])
    }
}

impl UserByField for PhpBound {
    fn get_user_by(&self, field: &HookValue, value: &HookValue) -> Result<HookValue, UserError> {
        self.raw("get_user_by", vec![field.clone(), value.clone()])
    }
}

impl UserCacheWarmer for PhpBound {
    fn cache_users(&self, ids: &HookValue) -> Result<(), UserError> {
        self.none("cache_users", vec![ids.clone()])
    }
}

impl CurrentUser for PhpBound {
    fn current(&self) -> Result<HookValue, UserError> {
        self.raw("current", Vec::new())
    }

    fn id(&self) -> Result<i64, UserError> {
        Ok(to_php_int(&self.call("id", Vec::new())?))
    }

    fn logged_in(&self) -> Result<bool, UserError> {
        self.yes("logged_in", Vec::new())
    }

    fn set(&self, id: &HookValue, name: &HookValue) -> Result<HookValue, UserError> {
        self.raw("set", vec![id.clone(), name.clone()])
    }

    fn can(&self, capability: &PhpValue, args: &[HookValue]) -> Result<bool, UserError> {
        self.yes("can", vec![php(capability)?, list(args)])
    }

    fn can_for_site(
        &self,
        s: &HookValue,
        capability: &PhpValue,
        args: &[HookValue],
    ) -> Result<bool, UserError> {
        self.yes(
            "can_for_site",
            vec![s.clone(), php(capability)?, list(args)],
        )
    }
}

impl CurrentUserSetter for PhpBound {
    fn wp_set_current_user(
        &self,
        id: &HookValue,
        name: &HookValue,
    ) -> Result<HookValue, UserError> {
        self.raw("wp_set_current_user", vec![id.clone(), name.clone()])
    }
}

impl CurrentUserGetter for PhpBound {
    fn wp_get_current_user(&self) -> Result<HookValue, UserError> {
        self.raw("wp_get_current_user", Vec::new())
    }
}

impl LoggedInCheck for PhpBound {
    fn is_user_logged_in(&self) -> Result<bool, UserError> {
        self.yes("is_user_logged_in", Vec::new())
    }
}

impl speedyspec_operation_contracts::Identity for PhpBound {
    fn can(
        &self,
        user: Option<u64>,
        capability: &str,
        args: &[speedyspec_operation_contracts::Value],
    ) -> bool {
        let user = user.map_or(Value::Null, |u| Value::Int(i64::try_from(u).unwrap_or(0)));
        let args = Value::Array(
            args.iter()
                .enumerate()
                .map(|(i, v)| (Key::Int(i as i64), crate::consumers::neutral_php(v)))
                .collect(),
        );
        let answer = self.raw("can", vec![user, Value::Str(capability.to_owned()), args]);
        let _ = crate::adapters::take_parked();
        match answer {
            Ok(can) => crate::adapters::truthy(&can),
            Err(err) => {
                eprintln!("speedyspec_wordpress: the capability check user_can() failed: {err}");
                false
            }
        }
    }
}

impl Formatting for PhpBound {
    fn sanitize_user(&self, name: &PhpValue, strict: bool) -> Result<PhpValue, UserError> {
        self.call("sanitize_user", vec![php(name)?, Value::Bool(strict)])
    }

    fn esc_html(&self, text: &PhpValue) -> Result<PhpValue, UserError> {
        self.call("esc_html", vec![php(text)?])
    }

    fn esc_attr(&self, text: &PhpValue) -> Result<PhpValue, UserError> {
        self.call("esc_attr", vec![php(text)?])
    }

    fn esc_url(&self, url: &PhpValue) -> Result<PhpValue, UserError> {
        self.call("esc_url", vec![php(url)?])
    }

    fn esc_js(&self, text: &PhpValue) -> Result<PhpValue, UserError> {
        self.call("esc_js", vec![php(text)?])
    }

    fn parse_args(&self, args: &PhpValue) -> Result<PhpValue, UserError> {
        self.call("parse_args", vec![php(args)?])
    }

    fn sanitize_title(&self, title: &PhpValue) -> Result<PhpValue, UserError> {
        self.call("sanitize_title", vec![php(title)?])
    }

    fn is_email(&self, email: &PhpValue) -> Result<PhpValue, UserError> {
        self.call("is_email", vec![php(email)?])
    }

    fn specialchars_decode(&self, text: &PhpValue) -> Result<PhpValue, UserError> {
        self.call("specialchars_decode", vec![php(text)?])
    }

    fn sanitize_text_field(&self, text: &PhpValue) -> Result<PhpValue, UserError> {
        self.call("sanitize_text_field", vec![php(text)?])
    }
}

/// A query's state as the array the `UserQueries` twin takes.
fn state_array(state: &UserQueryState) -> Result<Value, UserError> {
    let fields = [
        &state.query_vars,
        &state.results,
        &state.total_users,
        &state.meta_query,
        &state.request,
        &state.compat_fields,
        &state.query_fields,
        &state.query_from,
        &state.query_where,
        &state.query_orderby,
        &state.query_limit,
    ];
    let mut items = Vec::new();
    for (name, value) in USER_QUERY_PROPERTIES.iter().zip(fields) {
        items.push((Key::Str((*name).into()), php(value)?));
    }
    Ok(Value::Array(items))
}

/// The state the `UserQueries` twin answers, over `state`: each property it names.
fn adopt_state(state: &mut UserQueryState, answer: &PhpValue) {
    let PhpValue::Array(items) = answer else {
        return;
    };
    for (key, value) in items {
        let speedyspec_php_serialize::PhpKey::Str(name) = key else {
            continue;
        };
        let slot = match name.as_slice() {
            b"query_vars" => &mut state.query_vars,
            b"results" => &mut state.results,
            b"total_users" => &mut state.total_users,
            b"meta_query" => &mut state.meta_query,
            b"request" => &mut state.request,
            b"compat_fields" => &mut state.compat_fields,
            b"query_fields" => &mut state.query_fields,
            b"query_from" => &mut state.query_from,
            b"query_where" => &mut state.query_where,
            b"query_orderby" => &mut state.query_orderby,
            b"query_limit" => &mut state.query_limit,
            _ => continue,
        };
        *slot = value.clone();
    }
}

impl UserQueries for PhpBound {
    fn fill_query_vars(&self, args: &PhpValue) -> Result<PhpValue, UserError> {
        self.call("fill_query_vars", vec![php(args)?])
    }

    fn prepare_query(
        &self,
        state: &mut UserQueryState,
        owner: &HookValue,
        query: &PhpValue,
    ) -> Result<(), UserError> {
        let answer = self.call(
            "prepare_query",
            vec![state_array(state)?, owner.clone(), php(query)?],
        )?;
        adopt_state(state, &answer);
        Ok(())
    }

    fn query(&self, state: &mut UserQueryState, owner: &HookValue) -> Result<(), UserError> {
        let answer = self.call("query", vec![state_array(state)?, owner.clone()])?;
        adopt_state(state, &answer);
        Ok(())
    }

    fn get_search_sql(
        &self,
        search: &PhpValue,
        columns: &PhpValue,
        wild: &PhpValue,
    ) -> Result<Vec<u8>, UserError> {
        Ok(to_php_string(&self.call(
            "get_search_sql",
            vec![php(search)?, php(columns)?, php(wild)?],
        )?))
    }

    fn parse_orderby(
        &self,
        state: &mut UserQueryState,
        orderby: &PhpValue,
    ) -> Result<PhpValue, UserError> {
        let answer = self.call("parse_orderby", vec![state_array(state)?, php(orderby)?])?;
        let PhpValue::Array(items) = answer else {
            return Ok(PhpValue::Str(Vec::new()));
        };
        let at = |i: i64| {
            items
                .iter()
                .find(|(k, _)| *k == speedyspec_php_serialize::PhpKey::Int(i))
                .map(|(_, v)| v.clone())
        };
        if let Some(next) = at(1) {
            adopt_state(state, &next);
        }
        Ok(at(0).unwrap_or(PhpValue::Str(Vec::new())))
    }

    fn get_users(&self, args: &PhpValue) -> Result<HookValue, UserError> {
        self.raw("get_users", vec![php(args)?])
    }
}

impl UserCounts for PhpBound {
    fn count_users(&self, strategy: &PhpValue, site_id: &PhpValue) -> Result<PhpValue, UserError> {
        self.call("count_users", vec![php(strategy)?, php(site_id)?])
    }
    fn get_user_count(&self, network_id: &PhpValue) -> Result<i64, UserError> {
        Ok(to_php_int(
            &self.call("get_user_count", vec![php(network_id)?])?,
        ))
    }
    fn is_large_user_count(&self, network_id: &PhpValue) -> Result<HookValue, UserError> {
        self.raw("is_large_user_count", vec![php(network_id)?])
    }
    fn maybe_update_user_counts(&self, network_id: &PhpValue) -> Result<HookValue, UserError> {
        self.raw("maybe_update_user_counts", vec![php(network_id)?])
    }
    fn update_user_counts(&self, network_id: &PhpValue) -> Result<bool, UserError> {
        self.yes("update_user_counts", vec![php(network_id)?])
    }
    fn schedule_update_user_counts(&self) -> Result<(), UserError> {
        self.none("schedule_update_user_counts", Vec::new())
    }
    fn users_with_no_role(&self, site_id: &PhpValue) -> Result<PhpValue, UserError> {
        self.call("users_with_no_role", vec![php(site_id)?])
    }
    fn count_user_posts(
        &self,
        u: &PhpValue,
        t: &PhpValue,
        p: &PhpValue,
    ) -> Result<HookValue, UserError> {
        self.raw("count_user_posts", vec![php(u)?, php(t)?, php(p)?])
    }
    fn count_many_users_posts(
        &self,
        u: &PhpValue,
        t: &PhpValue,
        p: &PhpValue,
    ) -> Result<HookValue, UserError> {
        self.raw("count_many_users_posts", vec![php(u)?, php(t)?, php(p)?])
    }
}

impl UserQueryClauses for PhpBound {
    fn new_meta_query(&self) -> Result<HookValue, UserError> {
        self.raw("new_meta_query", Vec::new())
    }
    fn meta_parse_query_vars(&self, meta: &HookValue, qv: &PhpValue) -> Result<(), UserError> {
        self.none("meta_parse_query_vars", vec![meta.clone(), php(qv)?])
    }
    fn meta_queries(&self, meta: &HookValue) -> Result<PhpValue, UserError> {
        self.call("meta_queries", vec![meta.clone()])
    }
    fn set_meta_queries(&self, meta: &HookValue, queries: &PhpValue) -> Result<(), UserError> {
        self.none("set_meta_queries", vec![meta.clone(), php(queries)?])
    }
    fn meta_get_sql(
        &self,
        meta: &HookValue,
        table: &[u8],
        context: &HookValue,
    ) -> Result<PhpValue, UserError> {
        self.call(
            "meta_get_sql",
            vec![meta.clone(), string(table), context.clone()],
        )
    }
    fn meta_has_or_relation(&self, meta: &HookValue) -> Result<bool, UserError> {
        self.yes("meta_has_or_relation", vec![meta.clone()])
    }
    fn meta_clauses(&self, meta: &HookValue) -> Result<PhpValue, UserError> {
        self.call("meta_clauses", vec![meta.clone()])
    }
    fn date_query_sql(&self, date_query: &PhpValue) -> Result<PhpValue, UserError> {
        self.call("date_query_sql", vec![php(date_query)?])
    }
}

impl UserQueryPosts for PhpBound {
    fn posts_by_author_sql(
        &self,
        t: &PhpValue,
        full: bool,
        author: &PhpValue,
        p: &PhpValue,
    ) -> Result<Vec<u8>, UserError> {
        Ok(to_php_string(&self.call(
            "posts_by_author_sql",
            vec![php(t)?, Value::Bool(full), php(author)?, php(p)?],
        )?))
    }
    fn public_post_types(&self) -> Result<PhpValue, UserError> {
        self.call("public_post_types", Vec::new())
    }
}

impl SqlText for PhpBound {
    fn placeholder_escape(&self) -> Vec<u8> {
        self.call("placeholder_escape", Vec::new())
            .map_or_else(|_| Vec::new(), |v| to_php_string(&v))
    }
    fn remove_placeholder_escape(&self, text: &[u8]) -> Result<Vec<u8>, UserError> {
        Ok(to_php_string(
            &self.call("remove_placeholder_escape", vec![string(text)])?,
        ))
    }
    fn esc_sql(&self, data: &PhpValue) -> Result<PhpValue, UserError> {
        self.call("esc_sql", vec![php(data)?])
    }
}

impl ActionCounts for PhpBound {
    fn did_action(&self, name: &str) -> Result<i64, UserError> {
        Ok(to_php_int(
            &self.call("did_action", vec![Value::Str(name.into())])?,
        ))
    }
}

impl CountSchedule for PhpBound {
    fn next_scheduled(&self, hook: &str) -> Result<HookValue, UserError> {
        self.raw("next_scheduled", vec![Value::Str(hook.into())])
    }
    fn schedule_event(
        &self,
        timestamp: i64,
        recurrence: &str,
        hook: &str,
    ) -> Result<HookValue, UserError> {
        self.raw(
            "schedule_event",
            vec![
                Value::Int(timestamp),
                Value::Str(recurrence.into()),
                Value::Str(hook.into()),
            ],
        )
    }
    fn installing(&self) -> Result<bool, UserError> {
        self.yes("installing", Vec::new())
    }
    fn time(&self) -> i64 {
        self.call("time", Vec::new()).map_or(0, |v| to_php_int(&v))
    }
}

impl Microtime for PhpBound {
    fn microtime(&self) -> Result<Vec<u8>, UserError> {
        Ok(to_php_string(&self.call("microtime", Vec::new())?))
    }
}

impl CacheCleaners for PhpBound {
    fn clean_post_cache(&self, id: i64) -> Result<(), UserError> {
        self.none("clean_post_cache", vec![Value::Int(id)])
    }

    fn clean_bookmark_cache(&self, id: i64) -> Result<(), UserError> {
        self.none("clean_bookmark_cache", vec![Value::Int(id)])
    }
}

/// The twins' adapters for the container ports.
pub(crate) fn role_store(object: PhpObject) -> Rc<dyn RoleStore> {
    Rc::new(PhpBound::new(object))
}

pub(crate) fn roles(object: PhpObject) -> Rc<dyn Roles> {
    Rc::new(PhpBound::new(object))
}

pub(crate) fn capabilities(object: PhpObject) -> Rc<dyn Capabilities> {
    Rc::new(PhpBound::new(object))
}

pub(crate) fn capability_posts(object: PhpObject) -> Rc<dyn CapabilityPosts> {
    Rc::new(PhpBound::new(object))
}

pub(crate) fn capability_terms(object: PhpObject) -> Rc<dyn CapabilityTerms> {
    Rc::new(PhpBound::new(object))
}

pub(crate) fn comments(object: PhpObject) -> Rc<dyn Comments> {
    Rc::new(PhpBound::new(object))
}

pub(crate) fn object_meta(object: PhpObject) -> Rc<dyn ObjectMeta> {
    Rc::new(PhpBound::new(object))
}

pub(crate) fn file_mods(object: PhpObject) -> Rc<dyn FileMods> {
    Rc::new(PhpBound::new(object))
}

pub(crate) fn constants(object: PhpObject) -> Rc<dyn Constants> {
    Rc::new(PhpBound::new(object))
}

pub(crate) fn sites(object: PhpObject) -> Rc<dyn Sites> {
    Rc::new(PhpBound::new(object))
}

pub(crate) fn user_lookup(object: PhpObject) -> Rc<dyn UserLookup> {
    Rc::new(PhpBound::new(object))
}

pub(crate) fn translator(object: PhpObject) -> Rc<dyn Translator> {
    Rc::new(PhpBound::new(object))
}

pub(crate) fn notices(object: PhpObject) -> Rc<dyn Notices> {
    Rc::new(PhpBound::new(object))
}

pub(crate) fn user_repository(object: PhpObject) -> Rc<dyn UserRepository> {
    Rc::new(PhpBound::new(object))
}

pub(crate) fn users(object: PhpObject) -> Rc<dyn Users> {
    Rc::new(PhpBound::new(object))
}

pub(crate) fn user_by_id(object: PhpObject) -> Rc<dyn UserById> {
    Rc::new(PhpBound::new(object))
}

pub(crate) fn user_by_field(object: PhpObject) -> Rc<dyn UserByField> {
    Rc::new(PhpBound::new(object))
}

pub(crate) fn user_cache_warmer(object: PhpObject) -> Rc<dyn UserCacheWarmer> {
    Rc::new(PhpBound::new(object))
}

pub(crate) fn formatting(object: PhpObject) -> Rc<dyn Formatting> {
    Rc::new(PhpBound::new(object))
}

pub(crate) fn microtime(object: PhpObject) -> Rc<dyn Microtime> {
    Rc::new(PhpBound::new(object))
}

pub(crate) fn cache_cleaners(object: PhpObject) -> Rc<dyn CacheCleaners> {
    Rc::new(PhpBound::new(object))
}

pub(crate) fn current_user(object: PhpObject) -> Rc<dyn CurrentUser> {
    Rc::new(PhpBound::new(object))
}

pub(crate) fn current_user_setter(object: PhpObject) -> Rc<dyn CurrentUserSetter> {
    Rc::new(PhpBound::new(object))
}

pub(crate) fn current_user_getter(object: PhpObject) -> Rc<dyn CurrentUserGetter> {
    Rc::new(PhpBound::new(object))
}

pub(crate) fn logged_in_check(object: PhpObject) -> Rc<dyn LoggedInCheck> {
    Rc::new(PhpBound::new(object))
}

pub(crate) fn identity(object: PhpObject) -> Rc<dyn speedyspec_operation_contracts::Identity> {
    Rc::new(PhpBound::new(object))
}

pub(crate) fn user_queries(object: PhpObject) -> Rc<dyn UserQueries> {
    Rc::new(PhpBound::new(object))
}

pub(crate) fn user_counts(object: PhpObject) -> Rc<dyn UserCounts> {
    Rc::new(PhpBound::new(object))
}

pub(crate) fn user_query_clauses(object: PhpObject) -> Rc<dyn UserQueryClauses> {
    Rc::new(PhpBound::new(object))
}

pub(crate) fn user_query_posts(object: PhpObject) -> Rc<dyn UserQueryPosts> {
    Rc::new(PhpBound::new(object))
}

pub(crate) fn sql_text(object: PhpObject) -> Rc<dyn SqlText> {
    Rc::new(PhpBound::new(object))
}

pub(crate) fn action_counts(object: PhpObject) -> Rc<dyn ActionCounts> {
    Rc::new(PhpBound::new(object))
}

pub(crate) fn count_schedule(object: PhpObject) -> Rc<dyn CountSchedule> {
    Rc::new(PhpBound::new(object))
}

// ----- The write ports.

/// user.php's and wp-admin/includes/user.php's writing functions. The writes answer the new or updated id, or a
/// `WP_Error`; the others answer as the functions do.
#[php_port(name = "SpeedySpec\\WpUsers\\UserWrites")]
pub trait UserWritesTwin {
    fn insert_user(&self, userdata: Value) -> Result<Value, PortError>;
    fn update_user(&self, userdata: Value) -> Result<Value, PortError>;
    fn create_user(
        &self,
        username: Value,
        password: Value,
        email: Value,
    ) -> Result<Value, PortError>;
    fn delete_user(&self, id: Value, reassign: Value) -> Result<Value, PortError>;
    fn editable_roles(&self) -> Result<Value, PortError>;
    fn username_exists(&self, username: Value) -> Result<Value, PortError>;
    fn email_exists(&self, email: Value) -> Result<Value, PortError>;
    fn validate_username(&self, username: Value) -> Result<Value, PortError>;
    fn register_new_user(&self, login: Value, email: Value) -> Result<Value, PortError>;
    fn send_new_user_notifications(
        &self,
        user_id: Value,
        notify: Value,
    ) -> Result<Value, PortError>;
    fn send_confirmation_on_profile_email(&self, user_id: Value) -> Result<Value, PortError>;
    fn new_user_email_admin_notice(&self) -> Result<Value, PortError>;
    fn register_persisted_preferences_meta(&self) -> Result<Value, PortError>;
}

/// pluggable.php's `wp_set_password( $password, $user_id )`.
#[php_port(name = "SpeedySpec\\WpUsers\\PasswordSetter")]
pub trait PasswordSetterTwin {
    fn set_password(&self, password: Value, user_id: Value) -> Result<Value, PortError>;
}

/// `wp_hash_password()`, `wp_generate_password()` and `wp_rand()`.
#[php_port(name = "SpeedySpec\\WpUsers\\Passwords")]
pub trait PasswordsTwin {
    fn hash(&self, password: Value) -> Result<Value, PortError>;
    fn generate(&self, length: Value, special: Value) -> Result<Value, PortError>;
    fn rand(&self) -> Result<Value, PortError>;
    fn check(&self, password: Value, hash: Value, user_id: Value) -> Result<Value, PortError>;
    fn needs_rehash(&self, hash: Value, user_id: Value) -> Result<Value, PortError>;
}

/// `wp_mail()`.
#[php_port(name = "SpeedySpec\\WpUsers\\Mailer")]
pub trait MailerTwin {
    fn mail(
        &self,
        to: Value,
        subject: Value,
        message: Value,
        headers: Value,
    ) -> Result<Value, PortError>;
}

/// `wp_delete_link()`.
#[php_port(name = "SpeedySpec\\WpUsers\\Links")]
pub trait LinksTwin {
    fn delete_link(&self, id: Value) -> Result<Value, PortError>;
}

/// The posts `wp_delete_user()` reaches: `post_types()` answers a list of `array( 'name' => …,
/// 'delete_with_user' => …, 'supports_author' => … )`.
#[php_port(name = "SpeedySpec\\WpUsers\\UserPosts")]
pub trait UserPostsTwin {
    fn post_types(&self) -> Result<Value, PortError>;
    fn delete_post(&self, id: Value) -> Result<Value, PortError>;
}

/// The locale switching.
#[php_port(name = "SpeedySpec\\WpUsers\\Locales")]
pub trait LocalesTwin {
    fn switch_to_user_locale(&self, user_id: Value) -> Result<Value, PortError>;
    fn restore_previous_locale(&self) -> Result<Value, PortError>;
    fn available_languages(&self) -> Result<Value, PortError>;
}

/// `home_url()`, `self_admin_url()`, `wp_login_url()` and `wp_nonce_url()`.
#[php_port(name = "SpeedySpec\\WpUsers\\Urls")]
pub trait UrlsTwin {
    fn home_url(&self) -> Result<Value, PortError>;
    fn self_admin_url(&self, path: Value) -> Result<Value, PortError>;
    fn login_url(&self) -> Result<Value, PortError>;
    fn nonce_url(&self, url: Value, action: Value) -> Result<Value, PortError>;
    fn lostpassword_url(&self) -> Result<Value, PortError>;
    fn login_url_for(&self, redirect: Value, force_reauth: Value) -> Result<Value, PortError>;
}

/// `WP_Error` objects: `new_error()` answers one, the others take it.
#[php_port(name = "SpeedySpec\\WpUsers\\ErrorObjects")]
pub trait ErrorObjectsTwin {
    fn new_error(&self) -> Result<Value, PortError>;
    fn add(
        &self,
        error: Value,
        code: Value,
        message: Value,
        data: Value,
    ) -> Result<Value, PortError>;
    fn has_errors(&self, error: Value) -> Result<Value, PortError>;
    fn is_error(&self, value: Value) -> Result<Value, PortError>;
    fn error_code(&self, error: Value) -> Result<Value, PortError>;
}

/// `$_POST`, `$_COOKIE` and `$GLOBALS`: `post()` and `cookie()` answer `array( $isset, $value )`.
#[php_port(name = "SpeedySpec\\WpUsers\\RequestValues")]
pub trait RequestValuesTwin {
    fn post(&self, key: Value) -> Result<Value, PortError>;
    fn set_post(&self, key: Value, value: Value) -> Result<Value, PortError>;
    fn cookie(&self, key: Value) -> Result<Value, PortError>;
    fn global(&self, name: Value) -> Result<Value, PortError>;
    fn set_global(&self, name: Value, value: Value) -> Result<Value, PortError>;
    /// `array( isset( $_REQUEST[ $key ] ), $_REQUEST[ $key ] ?? null )`.
    fn request(&self, key: Value) -> Result<Value, PortError>;
    /// `array( isset( $_SERVER[ $name ] ), $_SERVER[ $name ] ?? null )`.
    fn server(&self, name: Value) -> Result<Value, PortError>;
    fn is_ssl(&self) -> Result<Value, PortError>;
    fn is_blog_admin(&self) -> Result<Value, PortError>;
    fn is_network_admin(&self) -> Result<Value, PortError>;
}

/// `wp_admin_notice()`.
#[php_port(name = "SpeedySpec\\WpUsers\\AdminNotices")]
pub trait AdminNoticesTwin {
    fn admin_notice(&self, message: Value, args: Value) -> Result<Value, PortError>;
}

/// `register_meta()`.
#[php_port(name = "SpeedySpec\\WpUsers\\MetaRegistration")]
pub trait MetaRegistrationTwin {
    fn register_meta(
        &self,
        object_type: Value,
        key: Value,
        args: Value,
    ) -> Result<Value, PortError>;
}

/// The auth cookie refresh.
#[php_port(name = "SpeedySpec\\WpUsers\\AuthCookieRefresh")]
pub trait AuthCookieRefreshTwin {
    fn logged_in_cookie(&self) -> Result<Value, PortError>;
    fn clear(&self) -> Result<Value, PortError>;
    fn set(&self, user_id: Value, remember: Value, token: Value) -> Result<Value, PortError>;
}

/// `wp_new_user_notification( $user_id, null, $notify )`.
#[php_port(name = "SpeedySpec\\WpUsers\\NewUserNotification")]
pub trait NewUserNotificationTwin {
    fn notify(&self, user_id: Value, notify: Value) -> Result<Value, PortError>;
}

/// A write's answer: an id, or the `WP_Error` read into the users API's error value.
fn write_result(answer: Value) -> Result<UserWriteResult, UserError> {
    let is_error = crate::adapters::call_php("is_wp_error", std::slice::from_ref(&answer))?;
    if !crate::adapters::truthy(&is_error) {
        return Ok(Ok(to_php_int(&from_php(&answer).map_err(failed)?)));
    }
    let read = |method: &str| -> Result<PhpValue, UserError> {
        from_php(&crate::adapters::call_method(&answer, method, &[])?).map_err(failed)
    };
    Ok(Err(UserWriteError {
        code: String::from_utf8_lossy(&to_php_string(&read("get_error_code")?)).into_owned(),
        message: String::from_utf8_lossy(&to_php_string(&read("get_error_message")?)).into_owned(),
        data: read("get_error_data")?,
    }))
}

impl UserWrites for PhpBound {
    fn insert_user(&self, userdata: &PhpValue) -> Result<UserWriteResult, UserError> {
        write_result(self.raw("insert_user", vec![php(userdata)?])?)
    }
    fn update_user(&self, userdata: &PhpValue) -> Result<UserWriteResult, UserError> {
        write_result(self.raw("update_user", vec![php(userdata)?])?)
    }
    fn create_user(
        &self,
        username: &PhpValue,
        password: &PhpValue,
        email: &PhpValue,
    ) -> Result<UserWriteResult, UserError> {
        write_result(self.raw(
            "create_user",
            vec![php(username)?, php(password)?, php(email)?],
        )?)
    }
    fn delete_user(&self, id: &PhpValue, reassign: &PhpValue) -> Result<bool, UserError> {
        self.yes("delete_user", vec![php(id)?, php(reassign)?])
    }
    fn editable_roles(&self) -> Result<HookValue, UserError> {
        self.raw("editable_roles", Vec::new())
    }
    fn username_exists(&self, username: &PhpValue) -> Result<HookValue, UserError> {
        self.raw("username_exists", vec![php(username)?])
    }
    fn email_exists(&self, email: &PhpValue) -> Result<HookValue, UserError> {
        self.raw("email_exists", vec![php(email)?])
    }
    fn validate_username(&self, username: &PhpValue) -> Result<HookValue, UserError> {
        self.raw("validate_username", vec![php(username)?])
    }
    fn register_new_user(
        &self,
        login: &PhpValue,
        email: &PhpValue,
    ) -> Result<HookValue, UserError> {
        self.raw("register_new_user", vec![php(login)?, php(email)?])
    }
    fn send_new_user_notifications(
        &self,
        user_id: &PhpValue,
        notify: &PhpValue,
    ) -> Result<(), UserError> {
        self.none(
            "send_new_user_notifications",
            vec![php(user_id)?, php(notify)?],
        )
    }
    fn send_confirmation_on_profile_email(
        &self,
        user_id: &PhpValue,
    ) -> Result<PhpValue, UserError> {
        self.call("send_confirmation_on_profile_email", vec![php(user_id)?])
    }
    fn new_user_email_admin_notice(&self) -> Result<(), UserError> {
        self.none("new_user_email_admin_notice", Vec::new())
    }
    fn register_persisted_preferences_meta(&self) -> Result<(), UserError> {
        self.none("register_persisted_preferences_meta", Vec::new())
    }
}

impl PasswordSetter for PhpBound {
    fn set_password(&self, password: &PhpValue, user_id: &PhpValue) -> Result<(), UserError> {
        self.none("set_password", vec![php(password)?, php(user_id)?])
    }
}

impl Passwords for PhpBound {
    fn hash(&self, password: &PhpValue) -> Result<PhpValue, UserError> {
        self.call("hash", vec![php(password)?])
    }
    fn generate(&self, length: i64, special: bool) -> Result<PhpValue, UserError> {
        self.call("generate", vec![Value::Int(length), Value::Bool(special)])
    }
    fn rand(&self) -> Result<PhpValue, UserError> {
        self.call("rand", Vec::new())
    }
    fn check(
        &self,
        password: &PhpValue,
        hash: &PhpValue,
        user_id: &PhpValue,
    ) -> Result<bool, UserError> {
        self.yes("check", vec![php(password)?, php(hash)?, php(user_id)?])
    }
    fn needs_rehash(&self, hash: &PhpValue, user_id: &PhpValue) -> Result<bool, UserError> {
        self.yes("needs_rehash", vec![php(hash)?, php(user_id)?])
    }
}

impl Mailer for PhpBound {
    fn mail(
        &self,
        to: &PhpValue,
        subject: &PhpValue,
        message: &PhpValue,
        headers: &PhpValue,
    ) -> Result<HookValue, UserError> {
        self.raw(
            "mail",
            vec![php(to)?, php(subject)?, php(message)?, php(headers)?],
        )
    }
}

impl Links for PhpBound {
    fn delete_link(&self, id: &PhpValue) -> Result<(), UserError> {
        self.none("delete_link", vec![php(id)?])
    }
}

impl UserPosts for PhpBound {
    fn post_types(&self) -> Result<Vec<UserPostTypeFacts>, UserError> {
        Ok(match self.call("post_types", Vec::new())? {
            PhpValue::Array(types) => types
                .into_iter()
                .map(|(_, facts)| UserPostTypeFacts {
                    name: to_php_string(&crate::adapters::field(&facts, "name")),
                    delete_with_user: crate::adapters::field(&facts, "delete_with_user"),
                    supports_author: !is_empty(&crate::adapters::field(&facts, "supports_author")),
                })
                .collect(),
            _ => Vec::new(),
        })
    }
    fn delete_post(&self, id: &PhpValue) -> Result<(), UserError> {
        self.none("delete_post", vec![php(id)?])
    }
}

impl Locales for PhpBound {
    fn switch_to_user_locale(&self, user_id: i64) -> Result<bool, UserError> {
        self.yes("switch_to_user_locale", vec![Value::Int(user_id)])
    }
    fn restore_previous_locale(&self) -> Result<(), UserError> {
        self.none("restore_previous_locale", Vec::new())
    }
    fn available_languages(&self) -> Result<PhpValue, UserError> {
        self.call("available_languages", Vec::new())
    }
}

impl Urls for PhpBound {
    fn home_url(&self) -> Result<PhpValue, UserError> {
        self.call("home_url", Vec::new())
    }
    fn self_admin_url(&self, path: &[u8]) -> Result<PhpValue, UserError> {
        self.call("self_admin_url", vec![string(path)])
    }
    fn login_url(&self) -> Result<PhpValue, UserError> {
        self.call("login_url", Vec::new())
    }
    fn nonce_url(&self, url: &PhpValue, action: &[u8]) -> Result<PhpValue, UserError> {
        self.call("nonce_url", vec![php(url)?, string(action)])
    }
    fn lostpassword_url(&self) -> Result<PhpValue, UserError> {
        self.call("lostpassword_url", Vec::new())
    }
    fn login_url_for(
        &self,
        redirect: &PhpValue,
        force_reauth: bool,
    ) -> Result<PhpValue, UserError> {
        self.call(
            "login_url_for",
            vec![php(redirect)?, Value::Bool(force_reauth)],
        )
    }
}

impl ErrorObjects for PhpBound {
    fn new_error(&self) -> Result<HookValue, UserError> {
        self.raw("new_error", Vec::new())
    }
    fn add(
        &self,
        error: &HookValue,
        code: &str,
        message: &PhpValue,
        data: &PhpValue,
    ) -> Result<(), UserError> {
        self.none(
            "add",
            vec![
                error.clone(),
                Value::Str(code.to_owned()),
                php(message)?,
                php(data)?,
            ],
        )
    }
    fn has_errors(&self, error: &HookValue) -> Result<bool, UserError> {
        self.yes("has_errors", vec![error.clone()])
    }
    fn is_error(&self, value: &HookValue) -> Result<bool, UserError> {
        self.yes("is_error", vec![value.clone()])
    }
    fn error_code(&self, error: &HookValue) -> Result<PhpValue, UserError> {
        self.call("error_code", vec![error.clone()])
    }
}

/// An `array( $isset, $value )` answer.
fn pair(answer: PhpValue) -> Option<PhpValue> {
    match answer {
        PhpValue::Array(items) => match items.as_slice() {
            [(_, isset), (_, value)] if !is_empty(isset) => Some(value.clone()),
            _ => None,
        },
        _ => None,
    }
}

impl RequestValues for PhpBound {
    fn post(&self, key: &str) -> Result<Option<PhpValue>, UserError> {
        Ok(pair(self.call("post", vec![Value::Str(key.to_owned())])?))
    }
    fn set_post(&self, key: &str, value: &PhpValue) -> Result<(), UserError> {
        self.none("set_post", vec![Value::Str(key.to_owned()), php(value)?])
    }
    fn cookie(&self, key: &str) -> Result<Option<PhpValue>, UserError> {
        Ok(pair(self.call("cookie", vec![Value::Str(key.to_owned())])?))
    }
    fn global(&self, name: &str) -> Result<HookValue, UserError> {
        self.raw("global", vec![Value::Str(name.to_owned())])
    }
    fn set_global(&self, name: &str, value: &HookValue) -> Result<(), UserError> {
        self.none(
            "set_global",
            vec![Value::Str(name.to_owned()), value.clone()],
        )
    }
    fn request(&self, key: &str) -> Result<Option<PhpValue>, UserError> {
        Ok(pair(
            self.call("request", vec![Value::Str(key.to_owned())])?,
        ))
    }
    fn server(&self, name: &str) -> Result<Option<PhpValue>, UserError> {
        Ok(pair(
            self.call("server", vec![Value::Str(name.to_owned())])?,
        ))
    }
    fn is_ssl(&self) -> Result<bool, UserError> {
        self.yes("is_ssl", Vec::new())
    }
    fn is_blog_admin(&self) -> Result<bool, UserError> {
        self.yes("is_blog_admin", Vec::new())
    }
    fn is_network_admin(&self) -> Result<bool, UserError> {
        self.yes("is_network_admin", Vec::new())
    }
}

impl AdminNotices for PhpBound {
    fn admin_notice(&self, message: &PhpValue, args: &PhpValue) -> Result<(), UserError> {
        self.none("admin_notice", vec![php(message)?, php(args)?])
    }
}

impl MetaRegistration for PhpBound {
    fn register_meta(
        &self,
        object_type: &str,
        key: &[u8],
        args: &PhpValue,
    ) -> Result<HookValue, UserError> {
        self.raw(
            "register_meta",
            vec![Value::Str(object_type.to_owned()), string(key), php(args)?],
        )
    }
}

impl AuthCookieRefresh for PhpBound {
    fn logged_in_cookie(&self) -> Result<PhpValue, UserError> {
        self.call("logged_in_cookie", Vec::new())
    }
    fn clear(&self) -> Result<(), UserError> {
        self.none("clear", Vec::new())
    }
    fn set(&self, user_id: i64, remember: bool, token: &PhpValue) -> Result<(), UserError> {
        self.none(
            "set",
            vec![Value::Int(user_id), Value::Bool(remember), php(token)?],
        )
    }
}

impl NewUserNotification for PhpBound {
    fn notify(&self, user_id: &PhpValue, notify: &PhpValue) -> Result<(), UserError> {
        self.none("notify", vec![php(user_id)?, php(notify)?])
    }
}

pub(crate) fn user_writes(object: PhpObject) -> Rc<dyn UserWrites> {
    Rc::new(PhpBound::new(object))
}

pub(crate) fn password_setter(object: PhpObject) -> Rc<dyn PasswordSetter> {
    Rc::new(PhpBound::new(object))
}

pub(crate) fn passwords(object: PhpObject) -> Rc<dyn Passwords> {
    Rc::new(PhpBound::new(object))
}

pub(crate) fn mailer(object: PhpObject) -> Rc<dyn Mailer> {
    Rc::new(PhpBound::new(object))
}

pub(crate) fn links(object: PhpObject) -> Rc<dyn Links> {
    Rc::new(PhpBound::new(object))
}

pub(crate) fn user_posts(object: PhpObject) -> Rc<dyn UserPosts> {
    Rc::new(PhpBound::new(object))
}

pub(crate) fn locales(object: PhpObject) -> Rc<dyn Locales> {
    Rc::new(PhpBound::new(object))
}

pub(crate) fn urls(object: PhpObject) -> Rc<dyn Urls> {
    Rc::new(PhpBound::new(object))
}

pub(crate) fn error_objects(object: PhpObject) -> Rc<dyn ErrorObjects> {
    Rc::new(PhpBound::new(object))
}

pub(crate) fn request_values(object: PhpObject) -> Rc<dyn RequestValues> {
    Rc::new(PhpBound::new(object))
}

pub(crate) fn admin_notices(object: PhpObject) -> Rc<dyn AdminNotices> {
    Rc::new(PhpBound::new(object))
}

pub(crate) fn meta_registration(object: PhpObject) -> Rc<dyn MetaRegistration> {
    Rc::new(PhpBound::new(object))
}

pub(crate) fn auth_cookie_refresh(object: PhpObject) -> Rc<dyn AuthCookieRefresh> {
    Rc::new(PhpBound::new(object))
}

pub(crate) fn new_user_notification(object: PhpObject) -> Rc<dyn NewUserNotification> {
    Rc::new(PhpBound::new(object))
}

// ----- The keys, the nonces and the referer checks (pluggable.php), and the ports they reach unported code through.

/// `wp_salt()`.
#[php_port(name = "SpeedySpec\\WpUsers\\SaltSource")]
pub trait SaltSourceTwin {
    fn wp_salt(&self, scheme: Value) -> Result<Value, PortError>;
}

/// `wp_hash()`.
#[php_port(name = "SpeedySpec\\WpUsers\\KeyedHasher")]
pub trait KeyedHasherTwin {
    fn wp_hash(&self, data: Value, scheme: Value, algo: Value) -> Result<Value, PortError>;
}

/// `wp_nonce_tick()`.
#[php_port(name = "SpeedySpec\\WpUsers\\NonceTick")]
pub trait NonceTickTwin {
    fn wp_nonce_tick(&self, action: Value) -> Result<Value, PortError>;
}

/// `wp_create_nonce()`.
#[php_port(name = "SpeedySpec\\WpUsers\\NonceCreator")]
pub trait NonceCreatorTwin {
    fn wp_create_nonce(&self, action: Value) -> Result<Value, PortError>;
}

/// `wp_verify_nonce()`.
#[php_port(name = "SpeedySpec\\WpUsers\\NonceVerifier")]
pub trait NonceVerifierTwin {
    fn wp_verify_nonce(&self, nonce: Value, action: Value) -> Result<Value, PortError>;
}

/// `check_admin_referer()`.
#[php_port(name = "SpeedySpec\\WpUsers\\AdminRefererCheck")]
pub trait AdminRefererCheckTwin {
    fn check_admin_referer(&self, action: Value, query_arg: Value) -> Result<Value, PortError>;
}

/// `check_ajax_referer()`.
#[php_port(name = "SpeedySpec\\WpUsers\\AjaxRefererCheck")]
pub trait AjaxRefererCheckTwin {
    fn check_ajax_referer(
        &self,
        action: Value,
        query_arg: Value,
        stop: Value,
    ) -> Result<Value, PortError>;
}

/// `wp_get_session_token()`.
#[php_port(name = "SpeedySpec\\WpUsers\\SessionTokenSource")]
pub trait SessionTokenSourceTwin {
    fn token(&self) -> Result<Value, PortError>;
}

/// PHP's `hash_hmac_algos()` and `hash_hmac()`.
#[php_port(name = "SpeedySpec\\WpUsers\\HashHmac")]
pub trait HashHmacTwin {
    fn algos(&self) -> Result<Value, PortError>;
    fn hmac(&self, algo: Value, data: Value, key: Value) -> Result<Value, PortError>;
}

/// `admin_url()` and `wp_get_referer()`.
#[php_port(name = "SpeedySpec\\WpUsers\\Redirects")]
pub trait RedirectsTwin {
    fn admin_url(&self) -> Result<Value, PortError>;
    fn referer(&self) -> Result<Value, PortError>;
    /// `wp_redirect( $location ); exit;`: truthy once it stopped the request.
    fn redirect(&self, location: Value) -> Result<Value, PortError>;
    fn set_url_scheme(&self, url: Value, scheme: Value) -> Result<Value, PortError>;
    fn nocache_headers(&self) -> Result<Value, PortError>;
    fn force_ssl_admin(&self) -> Result<Value, PortError>;
}

/// `wp_nonce_ays()`, `wp_die()`, `die` and `wp_doing_ajax()`.
/// The contract's `Die`, bound at its key (`SpeedySpec\WpUsers\Die`). PHP reserves `die` as a class and method
/// name, so the interface a PHP object implements is `SpeedySpec\WpUsers\Stops`, and its `die()` is `stop()`.
#[php_port(name = "SpeedySpec\\WpUsers\\Stops")]
pub trait DieTwin {
    fn nonce_ays(&self, action: Value) -> Result<Value, PortError>;
    fn wp_die(&self, message: Value, status: Value) -> Result<Value, PortError>;
    fn stop(&self, status: Value) -> Result<Value, PortError>;
    fn doing_ajax(&self) -> Result<Value, PortError>;
}

impl SaltSource for PhpBound {
    fn wp_salt(&self, scheme: &HookValue) -> Result<HookValue, UserError> {
        self.raw("wp_salt", vec![scheme.clone()])
    }
}

impl KeyedHasher for PhpBound {
    fn wp_hash(
        &self,
        data: &HookValue,
        scheme: &HookValue,
        algo: &HookValue,
    ) -> Result<HookValue, UserError> {
        self.raw("wp_hash", vec![data.clone(), scheme.clone(), algo.clone()])
    }
}

impl NonceTick for PhpBound {
    fn wp_nonce_tick(&self, action: &HookValue) -> Result<HookValue, UserError> {
        self.raw("wp_nonce_tick", vec![action.clone()])
    }
}

impl NonceCreator for PhpBound {
    fn wp_create_nonce(&self, action: &HookValue) -> Result<HookValue, UserError> {
        self.raw("wp_create_nonce", vec![action.clone()])
    }
}

impl NonceVerifier for PhpBound {
    fn wp_verify_nonce(
        &self,
        nonce: &HookValue,
        action: &HookValue,
    ) -> Result<HookValue, UserError> {
        self.raw("wp_verify_nonce", vec![nonce.clone(), action.clone()])
    }
}

impl AdminRefererCheck for PhpBound {
    fn check_admin_referer(
        &self,
        action: &HookValue,
        query_arg: &HookValue,
    ) -> Result<HookValue, UserError> {
        self.raw(
            "check_admin_referer",
            vec![action.clone(), query_arg.clone()],
        )
    }
}

impl AjaxRefererCheck for PhpBound {
    fn check_ajax_referer(
        &self,
        action: &HookValue,
        query_arg: &HookValue,
        stop: &HookValue,
    ) -> Result<HookValue, UserError> {
        self.raw(
            "check_ajax_referer",
            vec![action.clone(), query_arg.clone(), stop.clone()],
        )
    }
}

impl SessionTokenSource for PhpBound {
    fn token(&self) -> Result<PhpValue, UserError> {
        self.call("token", Vec::new())
    }
}

impl HashHmac for PhpBound {
    fn algos(&self) -> Result<Vec<Vec<u8>>, UserError> {
        Ok(match self.call("algos", Vec::new())? {
            PhpValue::Array(items) => items.iter().map(|(_, v)| to_php_string(v)).collect(),
            _ => Vec::new(),
        })
    }

    fn hmac(&self, algo: &[u8], data: &PhpValue, key: &PhpValue) -> Result<PhpValue, UserError> {
        self.call("hmac", vec![string(algo), php(data)?, php(key)?])
    }
}

impl Redirects for PhpBound {
    fn admin_url(&self) -> Result<PhpValue, UserError> {
        self.call("admin_url", Vec::new())
    }

    fn referer(&self) -> Result<PhpValue, UserError> {
        self.call("referer", Vec::new())
    }

    fn redirect(
        &self,
        location: &PhpValue,
    ) -> Result<Option<speedyspec_wp_users_contracts::Stop>, UserError> {
        Ok(self
            .yes("redirect", vec![php(location)?])?
            .then_some(speedyspec_wp_users_contracts::Stop))
    }

    fn set_url_scheme(&self, url: &PhpValue, scheme: &PhpValue) -> Result<PhpValue, UserError> {
        self.call("set_url_scheme", vec![php(url)?, php(scheme)?])
    }

    fn nocache_headers(&self) -> Result<(), UserError> {
        self.none("nocache_headers", Vec::new())
    }

    fn force_ssl_admin(&self) -> Result<bool, UserError> {
        self.yes("force_ssl_admin", Vec::new())
    }
}

impl Die for PhpBound {
    fn nonce_ays(&self, action: &HookValue) -> Result<(), UserError> {
        self.none("nonce_ays", vec![action.clone()])
    }

    fn wp_die(&self, message: &PhpValue, status: i64) -> Result<(), UserError> {
        self.none("wp_die", vec![php(message)?, Value::Int(status)])
    }

    fn die(&self, status: &PhpValue) -> Result<(), UserError> {
        self.none("stop", vec![php(status)?])
    }

    fn doing_ajax(&self) -> Result<bool, UserError> {
        self.yes("doing_ajax", Vec::new())
    }
}

pub(crate) fn salt_source(object: PhpObject) -> Rc<dyn SaltSource> {
    Rc::new(PhpBound::new(object))
}

pub(crate) fn keyed_hasher(object: PhpObject) -> Rc<dyn KeyedHasher> {
    Rc::new(PhpBound::new(object))
}

pub(crate) fn nonce_tick(object: PhpObject) -> Rc<dyn NonceTick> {
    Rc::new(PhpBound::new(object))
}

pub(crate) fn nonce_creator(object: PhpObject) -> Rc<dyn NonceCreator> {
    Rc::new(PhpBound::new(object))
}

pub(crate) fn nonce_verifier(object: PhpObject) -> Rc<dyn NonceVerifier> {
    Rc::new(PhpBound::new(object))
}

pub(crate) fn admin_referer_check(object: PhpObject) -> Rc<dyn AdminRefererCheck> {
    Rc::new(PhpBound::new(object))
}

pub(crate) fn ajax_referer_check(object: PhpObject) -> Rc<dyn AjaxRefererCheck> {
    Rc::new(PhpBound::new(object))
}

pub(crate) fn session_token_source(object: PhpObject) -> Rc<dyn SessionTokenSource> {
    Rc::new(PhpBound::new(object))
}

pub(crate) fn hash_hmac(object: PhpObject) -> Rc<dyn HashHmac> {
    Rc::new(PhpBound::new(object))
}

pub(crate) fn redirects(object: PhpObject) -> Rc<dyn Redirects> {
    Rc::new(PhpBound::new(object))
}

pub(crate) fn die(object: PhpObject) -> Rc<dyn Die> {
    Rc::new(PhpBound::new(object))
}

// ----- Sessions and sign-in (pluggable.php, user.php and the session token classes).

/// `wp_authenticate()`.
#[php_port(name = "SpeedySpec\\WpUsers\\Authenticator")]
pub trait AuthenticatorTwin {
    fn authenticate(&self, username: Value, password: Value) -> Result<Value, PortError>;
}

/// `wp_logout()`.
#[php_port(name = "SpeedySpec\\WpUsers\\Logout")]
pub trait LogoutTwin {
    fn logout(&self) -> Result<Value, PortError>;
}

/// `wp_validate_auth_cookie()`.
#[php_port(name = "SpeedySpec\\WpUsers\\AuthCookieValidator")]
pub trait AuthCookieValidatorTwin {
    fn validate(&self, cookie: Value, scheme: Value) -> Result<Value, PortError>;
}

/// `wp_generate_auth_cookie()`.
#[php_port(name = "SpeedySpec\\WpUsers\\AuthCookieGenerator")]
pub trait AuthCookieGeneratorTwin {
    fn generate(
        &self,
        user_id: Value,
        expiration: Value,
        scheme: Value,
        token: Value,
    ) -> Result<Value, PortError>;
}

/// `wp_parse_auth_cookie()`.
#[php_port(name = "SpeedySpec\\WpUsers\\AuthCookieParser")]
pub trait AuthCookieParserTwin {
    fn parse(&self, cookie: Value, scheme: Value) -> Result<Value, PortError>;
}

/// `wp_set_auth_cookie()`.
#[php_port(name = "SpeedySpec\\WpUsers\\AuthCookieSetter")]
pub trait AuthCookieSetterTwin {
    fn set(
        &self,
        user_id: Value,
        remember: Value,
        secure: Value,
        token: Value,
    ) -> Result<Value, PortError>;
}

/// `wp_clear_auth_cookie()`.
#[php_port(name = "SpeedySpec\\WpUsers\\AuthCookieClearer")]
pub trait AuthCookieClearerTwin {
    fn clear(&self) -> Result<Value, PortError>;
}

/// `auth_redirect()`.
#[php_port(name = "SpeedySpec\\WpUsers\\AuthRedirect")]
pub trait AuthRedirectTwin {
    fn auth_redirect(&self) -> Result<Value, PortError>;
}

/// PHP's `setcookie()` with its seven arguments.
#[php_port(name = "SpeedySpec\\WpUsers\\ResponseCookies")]
pub trait ResponseCookiesTwin {
    #[allow(clippy::too_many_arguments)]
    fn set(
        &self,
        name: Value,
        value: Value,
        expires: Value,
        path: Value,
        domain: Value,
        secure: Value,
        httponly: Value,
    ) -> Result<Value, PortError>;
}

/// Whether a user still has the application password a session was made for.
#[php_port(name = "SpeedySpec\\WpUsers\\ApplicationPasswordLookup")]
pub trait ApplicationPasswordLookupTwin {
    fn exists(&self, user: Value, uuid: Value) -> Result<Value, PortError>;
}

/// The session store `WP_Session_Tokens`' storage methods reach: each method takes the user's id first.
#[php_port(name = "SpeedySpec\\WpUsers\\SessionManager")]
pub trait SessionManagerTwin {
    fn get_sessions(&self, user: Value) -> Result<Value, PortError>;
    /// The session, or `null` when there is none.
    fn get_session(&self, user: Value, verifier: Value) -> Result<Value, PortError>;
    fn update_session(
        &self,
        user: Value,
        verifier: Value,
        session: Value,
    ) -> Result<Value, PortError>;
    fn destroy_other_sessions(&self, user: Value, verifier: Value) -> Result<Value, PortError>;
    fn destroy_all_sessions(&self, user: Value) -> Result<Value, PortError>;
    fn drop_sessions(&self) -> Result<Value, PortError>;
}

impl Authenticator for PhpBound {
    fn authenticate(
        &self,
        username: &HookValue,
        password: &HookValue,
    ) -> Result<HookValue, UserError> {
        self.raw("authenticate", vec![username.clone(), password.clone()])
    }
}

impl Logout for PhpBound {
    fn logout(&self) -> Result<(), UserError> {
        self.none("logout", Vec::new())
    }
}

impl AuthCookieValidator for PhpBound {
    fn validate(&self, cookie: &HookValue, scheme: &HookValue) -> Result<PhpValue, UserError> {
        self.call("validate", vec![cookie.clone(), scheme.clone()])
    }
}

impl AuthCookieGenerator for PhpBound {
    fn generate(
        &self,
        user_id: &HookValue,
        expiration: &HookValue,
        scheme: &HookValue,
        token: &HookValue,
    ) -> Result<PhpValue, UserError> {
        self.call(
            "generate",
            vec![
                user_id.clone(),
                expiration.clone(),
                scheme.clone(),
                token.clone(),
            ],
        )
    }
}

impl AuthCookieParser for PhpBound {
    fn parse(&self, cookie: &HookValue, scheme: &HookValue) -> Result<PhpValue, UserError> {
        self.call("parse", vec![cookie.clone(), scheme.clone()])
    }
}

impl AuthCookieSetter for PhpBound {
    fn set(
        &self,
        user_id: &HookValue,
        remember: &HookValue,
        secure: &HookValue,
        token: &HookValue,
    ) -> Result<(), UserError> {
        self.none(
            "set",
            vec![
                user_id.clone(),
                remember.clone(),
                secure.clone(),
                token.clone(),
            ],
        )
    }
}

impl AuthCookieClearer for PhpBound {
    fn clear(&self) -> Result<(), UserError> {
        self.none("clear", Vec::new())
    }
}

impl AuthRedirect for PhpBound {
    fn auth_redirect(&self) -> Result<(), UserError> {
        self.none("auth_redirect", Vec::new())
    }
}

impl ResponseCookies for PhpBound {
    fn set(&self, cookie: &SetCookie) -> Result<(), UserError> {
        self.none(
            "set",
            vec![
                string(&cookie.name),
                string(&cookie.value),
                Value::Int(cookie.expires),
                string(&cookie.path),
                string(&cookie.domain),
                Value::Bool(cookie.secure),
                Value::Bool(cookie.httponly),
            ],
        )
    }
}

impl ApplicationPasswordLookup for PhpBound {
    fn exists(&self, user: UserId, uuid: &str) -> Result<bool, UserError> {
        self.yes(
            "exists",
            vec![Value::Int(user.0), Value::Str(uuid.to_owned())],
        )
    }
}

impl SessionManager for PhpBound {
    fn get_sessions(&self, user: UserId) -> Result<PhpValue, UserError> {
        self.call("get_sessions", vec![Value::Int(user.0)])
    }

    fn get_session(&self, user: UserId, verifier: &str) -> Result<Option<PhpValue>, UserError> {
        Ok(
            match self.call(
                "get_session",
                vec![Value::Int(user.0), Value::Str(verifier.to_owned())],
            )? {
                PhpValue::Null => None,
                other => Some(other),
            },
        )
    }

    fn update_session(
        &self,
        user: UserId,
        verifier: &str,
        session: Option<PhpValue>,
    ) -> Result<(), UserError> {
        let session = match session {
            Some(session) => php(&session)?,
            None => Value::Null,
        };
        self.none(
            "update_session",
            vec![Value::Int(user.0), Value::Str(verifier.to_owned()), session],
        )
    }

    fn destroy_other_sessions(&self, user: UserId, verifier: &str) -> Result<(), UserError> {
        self.none(
            "destroy_other_sessions",
            vec![Value::Int(user.0), Value::Str(verifier.to_owned())],
        )
    }

    fn destroy_all_sessions(&self, user: UserId) -> Result<(), UserError> {
        self.none("destroy_all_sessions", vec![Value::Int(user.0)])
    }

    fn drop_sessions(&self) -> Result<(), UserError> {
        self.none("drop_sessions", Vec::new())
    }
}

pub(crate) fn authenticator(object: PhpObject) -> Rc<dyn Authenticator> {
    Rc::new(PhpBound::new(object))
}

pub(crate) fn logout(object: PhpObject) -> Rc<dyn Logout> {
    Rc::new(PhpBound::new(object))
}

pub(crate) fn auth_cookie_validator(object: PhpObject) -> Rc<dyn AuthCookieValidator> {
    Rc::new(PhpBound::new(object))
}

pub(crate) fn auth_cookie_generator(object: PhpObject) -> Rc<dyn AuthCookieGenerator> {
    Rc::new(PhpBound::new(object))
}

pub(crate) fn auth_cookie_parser(object: PhpObject) -> Rc<dyn AuthCookieParser> {
    Rc::new(PhpBound::new(object))
}

pub(crate) fn auth_cookie_setter(object: PhpObject) -> Rc<dyn AuthCookieSetter> {
    Rc::new(PhpBound::new(object))
}

pub(crate) fn auth_cookie_clearer(object: PhpObject) -> Rc<dyn AuthCookieClearer> {
    Rc::new(PhpBound::new(object))
}

pub(crate) fn auth_redirect(object: PhpObject) -> Rc<dyn AuthRedirect> {
    Rc::new(PhpBound::new(object))
}

pub(crate) fn response_cookies(object: PhpObject) -> Rc<dyn ResponseCookies> {
    Rc::new(PhpBound::new(object))
}

pub(crate) fn application_password_lookup(object: PhpObject) -> Rc<dyn ApplicationPasswordLookup> {
    Rc::new(PhpBound::new(object))
}

pub(crate) fn session_manager(object: PhpObject) -> Rc<dyn SessionManager> {
    Rc::new(PhpBound::new(object))
}

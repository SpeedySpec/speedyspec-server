//! The run side's reach into the contracts it reuses (Ports and Adapters): posts-contracts' `PostTypes`,
//! `PostStatuses`, `Clock` and `PostQuery`, i18n-contracts' `LocaleStrings` and the object cache's `ObjectCache`,
//! with their errors as [`QueryError`]s, and `get_post_types( $args )` and `get_post_stati( $args )` over the
//! registries as WordPress filters them.
//!
//! A [`PostError`]'s database failure is [`QueryError::Database`]; its hook and cache failures, and every
//! [`PortError`] (a PHP callback that threw behind `__()`), are [`QueryError::Hook`] with their text.

use std::rc::Rc;

use speedyspec_php_serialize::semantics::to_array_key;
use speedyspec_php_serialize::{PhpKey, PhpValue, from_hook_value};
use speedyspec_wp_i18n_contracts::PortError;
use speedyspec_wp_object_cache_contracts::ObjectCacheError;
use speedyspec_wp_posts_contracts::PostError;
use speedyspec_wp_query_contracts::{Globals, Links, QueryError, Random, Responses, RewriteRules};

use super::QueryRunnerApi;
use crate::php::array::{Listed, wp_filter_object_list};

/// The ports phase 4's surface adds beside the run side's (Parameter Object): the PHP globals the loop and query.php
/// write, the link templates and `wp_redirect()`, `$wp_rewrite`, the response headers and the random numbers.
///
/// The run side's own ports are the runner's ([`QueryRunnerApi::ports`]), which the surface reaches through the
/// runner it is given, so they are not held twice.
#[derive(Clone)]
pub struct SurfacePorts {
    /// `$GLOBALS`: `$post`, `$id`, `$authordata`, the other postdata globals, `$comment`, `$wp_query` and
    /// `$wp_the_query`.
    pub globals: Rc<dyn Globals>,
    /// `get_permalink()`, `user_trailingslashit()`, `trailingslashit()` and `wp_redirect()`.
    pub links: Rc<dyn Links>,
    /// `$wp_rewrite`'s methods and `flush_rewrite_rules()`.
    pub rewrite: Rc<dyn RewriteRules>,
    /// `nocache_headers()`, `headers_sent()` and `header()`.
    pub responses: Rc<dyn Responses>,
    /// `wp_rand()` and `shuffle()`.
    pub random: Rc<dyn Random>,
}

/// A posts-contracts failure as the query contracts report it.
pub(crate) fn post_error(e: PostError) -> QueryError {
    match e {
        PostError::Db(message) => QueryError::Database(message),
        PostError::Hook(e) => QueryError::Hook(e.message),
        PostError::Cache(e) => QueryError::Hook(e.to_string()),
    }
}

/// An i18n-contracts adapter's failure as the query contracts report it.
pub(crate) fn port_error(e: PortError) -> QueryError {
    QueryError::Hook(e.to_string())
}

/// The object cache's failure as the query contracts report it: PHP's `TypeError` for a key or group PHP cannot
/// use, and the same for one the Rust side cannot hold.
pub(crate) fn cache_error(e: ObjectCacheError) -> QueryError {
    QueryError::Type(e.to_string())
}

/// A registry key as PHP holds it: an all-digit name is an int key.
fn registry_key(name: &str) -> PhpKey {
    to_array_key(&PhpValue::Str(name.as_bytes().to_vec()))
        .unwrap_or_else(|| PhpKey::Str(name.as_bytes().to_vec()))
}

impl QueryRunnerApi {
    /// `get_post_types( $args )` (post.php L1676, `names` output): each registered post type whose properties
    /// match `args` (`wp_filter_object_list()`'s `and`), as its `name`, keyed by its registry key, in registration
    /// order.
    pub(crate) fn get_post_types(
        &self,
        args: &[(PhpKey, PhpValue)],
    ) -> Result<Vec<(PhpKey, PhpValue)>, QueryError> {
        let types = self.ports.post_types.post_types();
        let listed: Vec<Listed<'_>> = types
            .iter()
            .map(|t| Listed {
                key: registry_key(t.name().as_str()),
                properties: t.properties(),
            })
            .collect();
        wp_filter_object_list(&*self.ports.parser.strings, &listed, args)
    }

    /// `get_post_stati( $args )` (post.php L1567, `names` output): as [`get_post_types`](Self::get_post_types),
    /// over the registered post statuses.
    pub(crate) fn get_post_stati(
        &self,
        args: &[(PhpKey, PhpValue)],
    ) -> Result<Vec<(PhpKey, PhpValue)>, QueryError> {
        let statuses = self.ports.post_statuses.statuses();
        let listed: Vec<Listed<'_>> = statuses
            .iter()
            .map(|s| Listed {
                key: registry_key(s.name().as_str()),
                properties: s.properties(),
            })
            .collect();
        wp_filter_object_list(&*self.ports.parser.strings, &listed, args)
    }

    /// `__( $text )`: the translation as the `gettext` filters left it.
    pub(crate) fn translate(&self, text: &str) -> Result<PhpValue, QueryError> {
        let translated = self.ports.l10n.translate(text).map_err(port_error)?;
        from_hook_value(&translated).map_err(|_| {
            QueryError::Hook("the gettext filter answered a value that is not PHP's".into())
        })
    }

    /// `current_time( 'mysql' )` (L3531), its option filters included.
    pub(crate) fn current_time_mysql(&self) -> Result<Vec<u8>, QueryError> {
        self.ports
            .clock
            .now_local()
            .map(String::into_bytes)
            .map_err(post_error)
    }
}

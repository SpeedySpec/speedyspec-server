//! The outbound ports the read use cases call for code that is not ported yet (Adapter): users, taxonomy, the clock
//! `wp_cache_set_last_changed()` reads, and the `$_wp_suspend_cache_invalidation` global. Phase 4's PHP adapters
//! call WordPress's own functions; the Rust adapters come with the users and taxonomy ports.

use speedyspec_php_serialize::PhpValue;
use speedyspec_wp_posts_contracts::{PostError, PostId};

/// The users functions the post reads call (user.php, capabilities.php, pluggable.php). Each method stands for the
/// WordPress function it is named after, its own hooks included; a callback's failure is [`PostError::Hook`].
pub trait Users {
    /// `is_user_logged_in()` (pluggable).
    fn is_user_logged_in(&self) -> Result<bool, PostError>;
    /// `get_current_user_id()`: 0 when nobody is logged in. `Err` carries a `determine_current_user` callback's
    /// failure.
    fn get_current_user_id(&self) -> Result<u64, PostError>;
    /// `current_user_can( $capability )`, with the capability as PHP holds it (a post type's `cap` property may hold
    /// anything a plugin put there).
    fn current_user_can(&self, capability: &PhpValue) -> Result<bool, PostError>;
}

/// The taxonomy functions the post caches call (taxonomy.php, class-wp-post.php). Each method stands for the
/// WordPress code its doc names, its own hooks and cache writes included.
pub trait Taxonomy {
    /// `update_object_term_cache( $object_ids, $object_type )`: `object_types` are the values of the array
    /// `_prime_post_caches()` builds with `array_unique( array_map( 'get_post_type', $ids ) )`, so `false` for an id
    /// with no post.
    fn update_object_term_cache(
        &self,
        ids: &[PostId],
        object_types: &[PhpValue],
    ) -> Result<(), PostError>;
    /// `clean_object_term_cache( $object_ids, $object_type )`.
    fn clean_object_term_cache(&self, ids: &[PostId], object_type: &str) -> Result<(), PostError>;
    /// `WP_Post::__get()`'s `post_category` and `tags_input` branch for `post` (a `WP_Post`): when
    /// `is_object_in_taxonomy( $post->post_type, $taxonomy )`, `wp_list_pluck( get_the_terms( $post, $taxonomy ),
    /// $field )`; an empty list or a `WP_Error` gives `array()`. `post_category` is `( 'category', 'term_id' )` and
    /// `tags_input` `( 'post_tag', 'name' )`.
    fn post_term_fields(
        &self,
        post: &PhpValue,
        taxonomy: &str,
        field: &str,
    ) -> Result<PhpValue, PostError>;
}

/// PHP's `microtime()` with no argument: `"0.12345600 1700000000"`, the value `wp_cache_set_last_changed()` stores.
pub trait Microtime {
    /// The current time as `microtime()` prints it.
    fn microtime(&self) -> String;
}

/// `$_wp_suspend_cache_invalidation`, which `wp_suspend_cache_invalidation()` sets.
pub trait CacheInvalidation {
    /// `! empty( $_wp_suspend_cache_invalidation )`.
    fn suspended(&self) -> bool;
}

/// `wp_get_ext_types()` and `wp_get_mime_types()` (functions.php), each with its own filter, for
/// `get_post_mime_types()`.
pub trait MimeLists {
    /// `wp_get_ext_types()`: the extensions of each file type group.
    fn ext_types(&self) -> Result<PhpValue, PostError>;
    /// `wp_get_mime_types()`: each extension pattern's MIME type.
    fn mime_types(&self) -> Result<PhpValue, PostError>;
}

/// [`MimeLists`] with no lists (Null Object): `get_post_mime_types()` keeps only the image, audio and video groups.
#[derive(Debug, Clone, Copy, Default)]
pub struct NoMimeLists;

impl MimeLists for NoMimeLists {
    fn ext_types(&self) -> Result<PhpValue, PostError> {
        Ok(PhpValue::Array(Vec::new()))
    }

    fn mime_types(&self) -> Result<PhpValue, PostError> {
        Ok(PhpValue::Array(Vec::new()))
    }
}

/// What `get_posts_by_author_sql()` reads beside the post types and the users functions: the deprecated
/// `pub_priv_sql_capability` filter (with `_deprecated_hook()`) and `$wpdb->prepare()`.
pub trait AuthorSqlSupport {
    /// `apply_filters_deprecated( 'pub_priv_sql_capability', array( '' ), '3.2.0' )`.
    fn deprecated_capability(&self) -> Result<PhpValue, PostError>;
    /// `$wpdb->prepare( ' AND post_author = %d', $post_author )`.
    fn prepare_author(&self, author: &PhpValue) -> Result<Vec<u8>, PostError>;
}

/// [`AuthorSqlSupport`] with no listener and `%d` as `wpdb` prints an integer (Null Object, for tests).
#[derive(Debug, Clone, Copy, Default)]
pub struct PlainAuthorSql;

impl AuthorSqlSupport for PlainAuthorSql {
    fn deprecated_capability(&self) -> Result<PhpValue, PostError> {
        Ok(PhpValue::Str(Vec::new()))
    }

    fn prepare_author(&self, author: &PhpValue) -> Result<Vec<u8>, PostError> {
        let id = speedyspec_php_serialize::semantics::to_php_int(author);
        Ok(format!(" AND post_author = {id}").into_bytes())
    }
}

/// What `wp_mime_type_icon()` reads from the filesystem and from `wp_match_mime_types()`: the default icon directory
/// (`ABSPATH . WPINC . '/images/media'`), a directory's entries in `readdir()` order, `is_dir()`, and the matcher.
pub trait MediaIcons {
    /// `ABSPATH . WPINC . '/images/media'`.
    fn default_dir(&self) -> Vec<u8>;
    /// The entries `opendir()`/`readdir()` give for `dir`, `.` and `..` included or not; `None` when it cannot be
    /// opened.
    fn list(&self, dir: &[u8]) -> Option<Vec<Vec<u8>>>;
    /// `is_dir( $path )`.
    fn is_dir(&self, path: &[u8]) -> bool;
    /// `wp_match_mime_types( $wildcard_mime_types, $real_mime_types )` (post.php), as PHP holds the answer.
    fn match_mime_types(&self, wildcard: &PhpValue, real: &PhpValue)
    -> Result<PhpValue, PostError>;
}

/// [`MediaIcons`] with no icon directory and no matches (Null Object).
#[derive(Debug, Clone, Copy, Default)]
pub struct NoMediaIcons;

impl MediaIcons for NoMediaIcons {
    fn default_dir(&self) -> Vec<u8> {
        Vec::new()
    }

    fn list(&self, _dir: &[u8]) -> Option<Vec<Vec<u8>>> {
        None
    }

    fn is_dir(&self, _path: &[u8]) -> bool {
        false
    }

    fn match_mime_types(
        &self,
        _wildcard: &PhpValue,
        _real: &PhpValue,
    ) -> Result<PhpValue, PostError> {
        Ok(PhpValue::Array(Vec::new()))
    }
}

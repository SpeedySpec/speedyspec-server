//! The post write use cases' outbound ports over PHP (Adapter), and the container ports PHP may rebind.
//!
//! Each adapter calls the WordPress function its port names, that function's own hooks, cache writes and statements
//! included, until the seam behind it is ported. A PHP exception comes back as [`PostError::Hook`] with the exception
//! as its payload (a cron one as the cron contracts' error with the same payload), so the use case stops there and
//! the native function rethrows the very object. A port whose contract cannot fail ([`PhpSlugTruncation`],
//! [`PhpSlugSettings`], [`PhpRuntime::defined`], [`PhpClock::now_gmt`]) parks the exception instead
//! ([`park`]), and the native function rethrows what was parked.
//!
//! The ports to unported seams (users, taxonomy, comments, rewrite, uploads, revisions, `WP_Query`, the theme, the
//! column charsets) and the cron functions are container ports ([`Resolved`]): the adapter here (or, for cron, the Rust
//! adapter the runtime passes in) is the default binding, and a PHP object implementing the port's twin
//! (`SpeedySpec\WpPosts\<Port>`, see [`crate::port_twins`]) bound at the same key replaces it for the request. A binding
//! that fails is an error, and nothing falls back.
//!
//! Patterns: Adapter (each port over PHP), Proxy ([`Resolved`], which resolves the binding on every call), Strategy
//! (the binding PHP chooses).

use std::rc::{Rc, Weak};

use speedyspec_wp_db_contracts::{QueryOutcome, WpDbError, WpValue, Wpdb};

use speedyspec_container::Container;
use speedyspec_php_ext::{Key, Value};
use speedyspec_php_serialize::semantics::to_php_string;
use speedyspec_php_serialize::{OpaquePhpValue, PhpKey, PhpValue};
use speedyspec_wp_cron_contracts::{CronError, CronResult};
use speedyspec_wp_hooks_contracts::HookValue;
use speedyspec_wp_meta_contracts::{MetaRepositories, MetaRepository, MetaType};
use speedyspec_wp_posts::{
    PostEntry, PostObjects, Runtime, Scheduling, SlugContext, SlugSettings, WriteFormatting,
};
use speedyspec_wp_posts_contracts as c;
use speedyspec_wp_posts_contracts::{
    Charset, Clock, Comments, Post, PostError, PostId, PostObject, PostQuery, PostTypeName,
    Rewrite, SlugTruncation, Theme, Uploads,
};

use crate::adapters::{ask, exists, is_parked, park, truthy};
use crate::codec::{
    Thrown, from_php, helper, hook_in, is_object, object_vars, php, post_object, string,
};
use crate::ports::{PhpTaxonomy, PhpUsers, call, from_answer, into_php, thrown_error};

/// The container key of the users port (`SpeedySpec\WpPosts\Users`).
pub const USERS: &str = "SpeedySpec\\WpPosts\\Users";
/// The container key of the taxonomy port (`SpeedySpec\WpPosts\Taxonomy`), which the reads and the writes share.
pub const TAXONOMY: &str = "SpeedySpec\\WpPosts\\Taxonomy";
/// The container key of the comments port (`SpeedySpec\WpPosts\Comments`).
pub const COMMENTS: &str = "SpeedySpec\\WpPosts\\Comments";
/// The container key of the rewrite port (`SpeedySpec\WpPosts\Rewrite`).
pub const REWRITE: &str = "SpeedySpec\\WpPosts\\Rewrite";
/// The container key of the uploads port (`SpeedySpec\WpPosts\Uploads`).
pub const UPLOADS: &str = "SpeedySpec\\WpPosts\\Uploads";
/// The container key of the admin menu port (`SpeedySpec\WpPosts\AdminMenu`).
pub const ADMIN_MENU: &str = "SpeedySpec\\WpPosts\\AdminMenu";
/// The container key of the post comment statuses repository (`SpeedySpec\WpPosts\PostCommentStatuses`).
pub const COMMENT_STATUSES: &str = "SpeedySpec\\WpPosts\\PostCommentStatuses";
/// The container key of the site URLs port (`SpeedySpec\WpPosts\SiteUrls`).
pub const SITE_URLS: &str = "SpeedySpec\\WpPosts\\SiteUrls";
/// The container key of the `WP_Query` port (`SpeedySpec\WpPosts\PostQuery`).
pub const POST_QUERY: &str = "SpeedySpec\\WpPosts\\PostQuery";
/// The container key of the theme port (`SpeedySpec\WpPosts\Theme`).
pub const THEME: &str = "SpeedySpec\\WpPosts\\Theme";
/// The container key of the column charset port (`SpeedySpec\WpPosts\Charset`).
pub const CHARSET: &str = "SpeedySpec\\WpPosts\\Charset";
/// The container key of the revisions port (`SpeedySpec\WpPosts\Revisions`).
pub const REVISIONS: &str = "SpeedySpec\\WpPosts\\Revisions";
/// The container key the meta area binds its tables at (`SpeedySpec\WpMeta\MetaRepositories`), which
/// `wp_delete_post()` reads meta ids through. A copy of meta-php's own key (this crate may not depend on that seam's
/// implementation); `tests/keys.rs` fails if the two drift.
pub const META_REPOSITORIES: &str = "SpeedySpec\\WpMeta\\MetaRepositories";

/// The container key of the cron port (`SpeedySpec\WpPosts\Scheduling`).
pub const SCHEDULING: &str = "SpeedySpec\\WpPosts\\Scheduling";

/// A port resolved from the container on every call (Proxy), so a binding PHP made for the request applies; the
/// default binding when the container is gone. The container is held weakly: it holds this adapter's owners.
pub struct Resolved<P: ?Sized + 'static> {
    container: Weak<Container>,
    key: &'static str,
    fallback: Rc<P>,
}

impl<P: ?Sized + 'static> Resolved<P> {
    /// The port bound at `key`, with `fallback` bound there as its default, which `container` resolves on every call.
    pub fn bind(container: &Rc<Container>, key: &'static str, fallback: Rc<P>) -> Resolved<P> {
        let default = fallback.clone();
        container.bind_port::<P>(key, move |_, _| Ok(default.clone()));
        Resolved::new(container, key, fallback)
    }

    /// The port bound at `key`, resolved from `container` on every call, without binding anything.
    pub fn new(container: &Rc<Container>, key: &'static str, fallback: Rc<P>) -> Resolved<P> {
        Resolved {
            container: Rc::downgrade(container),
            key,
            fallback,
        }
    }

    fn port(&self) -> Result<Rc<P>, String> {
        let Some(container) = self.container.upgrade() else {
            return Ok(self.fallback.clone());
        };
        container
            .make_port::<P>(self.key)
            .map_err(|e| format!("the {} binding failed: {e}", self.key))
    }

    fn get(&self) -> Result<Rc<P>, PostError> {
        self.port().map_err(PostError::Db)
    }
}

/// The taxonomy port as the reads see it: the same binding, its three read methods.
impl speedyspec_wp_posts::Taxonomy for Resolved<dyn c::Taxonomy> {
    fn update_object_term_cache(
        &self,
        ids: &[PostId],
        object_types: &[PhpValue],
    ) -> Result<(), PostError> {
        self.get()?.update_object_term_cache(ids, object_types)
    }

    fn clean_object_term_cache(&self, ids: &[PostId], object_type: &str) -> Result<(), PostError> {
        self.get()?.clean_object_term_cache(ids, object_type)
    }

    fn post_term_fields(
        &self,
        post: &PhpValue,
        taxonomy: &str,
        field: &str,
    ) -> Result<PhpValue, PostError> {
        self.get()?.post_term_fields(post, taxonomy, field)
    }
}

impl c::Taxonomy for Resolved<dyn c::Taxonomy> {
    fn update_object_term_cache(
        &self,
        ids: &[PostId],
        object_types: &[PhpValue],
    ) -> Result<(), PostError> {
        self.get()?.update_object_term_cache(ids, object_types)
    }

    fn clean_object_term_cache(&self, ids: &[PostId], object_type: &str) -> Result<(), PostError> {
        self.get()?.clean_object_term_cache(ids, object_type)
    }

    fn post_term_fields(
        &self,
        post: &PhpValue,
        taxonomy: &str,
        field: &str,
    ) -> Result<PhpValue, PostError> {
        self.get()?.post_term_fields(post, taxonomy, field)
    }

    fn set_object_terms(
        &self,
        post: PostId,
        terms: &PhpValue,
        taxonomy: &str,
        append: bool,
    ) -> Result<PhpValue, PostError> {
        self.get()?.set_object_terms(post, terms, taxonomy, append)
    }

    fn object_taxonomies(&self, post_type: &PostTypeName) -> Result<Vec<String>, PostError> {
        self.get()?.object_taxonomies(post_type)
    }

    fn default_terms(&self, post_type: &PostTypeName) -> Result<Vec<String>, PostError> {
        self.get()?.default_terms(post_type)
    }

    fn assign_terms_cap(&self, taxonomy: &str) -> Result<Option<PhpValue>, PostError> {
        self.get()?.assign_terms_cap(taxonomy)
    }

    fn get_object_terms(
        &self,
        post: PostId,
        taxonomies: &PhpValue,
        args: &PhpValue,
    ) -> Result<PhpValue, PostError> {
        self.get()?.get_object_terms(post, taxonomies, args)
    }

    fn is_taxonomy_hierarchical(&self, taxonomy: &str) -> Result<bool, PostError> {
        self.get()?.is_taxonomy_hierarchical(taxonomy)
    }

    fn taxonomy_objects(
        &self,
        post_type: &PostTypeName,
    ) -> Result<Vec<(String, HookValue)>, PostError> {
        self.get()?.taxonomy_objects(post_type)
    }

    fn update_term_count(&self, tt_ids: &PhpValue, taxonomy: &str) -> Result<(), PostError> {
        self.get()?.update_term_count(tt_ids, taxonomy)
    }

    fn lazyload_term_meta(&self, term_ids: &[i64]) -> Result<(), PostError> {
        self.get()?.lazyload_term_meta(term_ids)
    }

    fn get_the_terms(&self, post: PostId, taxonomy: &str) -> Result<PhpValue, PostError> {
        self.get()?.get_the_terms(post, taxonomy)
    }

    fn is_object_in_taxonomy(
        &self,
        post_type: &PostTypeName,
        taxonomy: &str,
    ) -> Result<bool, PostError> {
        self.get()?.is_object_in_taxonomy(post_type, taxonomy)
    }

    fn delete_object_term_relationships(
        &self,
        post: PostId,
        taxonomies: &[String],
    ) -> Result<(), PostError> {
        self.get()?
            .delete_object_term_relationships(post, taxonomies)
    }

    fn has_term(
        &self,
        term: &PhpValue,
        taxonomy: &str,
        post: &PhpValue,
    ) -> Result<bool, PostError> {
        self.get()?.has_term(term, taxonomy, post)
    }

    fn term_by(&self, field: &str, value: &[u8], taxonomy: &str) -> Result<PhpValue, PostError> {
        self.get()?.term_by(field, value, taxonomy)
    }

    fn term_link(&self, term: &PhpValue) -> Result<PhpValue, PostError> {
        self.get()?.term_link(term)
    }

    fn taxonomy_object_type(&self, taxonomy: &str) -> Result<Option<PhpValue>, PostError> {
        self.get()?.taxonomy_object_type(taxonomy)
    }
}

/// The users port as the reads see it: the same binding, `current_user_can()` with no arguments after the
/// capability.
impl speedyspec_wp_posts::Users for Resolved<dyn c::Users> {
    fn is_user_logged_in(&self) -> Result<bool, PostError> {
        self.get()?.is_user_logged_in()
    }

    fn get_current_user_id(&self) -> Result<u64, PostError> {
        self.get()?.get_current_user_id()
    }

    fn current_user_can(&self, capability: &PhpValue) -> Result<bool, PostError> {
        self.get()?.current_user_can(capability, &[])
    }
}

impl c::Users for Resolved<dyn c::Users> {
    fn is_user_logged_in(&self) -> Result<bool, PostError> {
        self.get()?.is_user_logged_in()
    }

    fn get_current_user_id(&self) -> Result<u64, PostError> {
        self.get()?.get_current_user_id()
    }

    fn current_user_can(
        &self,
        capability: &PhpValue,
        args: &[PhpValue],
    ) -> Result<bool, PostError> {
        self.get()?.current_user_can(capability, args)
    }
}

impl Comments for Resolved<dyn Comments> {
    fn default_comment_status(
        &self,
        post_type: &PostTypeName,
        comment_type: &str,
    ) -> Result<PhpValue, PostError> {
        self.get()?.default_comment_status(post_type, comment_type)
    }

    fn clean_comment_cache(&self, ids: &[i64]) -> Result<(), PostError> {
        self.get()?.clean_comment_cache(ids)
    }

    fn trackback(
        &self,
        url: &[u8],
        title: &[u8],
        excerpt: &[u8],
        post_id: i64,
    ) -> Result<(), PostError> {
        self.get()?.trackback(url, title, excerpt, post_id)
    }

    fn delete_post_comments(&self, post: PostId) -> Result<(), PostError> {
        self.get()?.delete_post_comments(post)
    }

    fn defer_counting(&self, defer: bool) -> Result<(), PostError> {
        self.get()?.defer_counting(defer)
    }
}

impl c::Revisions for Resolved<dyn c::Revisions> {
    fn save_post_revision(&self, post: PostId) -> Result<(), PostError> {
        self.get()?.save_post_revision(post)
    }

    fn delete_post_revision(&self, revision: PostId) -> Result<(), PostError> {
        self.get()?.delete_post_revision(revision)
    }
}

impl Rewrite for Resolved<dyn Rewrite> {
    fn permalink(&self, post: PostId) -> Result<Option<Vec<u8>>, PostError> {
        self.get()?.permalink(post)
    }

    fn extra_permastruct(&self, name: &str) -> Result<bool, PostError> {
        self.get()?.extra_permastruct(name)
    }
}

impl Uploads for Resolved<dyn Uploads> {
    fn delete_file_from_directory(&self, file: &[u8], directory: &[u8]) -> Result<bool, PostError> {
        self.get()?.delete_file_from_directory(file, directory)
    }

    fn clean_dirsize_cache(&self, path: &[u8]) -> Result<(), PostError> {
        self.get()?.clean_dirsize_cache(path)
    }

    fn attachment_image(&self, attachment: i64, size: &PhpValue) -> Result<bool, PostError> {
        self.get()?.attachment_image(attachment, size)
    }

    fn thumbnail_shared(&self, thumb: &[u8], except: PostId) -> Result<bool, PostError> {
        self.get()?.thumbnail_shared(thumb, except)
    }

    fn upload_dir(&self) -> Result<c::UploadDir, PostError> {
        self.get()?.upload_dir()
    }

    fn path_join(&self, base: &[u8], path: &[u8]) -> Result<Vec<u8>, PostError> {
        self.get()?.path_join(base, path)
    }

    fn file_extension(&self, file: &[u8]) -> Result<Option<Vec<u8>>, PostError> {
        self.get()?.file_extension(file)
    }

    fn audio_extensions(&self) -> Result<PhpValue, PostError> {
        self.get()?.audio_extensions()
    }

    fn video_extensions(&self) -> Result<PhpValue, PostError> {
        self.get()?.video_extensions()
    }

    fn attachment_image_url(
        &self,
        attachment: i64,
        size: &PhpValue,
    ) -> Result<PhpValue, PostError> {
        self.get()?.attachment_image_url(attachment, size)
    }
}

impl c::SiteUrls for Resolved<dyn c::SiteUrls> {
    fn is_ssl(&self) -> Result<bool, PostError> {
        self.get()?.is_ssl()
    }

    fn is_admin(&self) -> Result<bool, PostError> {
        self.get()?.is_admin()
    }

    fn is_multisite(&self) -> Result<bool, PostError> {
        self.get()?.is_multisite()
    }

    fn pagenow(&self) -> Result<Option<Vec<u8>>, PostError> {
        self.get()?.pagenow()
    }

    fn set_url_scheme(&self, url: &PhpValue) -> Result<PhpValue, PostError> {
        self.get()?.set_url_scheme(url)
    }

    fn home_url(&self, path: &[u8]) -> Result<Vec<u8>, PostError> {
        self.get()?.home_url(path)
    }

    fn includes_url(&self, path: &[u8]) -> Result<Vec<u8>, PostError> {
        self.get()?.includes_url(path)
    }

    fn url_to_postid(&self, url: &[u8]) -> Result<u64, PostError> {
        self.get()?.url_to_postid(url)
    }

    fn the_guid(&self, post: PostId) -> Result<PhpValue, PostError> {
        self.get()?.the_guid(post)
    }

    fn add_query_arg(&self, key: &str, value: &[u8], url: &[u8]) -> Result<Vec<u8>, PostError> {
        self.get()?.add_query_arg(key, value, url)
    }

    fn remove_query_arg(&self, key: &str, url: &[u8]) -> Result<Vec<u8>, PostError> {
        self.get()?.remove_query_arg(key, url)
    }
}

impl PostQuery for Resolved<dyn PostQuery> {
    fn query(&self, args: PhpValue) -> Result<PhpValue, PostError> {
        self.get()?.query(args)
    }

    fn get_posts(&self, args: PhpValue) -> Result<PhpValue, PostError> {
        self.get()?.get_posts(args)
    }
}

impl Theme for Resolved<dyn Theme> {
    fn page_templates(&self, post: &Post, page_template: &PhpValue) -> Result<PhpValue, PostError> {
        self.get()?.page_templates(post, page_template)
    }

    fn current_theme_supports(&self, feature: &str, arg: &str) -> Result<bool, PostError> {
        self.get()?.current_theme_supports(feature, arg)
    }
}

impl Charset for Resolved<dyn Charset> {
    fn col_charset(&self, table: &str, column: &str) -> Result<Option<String>, PostError> {
        self.get()?.col_charset(table, column)
    }
}

impl Resolved<dyn Scheduling> {
    fn cron(&self) -> Result<Rc<dyn Scheduling>, CronError> {
        self.port().map_err(CronError::new)
    }
}

impl Scheduling for Resolved<dyn Scheduling> {
    fn clear_scheduled_hook(&self, hook: &str, args: &HookValue) -> Result<CronResult, CronError> {
        self.cron()?.clear_scheduled_hook(hook, args)
    }

    fn schedule_single_event(
        &self,
        timestamp: &HookValue,
        hook: &str,
        args: &HookValue,
    ) -> Result<CronResult, CronError> {
        self.cron()?.schedule_single_event(timestamp, hook, args)
    }

    fn next_scheduled(&self, hook: &str, args: &HookValue) -> Result<HookValue, CronError> {
        self.cron()?.next_scheduled(hook, args)
    }
}

fn int(id: PostId) -> Value {
    Value::Int(i64::try_from(id.0).unwrap_or(i64::MAX))
}

fn word(text: &str) -> Value {
    Value::Str(text.to_owned())
}

/// A PHP list of strings.
fn words(list: &[String]) -> Value {
    Value::Array(
        list.iter()
            .enumerate()
            .map(|(i, w)| (Key::Int(i as i64), word(w)))
            .collect(),
    )
}

/// An answer's values as strings, in order: `(string)` of each entry of an array, nothing for anything else.
fn answer_words(value: &Value) -> Result<Vec<String>, PostError> {
    let PhpValue::Array(items) = from_answer(value)? else {
        return Ok(Vec::new());
    };
    Ok(items
        .iter()
        .map(|(_, v)| String::from_utf8_lossy(&to_php_string(v)).into_owned())
        .collect())
}

/// `get_current_user_id()` and the rest, with `current_user_can()`'s arguments after the capability.
impl c::Users for PhpUsers {
    fn is_user_logged_in(&self) -> Result<bool, PostError> {
        speedyspec_wp_posts::Users::is_user_logged_in(self)
    }

    fn get_current_user_id(&self) -> Result<u64, PostError> {
        speedyspec_wp_posts::Users::get_current_user_id(self)
    }

    fn current_user_can(
        &self,
        capability: &PhpValue,
        args: &[PhpValue],
    ) -> Result<bool, PostError> {
        if !exists("current_user_can") {
            return Ok(false);
        }
        let mut values = vec![into_php(capability)?];
        for arg in args {
            values.push(into_php(arg)?);
        }
        Ok(truthy(&call("current_user_can", &values)?))
    }
}

/// The term functions `wp_insert_post()` and `wp_update_post()` call (taxonomy.php, post.php's term wrappers).
impl c::Taxonomy for PhpTaxonomy {
    fn update_object_term_cache(
        &self,
        ids: &[PostId],
        object_types: &[PhpValue],
    ) -> Result<(), PostError> {
        speedyspec_wp_posts::Taxonomy::update_object_term_cache(self, ids, object_types)
    }

    fn clean_object_term_cache(&self, ids: &[PostId], object_type: &str) -> Result<(), PostError> {
        speedyspec_wp_posts::Taxonomy::clean_object_term_cache(self, ids, object_type)
    }

    fn post_term_fields(
        &self,
        post: &PhpValue,
        taxonomy: &str,
        field: &str,
    ) -> Result<PhpValue, PostError> {
        speedyspec_wp_posts::Taxonomy::post_term_fields(self, post, taxonomy, field)
    }

    fn set_object_terms(
        &self,
        post: PostId,
        terms: &PhpValue,
        taxonomy: &str,
        append: bool,
    ) -> Result<PhpValue, PostError> {
        let args = [
            int(post),
            into_php(terms)?,
            word(taxonomy),
            Value::Bool(append),
        ];
        from_answer(&call("wp_set_object_terms", &args)?)
    }

    fn object_taxonomies(&self, post_type: &PostTypeName) -> Result<Vec<String>, PostError> {
        answer_words(&call("get_object_taxonomies", &[word(post_type.as_str())])?)
    }

    fn default_terms(&self, post_type: &PostTypeName) -> Result<Vec<String>, PostError> {
        let answer = helper("default_terms", &[word(post_type.as_str())]).map_err(thrown_error)?;
        answer_words(&answer)
    }

    fn assign_terms_cap(&self, taxonomy: &str) -> Result<Option<PhpValue>, PostError> {
        let answer = helper("assign_terms_cap", &[word(taxonomy)]).map_err(thrown_error)?;
        Ok(match from_answer(&answer)? {
            PhpValue::Array(mut items) if !items.is_empty() => Some(items.remove(0).1),
            _ => None,
        })
    }

    fn get_object_terms(
        &self,
        post: PostId,
        taxonomies: &PhpValue,
        args: &PhpValue,
    ) -> Result<PhpValue, PostError> {
        let args = [int(post), into_php(taxonomies)?, into_php(args)?];
        from_answer(&call("wp_get_object_terms", &args)?)
    }

    /// `is_taxonomy_hierarchical()`; undeclared (a bare worker), `false`.
    fn is_taxonomy_hierarchical(&self, taxonomy: &str) -> Result<bool, PostError> {
        if !exists("is_taxonomy_hierarchical") {
            return Ok(false);
        }
        Ok(truthy(&call(
            "is_taxonomy_hierarchical",
            &[word(taxonomy)],
        )?))
    }

    /// `get_object_taxonomies( $post_type, 'objects' )`: the `WP_Taxonomy` objects stay the live PHP objects.
    /// Undeclared (a bare worker), none.
    fn taxonomy_objects(
        &self,
        post_type: &PostTypeName,
    ) -> Result<Vec<(String, HookValue)>, PostError> {
        if !exists("get_object_taxonomies") {
            return Ok(Vec::new());
        }
        let answer = call(
            "get_object_taxonomies",
            &[word(post_type.as_str()), word("objects")],
        )?;
        let Value::Array(items) = answer else {
            return Ok(Vec::new());
        };
        Ok(items
            .into_iter()
            .map(|(k, object)| {
                let name = match k {
                    Key::Int(i) => i.to_string(),
                    Key::Str(s) => s,
                };
                (name, object)
            })
            .collect())
    }

    /// `wp_update_term_count()`; undeclared (a bare worker), nothing.
    fn update_term_count(&self, tt_ids: &PhpValue, taxonomy: &str) -> Result<(), PostError> {
        if !exists("wp_update_term_count") {
            return Ok(());
        }
        call("wp_update_term_count", &[into_php(tt_ids)?, word(taxonomy)])?;
        Ok(())
    }

    /// `wp_lazyload_term_meta()`; undeclared (a bare worker, which `WP_Query` reaches through
    /// `wp_queue_posts_for_term_meta_lazyload()`), nothing.
    fn lazyload_term_meta(&self, term_ids: &[i64]) -> Result<(), PostError> {
        if !exists("wp_lazyload_term_meta") {
            return Ok(());
        }
        let ids = term_ids
            .iter()
            .enumerate()
            .map(|(i, id)| (Key::Int(i as i64), Value::Int(*id)))
            .collect();
        call("wp_lazyload_term_meta", &[Value::Array(ids)])?;
        Ok(())
    }

    fn get_the_terms(&self, post: PostId, taxonomy: &str) -> Result<PhpValue, PostError> {
        from_answer(&call("get_the_terms", &[int(post), word(taxonomy)])?)
    }

    fn is_object_in_taxonomy(
        &self,
        post_type: &PostTypeName,
        taxonomy: &str,
    ) -> Result<bool, PostError> {
        let args = [word(post_type.as_str()), word(taxonomy)];
        Ok(truthy(&call("is_object_in_taxonomy", &args)?))
    }

    fn delete_object_term_relationships(
        &self,
        post: PostId,
        taxonomies: &[String],
    ) -> Result<(), PostError> {
        call(
            "wp_delete_object_term_relationships",
            &[int(post), words(taxonomies)],
        )?;
        Ok(())
    }

    /// A bare worker without taxonomy.php has no terms.
    fn has_term(
        &self,
        term: &PhpValue,
        taxonomy: &str,
        post: &PhpValue,
    ) -> Result<bool, PostError> {
        if !exists("has_term") {
            return Ok(false);
        }
        let answer = call(
            "has_term",
            &[into_php(term)?, word(taxonomy), into_php(post)?],
        )?;
        Ok(truthy(&answer))
    }

    fn term_by(&self, field: &str, value: &[u8], taxonomy: &str) -> Result<PhpValue, PostError> {
        if !exists("get_term_by") {
            return Ok(PhpValue::Bool(false));
        }
        let args = [word(field), crate::codec::string(value), word(taxonomy)];
        from_answer(&call("get_term_by", &args)?)
    }

    fn term_link(&self, term: &PhpValue) -> Result<PhpValue, PostError> {
        from_answer(&call("get_term_link", &[into_php(term)?])?)
    }

    fn taxonomy_object_type(&self, taxonomy: &str) -> Result<Option<PhpValue>, PostError> {
        if !exists("get_taxonomy") {
            return Ok(None);
        }
        match from_answer(&call("get_taxonomy", &[word(taxonomy)])?)? {
            PhpValue::Object { properties, .. } => Ok(Some(
                speedyspec_php_serialize::semantics::get(&properties, "object_type")
                    .cloned()
                    .unwrap_or(PhpValue::Null),
            )),
            _ => Ok(None),
        }
    }
}

/// `get_default_comment_status()` and the comment functions the post writers call (comment.php, post.php).
pub struct PhpComments;

impl Comments for PhpComments {
    fn default_comment_status(
        &self,
        post_type: &PostTypeName,
        comment_type: &str,
    ) -> Result<PhpValue, PostError> {
        let args = [word(post_type.as_str()), word(comment_type)];
        from_answer(&call("get_default_comment_status", &args)?)
    }

    /// A bare worker without comment.php has no comment cache to clean.
    fn clean_comment_cache(&self, ids: &[i64]) -> Result<(), PostError> {
        if !exists("clean_comment_cache") {
            return Ok(());
        }
        call("clean_comment_cache", &[int_list(ids)])?;
        Ok(())
    }

    /// A bare worker without comment.php sends no trackback.
    fn trackback(
        &self,
        url: &[u8],
        title: &[u8],
        excerpt: &[u8],
        post_id: i64,
    ) -> Result<(), PostError> {
        if !exists("trackback") {
            return Ok(());
        }
        let args = [
            crate::codec::string(url),
            crate::codec::string(title),
            crate::codec::string(excerpt),
            Value::Int(post_id),
        ];
        call("trackback", &args)?;
        Ok(())
    }

    fn delete_post_comments(&self, post: PostId) -> Result<(), PostError> {
        helper("delete_post_comments", &[int(post)]).map_err(thrown_error)?;
        Ok(())
    }

    fn defer_counting(&self, defer: bool) -> Result<(), PostError> {
        call("wp_defer_comment_counting", &[Value::Bool(defer)])?;
        Ok(())
    }
}

/// `ids` as a PHP list of ints.
fn int_list(ids: &[i64]) -> Value {
    Value::Array(
        ids.iter()
            .enumerate()
            .map(|(i, id)| (Key::Int(i as i64), Value::Int(*id)))
            .collect(),
    )
}

/// `add_submenu_page()` (wp-admin/includes/plugin.php). Outside the admin it is not declared, and there is no menu.
pub struct PhpAdminMenu;

impl c::AdminMenu for PhpAdminMenu {
    fn add_submenu_page(
        &self,
        parent_slug: &PhpValue,
        page_title: &PhpValue,
        menu_title: &PhpValue,
        capability: &PhpValue,
        menu_slug: &[u8],
    ) -> Result<(), PostError> {
        if !exists("add_submenu_page") {
            return Ok(());
        }
        let args = [
            into_php(parent_slug)?,
            into_php(page_title)?,
            into_php(menu_title)?,
            into_php(capability)?,
            crate::codec::string(menu_slug),
        ];
        call("add_submenu_page", &args)?;
        Ok(())
    }
}

impl c::AdminMenu for Resolved<dyn c::AdminMenu> {
    fn add_submenu_page(
        &self,
        parent_slug: &PhpValue,
        page_title: &PhpValue,
        menu_title: &PhpValue,
        capability: &PhpValue,
        menu_slug: &[u8],
    ) -> Result<(), PostError> {
        self.get()?
            .add_submenu_page(parent_slug, page_title, menu_title, capability, menu_slug)
    }
}

impl c::PostCommentStatuses for Resolved<dyn c::PostCommentStatuses> {
    fn statuses(&self, post: PostId) -> Result<Vec<(Vec<u8>, Vec<u8>)>, PostError> {
        self.get()?.statuses(post)
    }

    fn trash(&self, post: PostId) -> Result<Option<u64>, PostError> {
        self.get()?.trash(post)
    }

    fn restore(&self, status: &[u8], ids: &[i64]) -> Result<(), PostError> {
        self.get()?.restore(status, ids)
    }
}

/// `get_permalink()` (link-template.php).
pub struct PhpRewrite;

impl Rewrite for PhpRewrite {
    fn permalink(&self, post: PostId) -> Result<Option<Vec<u8>>, PostError> {
        Ok(match from_answer(&call("get_permalink", &[int(post)])?)? {
            PhpValue::Bool(false) => None,
            other => Some(to_php_string(&other)),
        })
    }

    fn extra_permastruct(&self, name: &str) -> Result<bool, PostError> {
        let answer =
            crate::codec::helper("extra_permastruct", &[word(name)]).map_err(thrown_error)?;
        Ok(truthy(&answer))
    }
}

/// The media and file functions the attachment functions call (functions.php, media.php), and
/// `wp_delete_attachment_files()`'s query on the post meta table, run through `wpdb`.
pub struct PhpUploads {
    wpdb: Rc<dyn Wpdb>,
}

impl PhpUploads {
    pub fn new(wpdb: Rc<dyn Wpdb>) -> Self {
        PhpUploads { wpdb }
    }
}

/// `$wpdb->esc_like( $text )`: `addcslashes( $text, '_%\\' )`.
fn esc_like(text: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(text.len());
    for &b in text {
        if matches!(b, b'_' | b'%' | b'\\') {
            out.push(b'\\');
        }
        out.push(b);
    }
    out
}

impl Uploads for PhpUploads {
    /// `wp_delete_file_from_directory()`; undeclared (a bare worker), nothing is deleted and the answer is `false`.
    fn delete_file_from_directory(&self, file: &[u8], directory: &[u8]) -> Result<bool, PostError> {
        if !exists("wp_delete_file_from_directory") {
            return Ok(false);
        }
        Ok(truthy(&call(
            "wp_delete_file_from_directory",
            &[string(file), string(directory)],
        )?))
    }

    /// `clean_dirsize_cache()`; undeclared, nothing.
    fn clean_dirsize_cache(&self, path: &[u8]) -> Result<(), PostError> {
        if exists("clean_dirsize_cache") {
            call("clean_dirsize_cache", &[string(path)])?;
        }
        Ok(())
    }

    /// Whether `wp_get_attachment_image()` answers a non-empty string; undeclared, `false`.
    fn attachment_image(&self, attachment: i64, size: &PhpValue) -> Result<bool, PostError> {
        if !exists("wp_get_attachment_image") {
            return Ok(false);
        }
        Ok(truthy(&call(
            "wp_get_attachment_image",
            &[Value::Int(attachment), into_php(size)?],
        )?))
    }

    /// `$wpdb->get_row( $wpdb->prepare( "SELECT meta_id FROM $wpdb->postmeta WHERE meta_key =
    /// '_wp_attachment_metadata' AND meta_value LIKE %s AND post_id <> %d", '%' . $wpdb->esc_like( $thumb ) . '%',
    /// $post_id ) )`: whether a row came back. A failed query is `get_row()`'s `null`, so the thumbnail counts as not
    /// shared and the delete goes on; a `query` callback's exception still stops it.
    fn thumbnail_shared(&self, thumb: &[u8], except: PostId) -> Result<bool, PostError> {
        let template = format!(
            "SELECT meta_id FROM {} WHERE meta_key = '_wp_attachment_metadata' AND meta_value LIKE %s \
             AND post_id <> %d",
            self.wpdb.table_name("postmeta")
        );
        let pattern = [b"%".as_slice(), &esc_like(thumb), b"%"].concat();
        let args = [
            match String::from_utf8(pattern) {
                Ok(text) => WpValue::Str(text),
                Err(e) => WpValue::Bytes(e.into_bytes()),
            },
            WpValue::Int(i64::try_from(except.0).unwrap_or(i64::MAX)),
        ];
        let Some(sql) = self.wpdb.prepare(Some(template.as_bytes()), &args) else {
            return Ok(false);
        };
        match self.wpdb.query_bytes(&sql) {
            Ok(QueryOutcome::Rows(rows)) => Ok(!rows.is_empty()),
            Err(WpDbError::Hook(e)) => Err(PostError::Hook(e)),
            Ok(_) | Err(_) => Ok(false),
        }
    }

    /// `wp_get_upload_dir()`; with it undeclared (a bare worker), an uploads directory in error, so no path is
    /// joined to it.
    fn upload_dir(&self) -> Result<c::UploadDir, PostError> {
        if !exists("wp_get_upload_dir") {
            return Ok(c::UploadDir {
                error: true,
                ..c::UploadDir::default()
            });
        }
        Ok(upload_dir_from(&from_answer(&call(
            "wp_get_upload_dir",
            &[],
        )?)?))
    }

    /// `path_join()`; undeclared, `$base/$path` unless `$path` is absolute.
    fn path_join(&self, base: &[u8], path: &[u8]) -> Result<Vec<u8>, PostError> {
        if !exists("path_join") {
            return Ok(if path.starts_with(b"/") {
                path.to_vec()
            } else {
                [base, b"/", path].concat()
            });
        }
        Ok(to_php_string(&from_answer(&call(
            "path_join",
            &[string(base), string(path)],
        )?)?))
    }

    /// `wp_check_filetype( $file )['ext']`; undeclared, no extension.
    fn file_extension(&self, file: &[u8]) -> Result<Option<Vec<u8>>, PostError> {
        if !exists("wp_check_filetype") {
            return Ok(None);
        }
        let PhpValue::Array(items) = from_answer(&call("wp_check_filetype", &[string(file)])?)?
        else {
            return Ok(None);
        };
        Ok(
            match speedyspec_php_serialize::semantics::get(&items, "ext") {
                None | Some(PhpValue::Bool(false)) => None,
                Some(ext) => Some(to_php_string(ext)),
            },
        )
    }

    fn audio_extensions(&self) -> Result<PhpValue, PostError> {
        extensions("wp_get_audio_extensions")
    }

    fn video_extensions(&self) -> Result<PhpValue, PostError> {
        extensions("wp_get_video_extensions")
    }

    /// `wp_get_attachment_image_url()`; undeclared, `false`.
    fn attachment_image_url(
        &self,
        attachment: i64,
        size: &PhpValue,
    ) -> Result<PhpValue, PostError> {
        if !exists("wp_get_attachment_image_url") {
            return Ok(PhpValue::Bool(false));
        }
        from_answer(&call(
            "wp_get_attachment_image_url",
            &[Value::Int(attachment), into_php(size)?],
        )?)
    }
}

/// A media.php extension list; undeclared, none.
fn extensions(name: &str) -> Result<PhpValue, PostError> {
    if !exists(name) {
        return Ok(PhpValue::Array(Vec::new()));
    }
    from_answer(&call(name, &[])?)
}

/// The site and request functions the attachment functions call (load.php, link-template.php, rewrite.php,
/// post-template.php); each undeclared one (a bare worker) answers neutrally: no SSL, not the admin, no URL, post 0.
pub struct PhpSiteUrls;

impl c::SiteUrls for PhpSiteUrls {
    fn is_ssl(&self) -> Result<bool, PostError> {
        Ok(exists("is_ssl") && truthy(&call("is_ssl", &[])?))
    }

    fn is_admin(&self) -> Result<bool, PostError> {
        Ok(exists("is_admin") && truthy(&call("is_admin", &[])?))
    }

    fn is_multisite(&self) -> Result<bool, PostError> {
        Ok(exists("is_multisite") && truthy(&call("is_multisite", &[])?))
    }

    /// `$GLOBALS['pagenow']`.
    fn pagenow(&self) -> Result<Option<Vec<u8>>, PostError> {
        Ok(
            match speedyspec_php::global("pagenow").map(|v| v.read().into_owned()) {
                None | Some(Value::Null) => None,
                Some(value) => Some(to_php_string(&from_php(&value).map_err(thrown_error)?)),
            },
        )
    }

    fn set_url_scheme(&self, url: &PhpValue) -> Result<PhpValue, PostError> {
        if !exists("set_url_scheme") {
            return Ok(url.clone());
        }
        from_answer(&call("set_url_scheme", &[into_php(url)?])?)
    }

    fn home_url(&self, path: &[u8]) -> Result<Vec<u8>, PostError> {
        if !exists("home_url") {
            return Ok(Vec::new());
        }
        Ok(to_php_string(&from_answer(&call(
            "home_url",
            &[string(path)],
        )?)?))
    }

    fn includes_url(&self, path: &[u8]) -> Result<Vec<u8>, PostError> {
        if !exists("includes_url") {
            return Ok(Vec::new());
        }
        Ok(to_php_string(&from_answer(&call(
            "includes_url",
            &[string(path)],
        )?)?))
    }

    fn url_to_postid(&self, url: &[u8]) -> Result<u64, PostError> {
        if !exists("url_to_postid") {
            return Ok(0);
        }
        let id = speedyspec_php_serialize::semantics::to_php_int(&from_answer(&call(
            "url_to_postid",
            &[string(url)],
        )?)?);
        Ok(u64::try_from(id).unwrap_or(0))
    }

    fn the_guid(&self, post: PostId) -> Result<PhpValue, PostError> {
        if !exists("get_the_guid") {
            return Ok(PhpValue::Str(Vec::new()));
        }
        from_answer(&call("get_the_guid", &[int(post)])?)
    }

    fn add_query_arg(&self, key: &str, value: &[u8], url: &[u8]) -> Result<Vec<u8>, PostError> {
        let args = [
            word(key),
            crate::codec::string(value),
            crate::codec::string(url),
        ];
        bytes(&call("add_query_arg", &args)?)
    }

    fn remove_query_arg(&self, key: &str, url: &[u8]) -> Result<Vec<u8>, PostError> {
        bytes(&call(
            "remove_query_arg",
            &[word(key), crate::codec::string(url)],
        )?)
    }
}

/// The fields of a `wp_get_upload_dir()` answer the attachment functions read: `error` is anything but `false`.
pub(crate) fn upload_dir_from(answer: &PhpValue) -> c::UploadDir {
    let PhpValue::Array(items) = answer else {
        return c::UploadDir {
            error: true,
            ..c::UploadDir::default()
        };
    };
    let field = |name: &str| {
        speedyspec_php_serialize::semantics::get(items, name)
            .map(to_php_string)
            .unwrap_or_default()
    };
    c::UploadDir {
        basedir: field("basedir"),
        baseurl: field("baseurl"),
        error: !matches!(
            speedyspec_php_serialize::semantics::get(items, "error"),
            Some(PhpValue::Bool(false))
        ),
    }
}

/// `WP_Query` and `get_posts()` (class-wp-query.php, post.php).
pub struct PhpPostQuery;

impl PostQuery for PhpPostQuery {
    fn query(&self, args: PhpValue) -> Result<PhpValue, PostError> {
        from_answer(&helper("query", &[into_php(&args)?]).map_err(thrown_error)?)
    }

    fn get_posts(&self, args: PhpValue) -> Result<PhpValue, PostError> {
        from_answer(&call("get_posts", &[into_php(&args)?])?)
    }
}

/// `wp_get_theme()->get_page_templates()` and `current_theme_supports()` (theme.php, class-wp-theme.php).
pub struct PhpTheme;

impl Theme for PhpTheme {
    fn page_templates(&self, post: &Post, page_template: &PhpValue) -> Result<PhpValue, PostError> {
        let object = post_object(&PostEntry::raw_properties(post)).map_err(thrown_error)?;
        let args = [object, into_php(page_template)?];
        from_answer(&helper("page_templates", &args).map_err(thrown_error)?)
    }

    fn current_theme_supports(&self, feature: &str, arg: &str) -> Result<bool, PostError> {
        Ok(truthy(&call(
            "current_theme_supports",
            &[word(feature), word(arg)],
        )?))
    }
}

/// `$wpdb->get_col_charset()` on the table `$wpdb` names (`posts` is `$wpdb->posts`).
pub struct PhpCharset;

impl Charset for PhpCharset {
    fn col_charset(&self, table: &str, column: &str) -> Result<Option<String>, PostError> {
        let answer = helper("col_charset", &[word(table), word(column)]).map_err(thrown_error)?;
        Ok(match from_answer(&answer)? {
            PhpValue::Str(name) => Some(String::from_utf8_lossy(&name).into_owned()),
            _ => None,
        })
    }
}

/// `current_time()`, `get_date_from_gmt()`, `get_gmt_from_date()`, `gmdate()` and `strtotime()`, PHP's own, so the
/// dates follow PHP's clock (and the compat recorder's frozen one) and the site's time zone options.
pub struct PhpClock;

/// A PHP string answer as bytes.
fn bytes(value: &Value) -> Result<Vec<u8>, PostError> {
    Ok(to_php_string(&from_answer(value)?))
}

impl Clock for PhpClock {
    fn now_local(&self) -> Result<String, PostError> {
        let now = bytes(&call("current_time", &[word("mysql")])?)?;
        Ok(String::from_utf8_lossy(&now).into_owned())
    }

    fn now_gmt(&self) -> String {
        match ask("gmdate", &[word("Y-m-d H:i:s")]) {
            Some(Value::Str(now)) => now,
            _ => String::new(),
        }
    }

    fn date_from_gmt(&self, gmt: &[u8]) -> Result<Vec<u8>, PostError> {
        bytes(&call("get_date_from_gmt", &[string(gmt)])?)
    }

    fn gmt_from_date(&self, local: &[u8]) -> Result<Vec<u8>, PostError> {
        bytes(&call("get_gmt_from_date", &[string(local)])?)
    }

    fn timestamp(&self, datetime: &[u8]) -> Option<i64> {
        match ask("strtotime", &[string(datetime)])? {
            Value::Int(t) => Some(t),
            _ => None,
        }
    }
}

/// `wp_truncate_slug()` (formatting.php).
pub struct PhpSlugTruncation;

impl SlugTruncation for PhpSlugTruncation {
    fn truncate(&self, slug: &[u8], length: usize) -> Vec<u8> {
        let length = Value::Int(i64::try_from(length).unwrap_or(i64::MAX));
        match ask("wp_truncate_slug", &[string(slug), length]) {
            Some(answer) => match from_php(&answer) {
                Ok(v) => to_php_string(&v),
                Err(thrown) => {
                    park(thrown);
                    Vec::new()
                }
            },
            None => slug.to_vec(),
        }
    }
}

/// `sanitize_title()` and `wp_encode_emoji()` (formatting.php), with their filters.
pub struct PhpWriteFormatting;

impl WriteFormatting for PhpWriteFormatting {
    fn sanitize_title(
        &self,
        title: &PhpValue,
        fallback: &PhpValue,
        context: &str,
    ) -> Result<PhpValue, PostError> {
        let args = [into_php(title)?, into_php(fallback)?, word(context)];
        from_answer(&call("sanitize_title", &args)?)
    }

    fn encode_emoji(&self, content: &PhpValue) -> Result<PhpValue, PostError> {
        from_answer(&call("wp_encode_emoji", &[into_php(content)?])?)
    }

    fn strip_tags(&self, text: &[u8]) -> Result<Vec<u8>, PostError> {
        bytes(&call("strip_tags", &[crate::codec::string(text)])?)
    }
}

/// The `WP_Post` objects the post hooks receive, live (Adapter): `new WP_Post()` built once and passed by handle, so
/// every hook shares one instance and a callback's change to it is what the next one, and the use case, reads.
pub struct PhpPostObjects;

impl PostObjects for PhpPostObjects {
    fn handle(&self, post: &PostObject) -> Result<HookValue, PostError> {
        if let Some(handle) = &post.handle {
            return Ok(handle.clone());
        }
        let object = post_object(&PostEntry::raw_properties(&post.post)).map_err(thrown_error)?;
        if !post.properties.is_empty() {
            let mut properties = Vec::with_capacity(post.properties.len());
            for (name, value) in &post.properties {
                let value = hook_in(value.clone()).map_err(thrown_error)?;
                properties.push((Key::Str(name.clone()), value));
            }
            helper("assign", &[object.clone(), Value::Array(properties)]).map_err(thrown_error)?;
        }
        Ok(object)
    }

    fn read(&self, handle: &HookValue) -> Result<Option<Vec<(PhpKey, PhpValue)>>, PostError> {
        if let Value::Opaque(any) = handle
            && let Some(carried) = any.downcast_ref::<OpaquePhpValue>()
        {
            return Ok(match &carried.0 {
                PhpValue::Object { properties, .. } => Some(properties.clone()),
                _ => None,
            });
        }
        if !is_object(handle) {
            return Ok(None);
        }
        let vars = object_vars(handle).map_err(thrown_error)?;
        let mut properties = Vec::with_capacity(vars.len());
        for (k, v) in vars {
            let name = match k {
                Key::Int(i) => i.to_string().into_bytes(),
                Key::Str(s) => s.into_bytes(),
            };
            properties.push((PhpKey::Str(name), from_php(&v).map_err(thrown_error)?));
        }
        Ok(Some(properties))
    }

    fn set(&self, handle: &HookValue, name: &str, value: PhpValue) -> Result<HookValue, PostError> {
        if let Value::Opaque(any) = handle
            && let Some(OpaquePhpValue(PhpValue::Object { class, properties })) =
                any.downcast_ref::<OpaquePhpValue>()
        {
            let key = PhpKey::Str(name.as_bytes().to_vec());
            let mut properties = properties.clone();
            match properties.iter_mut().find(|(k, _)| *k == key) {
                Some(slot) => slot.1 = value,
                None => properties.push((key, value)),
            }
            return Ok(Value::Opaque(Rc::new(OpaquePhpValue(PhpValue::Object {
                class: class.clone(),
                properties,
            }))));
        }
        if !is_object(handle) {
            return Ok(handle.clone());
        }
        let value = into_php(&value)?;
        helper(
            "assign",
            &[
                handle.clone(),
                Value::Array(vec![(Key::Str(name.to_owned()), value)]),
            ],
        )
        .map_err(thrown_error)?;
        Ok(handle.clone())
    }
}

/// `wp_delete_post_revision()` and `wp_save_post_revision()` (revision.php), WordPress's until phase 6 ports them.
pub struct PhpRevisions;

impl c::Revisions for PhpRevisions {
    fn save_post_revision(&self, post: PostId) -> Result<(), PostError> {
        call("wp_save_post_revision", &[int(post)])?;
        Ok(())
    }

    fn delete_post_revision(&self, revision: PostId) -> Result<(), PostError> {
        call("wp_delete_post_revision", &[int(revision)])?;
        Ok(())
    }
}

/// The meta tables the meta area binds (`SpeedySpec\WpMeta\MetaRepositories`), resolved on every call; no table
/// when the binding fails or the container is gone.
impl MetaRepositories for Resolved<dyn MetaRepositories> {
    fn for_type(&self, meta_type: &MetaType) -> Option<Rc<dyn MetaRepository>> {
        self.port().ok()?.for_type(meta_type)
    }
}

/// No meta tables: the fallback of the resolved meta repositories when the container is gone.
pub struct NoMetaTables;

impl MetaRepositories for NoMetaTables {
    fn for_type(&self, _: &MetaType) -> Option<Rc<dyn MetaRepository>> {
        None
    }
}

/// `$wp_rewrite->feeds`, `$wp_rewrite->pagination_base` and `get_option( 'permalink_structure' )`, as
/// `wp_unique_post_slug()` reads them.
pub struct PhpSlugSettings;

impl SlugSettings for PhpSlugSettings {
    fn slug_context(&self) -> SlugContext {
        let empty = SlugContext {
            feeds: Vec::new(),
            pagination_base: Vec::new(),
            permalink_structure: Vec::new(),
        };
        let Some(answer) = ask(&format!("{}slug_context", crate::codec::HELPERS), &[]) else {
            return empty;
        };
        let parts = match from_php(&answer) {
            Ok(PhpValue::Array(items)) => items,
            Ok(_) => return empty,
            Err(thrown) => {
                park(thrown);
                return empty;
            }
        };
        let part = |i: usize| parts.get(i).map(|(_, v)| v.clone());
        let feeds = match part(0) {
            Some(PhpValue::Array(items)) => items.iter().map(|(_, v)| to_php_string(v)).collect(),
            _ => Vec::new(),
        };
        SlugContext {
            feeds,
            pagination_base: part(1).map(|v| to_php_string(&v)).unwrap_or_default(),
            permalink_structure: part(2).map(|v| to_php_string(&v)).unwrap_or_default(),
        }
    }
}

/// `defined()` and `_doing_it_wrong()`.
pub struct PhpRuntime;

impl Runtime for PhpRuntime {
    fn defined(&self, name: &str) -> bool {
        !is_parked() && ask("defined", &[word(name)]).is_some_and(|v| truthy(&v))
    }

    fn doing_it_wrong(
        &self,
        function: &str,
        message: &str,
        version: &str,
    ) -> Result<(), PostError> {
        if !exists("_doing_it_wrong") {
            return Ok(());
        }
        call(
            "_doing_it_wrong",
            &[word(function), word(message), word(version)],
        )?;
        Ok(())
    }

    fn constant(&self, name: &str) -> Result<Option<PhpValue>, PostError> {
        if !truthy(&call("defined", &[word(name)])?) {
            return Ok(None);
        }
        Ok(Some(from_answer(&call("constant", &[word(name)])?)?))
    }
}

/// A PHP exception as a cron failure: the exception travels whole as the payload.
fn cron_thrown(thrown: Thrown) -> CronError {
    CronError {
        message: "a PHP cron function failed".into(),
        payload: thrown
            .0
            .map(|exception| Rc::new(exception) as Rc<dyn std::any::Any>),
    }
}

/// The cron functions through PHP (`wp_clear_scheduled_hook()`, `wp_schedule_single_event()`,
/// `wp_next_scheduled()`): WordPress's own, or the cron area's natives over the Rust scheduling core. The runtime
/// binds the Rust adapter directly; this one serves where the cron functions are WordPress's PHP (the compat replay).
pub struct PhpScheduling;

impl PhpScheduling {
    fn call(&self, name: &str, args: &[Value]) -> Result<HookValue, CronError> {
        let answer = php(name, args).map_err(cron_thrown)?;
        crate::codec::hook_out(answer).map_err(cron_thrown)
    }
}

impl Scheduling for PhpScheduling {
    fn clear_scheduled_hook(&self, hook: &str, args: &HookValue) -> Result<CronResult, CronError> {
        let args = hook_in(args.clone()).map_err(cron_thrown)?;
        self.call("wp_clear_scheduled_hook", &[word(hook), args])
            .map(CronResult::Value)
    }

    fn schedule_single_event(
        &self,
        timestamp: &HookValue,
        hook: &str,
        args: &HookValue,
    ) -> Result<CronResult, CronError> {
        let timestamp = hook_in(timestamp.clone()).map_err(cron_thrown)?;
        let args = hook_in(args.clone()).map_err(cron_thrown)?;
        self.call("wp_schedule_single_event", &[timestamp, word(hook), args])
            .map(CronResult::Value)
    }

    fn next_scheduled(&self, hook: &str, args: &HookValue) -> Result<HookValue, CronError> {
        let args = hook_in(args.clone()).map_err(cron_thrown)?;
        self.call("wp_next_scheduled", &[word(hook), args])
    }
}

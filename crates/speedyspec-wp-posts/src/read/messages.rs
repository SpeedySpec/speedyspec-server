//! Every post read function as a use case on the buses (Command / CQRS), handled by [`PostsApi`]. The keys are
//! `SpeedySpec\WpPosts\<Name>Handler`; PHP overrides one by binding the same key.

use std::rc::Rc;

use speedyspec_container::Container;
use speedyspec_cqrs::{
    Command, CommandHandler, Query, QueryHandler, bind_command_handler, bind_query_handler,
};
use speedyspec_php_serialize::{PhpKey, PhpValue};
use speedyspec_wp_posts_contracts::{
    LastPostField, MimeFilter, MimeType, Post, PostError, PostId, PostRef, PostTypeArg,
    PostTypeName, Slug,
};

use crate::read::get::PostObject;
use crate::{
    PostsApi, page_children, page_hierarchy, sanitize_post_field_word, sanitize_post_value,
};

macro_rules! message {
    ($kind:ident $name:ident { $($field:ident : $ty:ty),* } -> $result:ty, |$a:ident, $m:ident| $body:expr) => {
        #[derive(Clone, Debug)]
        pub struct $name { $(pub $field: $ty),* }
        message!(@impl $kind $name $result);
        message!(@handle $kind $name $result, $a, $m, $body);
    };
    (@impl command $name:ident $result:ty) => {
        impl Command for $name {
            type Result = $result;
            const KEY: &'static str = concat!("SpeedySpec\\WpPosts\\", stringify!($name), "Handler");
        }
    };
    (@impl query $name:ident $result:ty) => {
        impl Query for $name {
            type Result = $result;
            const KEY: &'static str = concat!("SpeedySpec\\WpPosts\\", stringify!($name), "Handler");
        }
    };
    (@handle command $name:ident $result:ty, $a:ident, $m:ident, $body:expr) => {
        impl CommandHandler<$name> for PostsApi {
            #[allow(unused_variables)]
            fn handle(&self, $m: $name) -> $result {
                let $a = self;
                $body
            }
        }
    };
    (@handle query $name:ident $result:ty, $a:ident, $m:ident, $body:expr) => {
        impl QueryHandler<$name> for PostsApi {
            #[allow(unused_variables)]
            fn handle(&self, $m: $name) -> $result {
                let $a = self;
                $body
            }
        }
    };
}

type R<T> = Result<T, PostError>;

message!(query GetPost { post: PostRef } -> R<Option<Post>>, |a, m| a.get_post(m.post));
message!(query GetPostObject { post: PostRef } -> R<Option<PostObject>>, |a, m| a.post_object(m.post));
message!(query WpPostIsset { properties: Vec<(PhpKey, PhpValue)>, key: Vec<u8> } -> R<bool>,
    |a, m| a.wp_post_isset(m.properties, &m.key));
message!(query WpPostGet { properties: Vec<(PhpKey, PhpValue)>, key: Vec<u8> } -> R<PhpValue>,
    |a, m| a.wp_post_get(m.properties, &m.key));
message!(query WpPostToArray { properties: Vec<(PhpKey, PhpValue)> } -> R<Vec<(PhpKey, PhpValue)>>,
    |a, m| a.wp_post_to_array(m.properties));
message!(query GetPostAncestors { post: PostRef } -> R<Vec<PostId>>, |a, m| a.get_post_ancestors(m.post));
message!(query GetPostField { field: Vec<u8>, post: PostRef, context: String } -> R<PhpValue>,
    |a, m| a.get_post_field(&m.field, m.post, &m.context));
message!(query GetPostMimeType { post: PostRef } -> R<Option<MimeType>>, |a, m| a.get_post_mime_type(m.post));
message!(query GetPostStatus { post: PostRef } -> R<PhpValue>, |a, m| a.get_post_status(m.post));
message!(query GetPostType { post: PostRef } -> R<Option<PostTypeName>>, |a, m| a.get_post_type(m.post));
message!(query CountPostsCacheKey { post_type: String, perm: String } -> R<String>,
    |a, m| a.count_posts_cache_key(&m.post_type, &m.perm));
message!(query WpCountPosts { post_type: String, perm: String } -> R<PhpValue>,
    |a, m| a.wp_count_posts(&m.post_type, &m.perm));
message!(query WpCountAttachments { mime_type: Option<MimeFilter> } -> R<PhpValue>,
    |a, m| a.wp_count_attachments(m.mime_type.as_ref()));
message!(query GetAllPageIds {} -> R<Vec<PhpValue>>, |a, m| a.get_all_page_ids());
message!(query GetPageByPath { path: Vec<u8>, post_type: PostTypeArg } -> R<Option<Post>>,
    |a, m| a.get_page_by_path(&m.path, &m.post_type));
message!(query GetPageUri { post: PostRef } -> R<PhpValue>, |a, m| a.get_page_uri(m.post));
message!(query GetLastPostDate { timezone: String, post_type: String } -> R<PhpValue>,
    |a, m| a.get_lastpostdate(&m.timezone, &m.post_type));
message!(query GetLastPostModified { timezone: String, post_type: String } -> R<PhpValue>,
    |a, m| a.get_lastpostmodified(&m.timezone, &m.post_type));
message!(command UpdatePostCache { posts: Vec<Post> } -> R<()>, |a, m| a.update_post_cache(&m.posts));
message!(command UpdatePostCacheObjects { posts: Vec<PhpValue> } -> R<()>,
    |a, m| a.update_post_cache_objects(m.posts));
message!(command UpdatePostCaches { posts: Vec<Post>, post_type: PhpValue, terms: bool, meta: bool } -> R<()>,
    |a, m| a.update_post_caches(&m.posts, &m.post_type, m.terms, m.meta));
message!(command UpdatePostParentCaches { posts: Vec<Post> } -> R<()>, |a, m| a.update_post_parent_caches(&m.posts));
message!(command CleanPostCache { post: PostRef } -> R<()>, |a, m| a.clean_post_cache(m.post));
message!(command UpdatePostmetaCache { ids: Vec<PostId> } -> R<Option<PhpValue>>,
    |a, m| a.update_postmeta_cache(&m.ids));
message!(query WpGetPostParentId { post: PostRef } -> R<Option<PostId>>, |a, m| a.wp_get_post_parent_id(m.post));
message!(command PrimePostCaches { ids: Vec<PostId>, terms: bool, meta: bool } -> R<()>,
    |a, m| a.prime_post_caches(&m.ids, m.terms, m.meta));
message!(command PrimePostCachesGiven { ids: Vec<PostId>, given: Vec<PhpValue>, terms: bool, meta: bool } -> R<()>,
    |a, m| a.prime_post_caches_given(&m.ids, &m.given, m.terms, m.meta));
message!(command PrimePostParentIdCaches { ids: Vec<PostId> } -> R<()>,
    |a, m| a.prime_post_parent_id_caches(&m.ids));
message!(command WpCacheSetPostsLastChanged {} -> R<()>, |a, m| a.wp_cache_set_posts_last_changed());
message!(query GetLastPostTime { timezone: String, field: LastPostField, post_type: String } -> R<PhpValue>,
    |a, m| a.last_post_time(&m.timezone, m.field, &m.post_type));
message!(command UpdatePostCachesObjects { posts: Vec<PhpValue>, post_type: PhpValue, terms: bool, meta: bool } -> R<()>,
    |a, m| a.update_post_caches_objects(m.posts, &m.post_type, m.terms, m.meta));
message!(query SanitizePost { post: PhpValue, context: String } -> R<PhpValue>,
    |a, m| sanitize_post_value(&a.sanitize_ports(), m.post, &m.context));
message!(query SanitizePostField { field: Vec<u8>, value: PhpValue, post_id: i64, context: String } -> R<PhpValue>,
    |a, m| sanitize_post_field_word(&a.sanitize_ports(), &m.field, m.value, m.post_id, &m.context));
message!(query GetPageChildren { page_id: PostId, pages: Vec<Post> } -> R<Vec<Post>>,
    |a, m| Ok(page_children(m.page_id, &m.pages)));
message!(query GetPageHierarchy { pages: Vec<Post>, page_id: PostId } -> R<Vec<(PostId, Slug)>>,
    |a, m| Ok(page_hierarchy(&m.pages, m.page_id)));
message!(query GetPung { post: PostRef } -> R<PhpValue>, |a, m| a.get_pung(m.post));
message!(query GetToPing { post: PostRef } -> R<PhpValue>, |a, m| a.get_to_ping(m.post));
message!(query GetEnclosed { post_id: PhpValue } -> R<PhpValue>, |a, m| a.get_enclosed(&m.post_id));
message!(query IsSticky { post_id: PhpValue } -> R<PhpValue>, |a, m| a.is_sticky(&m.post_id));
message!(query PageTraverseName { page_id: PhpValue, children: PhpValue, result: PhpValue } -> R<PhpValue>,
    |a, m| a.page_traverse_name(&m.page_id, &m.children, m.result));
message!(query GetAvailablePostMimeTypes { post_type: String } -> R<Vec<PhpValue>>,
    |a, m| a.get_available_post_mime_types(&m.post_type));

message!(query GetExtended { post: PhpValue } -> R<PhpValue>, |a, m| a.get_extended(&m.post));
message!(query GetPostStatuses {} -> R<PhpValue>, |a, m| a.get_post_statuses());
message!(query GetPageStatuses {} -> R<PhpValue>, |a, m| a.get_page_statuses());
message!(query WpPrivacyStatuses {} -> R<PhpValue>, |a, m| a.privacy_statuses());
message!(query GetPostMimeTypes {} -> R<PhpValue>, |a, m| a.get_post_mime_types());
message!(query GetPostsByAuthorSql { post_type: PhpValue, full: bool, post_author: Option<PhpValue>, public_only: bool } -> R<Vec<u8>>,
    |a, m| a.get_posts_by_author_sql(&m.post_type, m.full, m.post_author.as_ref(), m.public_only));
message!(query GetPrivatePostsCapSql { post_type: PhpValue } -> R<Vec<u8>>, |a, m| a.get_private_posts_cap_sql(&m.post_type));
message!(query WpIsPostRevision { post: PostRef } -> R<Option<PostId>>, |a, m| a.wp_is_post_revision(m.post));

message!(query GetAttachedFile { attachment_id: PhpValue, unfiltered: bool } -> R<PhpValue>,
    |a, m| a.get_attached_file(&m.attachment_id, m.unfiltered));
message!(command UpdateAttachedFile { post: Option<PostRef>, attachment_id: PhpValue, file: PhpValue } -> R<PhpValue>,
    |a, m| a.update_attached_file(m.post, &m.attachment_id, m.file));
message!(query WpRelativeUploadPath { path: PhpValue } -> R<PhpValue>, |a, m| a.wp_relative_upload_path(&m.path));
message!(query WpGetAttachmentMetadata { attachment_id: PhpValue, unfiltered: bool } -> R<PhpValue>,
    |a, m| a.wp_get_attachment_metadata(&m.attachment_id, m.unfiltered));
message!(command WpUpdateAttachmentMetadata { attachment_id: PhpValue, data: PhpValue } -> R<PhpValue>,
    |a, m| a.wp_update_attachment_metadata(&m.attachment_id, m.data));
message!(query WpGetAttachmentCaption { post_id: PhpValue } -> R<PhpValue>,
    |a, m| a.wp_get_attachment_caption(&m.post_id));
message!(query WpGetEditRootAttachmentId { attachment_id: PhpValue } -> R<i64>,
    |a, m| a.wp_get_edit_root_attachment_id(&m.attachment_id));
message!(command WpDeleteEditRootAttachmentId { post_id: PhpValue } -> R<()>,
    |a, m| a.wp_delete_edit_root_attachment_id(&m.post_id));
message!(query WpGetAttachmentUrl { attachment_id: PhpValue } -> R<PhpValue>,
    |a, m| a.wp_get_attachment_url(&m.attachment_id));
message!(query WpGetAttachmentThumbUrl { post_id: PhpValue } -> R<PhpValue>,
    |a, m| a.wp_get_attachment_thumb_url(&m.post_id));
message!(query WpAttachmentIs { kind: PhpValue, post: Option<PostRef> } -> R<bool>,
    |a, m| a.wp_attachment_is(&m.kind, m.post));
message!(query WpGetOriginalImagePath { post: Option<PostRef>, attachment_id: PhpValue, unfiltered: bool } -> R<PhpValue>,
    |a, m| a.wp_get_original_image_path(m.post, &m.attachment_id, m.unfiltered));
message!(query WpGetOriginalImageUrl { post: Option<PostRef>, attachment_id: PhpValue } -> R<PhpValue>,
    |a, m| a.wp_get_original_image_url(m.post, &m.attachment_id));
message!(command SetPostThumbnail { post: Option<PostRef>, thumbnail_id: PhpValue } -> R<PhpValue>,
    |a, m| a.set_post_thumbnail(m.post, &m.thumbnail_id));
message!(command DeletePostThumbnail { post: Option<PostRef> } -> R<bool>, |a, m| a.delete_post_thumbnail(m.post));
message!(command CleanAttachmentCache { id: PhpValue, clean_terms: bool } -> R<()>,
    |a, m| a.clean_attachment_cache(&m.id, m.clean_terms));
message!(query IsLocalAttachment { url: PhpValue } -> R<bool>, |a, m| a.is_local_attachment(&m.url));
message!(query WpMimeTypeIcon { mime: PhpValue, preferred_ext: PhpValue } -> R<PhpValue>,
    |a, m| a.wp_mime_type_icon(&m.mime, &m.preferred_ext));

macro_rules! bind_all {
    ($container:expr, $api:expr; commands: $($c:ty),*; queries: $($q:ty),*) => {
        $( { let a = $api.clone(); bind_command_handler::<$c>($container, move |_, _| Ok(a.clone())); } )*
        $( { let a = $api.clone(); bind_query_handler::<$q>($container, move |_, _| Ok(a.clone())); } )*
    };
}

/// Binds `api` as the handler of every post read message, in `post.php` order; PHP overrides one by binding the
/// same key.
pub fn register_posts_handlers(container: &Container, api: Rc<PostsApi>) {
    bind_all!(container, api;
        commands: UpdatePostCache, UpdatePostCacheObjects, CleanPostCache, UpdatePostCaches, UpdatePostCachesObjects,
            UpdatePostParentCaches, UpdatePostmetaCache, PrimePostCaches, PrimePostCachesGiven, PrimePostParentIdCaches,
            WpCacheSetPostsLastChanged, UpdateAttachedFile, WpUpdateAttachmentMetadata, WpDeleteEditRootAttachmentId,
            SetPostThumbnail, DeletePostThumbnail, CleanAttachmentCache;
        queries: GetPost, GetPostObject, GetPostAncestors, GetPostField, GetPostMimeType, GetPostStatus, GetPostType,
            SanitizePost, SanitizePostField, CountPostsCacheKey, WpCountPosts, WpCountAttachments, GetAllPageIds,
            GetPageByPath, GetPageChildren, GetPageHierarchy, GetPageUri, GetLastPostDate, GetLastPostModified,
            GetLastPostTime, WpGetPostParentId, GetAvailablePostMimeTypes, GetPung, GetToPing, GetEnclosed,
            IsSticky, PageTraverseName, GetExtended, GetPostStatuses, GetPageStatuses, WpPrivacyStatuses,
            GetPostMimeTypes, WpIsPostRevision, GetPostsByAuthorSql, GetPrivatePostsCapSql, WpPostIsset, WpPostGet,
            WpPostToArray, GetAttachedFile, WpRelativeUploadPath, WpGetAttachmentMetadata, WpGetAttachmentCaption,
            WpGetEditRootAttachmentId, WpGetAttachmentUrl, WpGetAttachmentThumbUrl, WpAttachmentIs,
            WpGetOriginalImagePath, WpGetOriginalImageUrl, IsLocalAttachment, WpMimeTypeIcon);
}

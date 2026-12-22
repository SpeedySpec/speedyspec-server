//! Every post write function as a use case on the buses (Command / CQRS), handled by [`PostWritesApi`]. The keys
//! are `SpeedySpec\WpPosts\<Name>Handler`; PHP overrides one by binding the same key.
//!
//! The default callbacks have messages of their own (`TransitionPostStatusDefault`, `PublishPostHook`,
//! `FuturePostHook`, `CheckPostHierarchyForLoops`, `ResetFrontPageSettingsForPost`, `ResetPrivacyPolicyPageForPost`;
//! `check_and_publish_future_post()` is its own function's message), so the PHP functions WordPress registers by name dispatch to
//! the same handlers the Rust callbacks call.

use std::rc::Rc;

use speedyspec_container::Container;
use speedyspec_cqrs::{Command, CommandHandler, bind_command_handler};
use speedyspec_php_serialize::PhpValue;
use speedyspec_wp_hooks_contracts::HookValue;
use speedyspec_wp_posts_contracts::{
    PostArg, PostError, PostId, PostObject, PostParent, PostReturn, PostStatusName, WriteResult,
};

use crate::PostWritesApi;

macro_rules! command {
    ($name:ident { $($field:ident : $ty:ty),* } -> $result:ty, |$a:ident, $m:ident| $body:expr) => {
        #[derive(Clone, Debug)]
        pub struct $name { $(pub $field: $ty),* }
        impl Command for $name {
            type Result = $result;
            const KEY: &'static str = concat!("SpeedySpec\\WpPosts\\", stringify!($name), "Handler");
        }
        impl CommandHandler<$name> for PostWritesApi {
            fn handle(&self, $m: $name) -> $result {
                let $a = self;
                $body
            }
        }
    };
}

type R<T> = Result<T, PostError>;

command!(WpInsertPost { postarr: PhpValue, wp_error: bool, fire_after_hooks: bool } -> R<WriteResult>,
    |a, m| a.wp_insert_post(m.postarr, m.wp_error, m.fire_after_hooks));
command!(WpUpdatePost { postarr: PhpValue, wp_error: bool, fire_after_hooks: bool } -> R<WriteResult>,
    |a, m| a.wp_update_post(m.postarr, m.wp_error, m.fire_after_hooks));
command!(WpTransitionPostStatus { new: PostStatusName, old: PostStatusName, post: PostObject } -> R<PostObject>,
    |a, m| a.wp_transition_post_status(&m.new, &m.old, &m.post));
command!(SetPostType { post_id: i64, post_type: PhpValue } -> R<Option<u64>>,
    |a, m| a.set_post_type(m.post_id, &m.post_type));
command!(TransitionPostStatusDefault { new: String, old: String, post_id: PostId, post_type: String } -> R<()>,
    |a, m| a.transition_post_status_default(&m.new, &m.old, m.post_id, &m.post_type));
command!(PublishPostHook { post_id: i64 } -> R<()>, |a, m| a.publish_post_hook(m.post_id));
command!(FuturePostHook { post_id: PostId, post_date: Vec<u8> } -> R<()>,
    |a, m| a.future_post_hook(m.post_id, &m.post_date));
command!(CheckPostHierarchyForLoops { post_parent: PhpValue, post_id: PhpValue } -> R<PhpValue>,
    |a, m| a.check_post_hierarchy_for_loops_filter(m.post_parent, m.post_id));

command!(WpDeletePost { post_id: i64, force: bool } -> R<PostReturn>,
    |a, m| a.wp_delete_post(m.post_id, m.force));
command!(WpInsertAttachment { args: PhpValue, file: PhpValue, parent: PhpValue, wp_error: bool,
    fire_after_hooks: bool } -> R<WriteResult>,
    |a, m| a.wp_insert_attachment(m.args, m.file, &m.parent, m.wp_error, m.fire_after_hooks));
command!(WpDeleteAttachment { post_id: i64, force: bool } -> R<PostReturn>,
    |a, m| a.wp_delete_attachment(m.post_id, m.force));
command!(WpDeleteAttachmentFiles { post_id: i64, meta: PhpValue, backup_sizes: PhpValue, file: PhpValue } -> R<bool>,
    |a, m| a.wp_delete_attachment_files(m.post_id, &m.meta, &m.backup_sizes, &m.file));
command!(WpTrashPost { post: PostArg } -> R<PostReturn>, |a, m| a.wp_trash_post(m.post));
command!(WpUntrashPost { post: PostArg } -> R<PostReturn>, |a, m| a.wp_untrash_post(m.post));
command!(WpPublishPost { post: PostArg } -> R<()>, |a, m| a.wp_publish_post(m.post));
command!(CheckAndPublishFuturePost { post: PostArg } -> R<()>,
    |a, m| a.check_and_publish_future_post(m.post));
command!(StickPost { post_id: i64 } -> R<()>, |a, m| a.stick_post(m.post_id));
command!(UnstickPost { post_id: i64 } -> R<()>, |a, m| a.unstick_post(m.post_id));
command!(AddPing { post: PostArg, uri: PhpValue } -> R<Option<u64>>, |a, m| a.add_ping(m.post, &m.uri));
command!(WpDeleteAutoDrafts {} -> R<()>, |a, _m| a.wp_delete_auto_drafts());
command!(ResetFrontPageSettingsForPost { post_id: PhpValue } -> R<()>,
    |a, m| a.reset_front_page_settings_for_post(&m.post_id));
command!(ResetPrivacyPolicyPageForPost { post_id: i64 } -> R<()>,
    |a, m| a.reset_privacy_policy_page_for_post(m.post_id));

command!(WpAfterInsertPost { post: HookValue, update: bool, before: HookValue } -> R<()>,
    |a, m| a.wp_after_insert_post(&m.post, m.update, m.before));
command!(WpResolvePostDate { date: Vec<u8>, date_gmt: Vec<u8> } -> R<Option<Vec<u8>>>,
    |a, m| a.wp_resolve_post_date(&m.date, &m.date_gmt));
command!(WpUniquePostSlug { slug: Vec<u8>, post_id: PostId, status: String, post_type: String, parent: PostParent }
    -> R<PhpValue>, |a, m| a.unique_post_slug(&m.slug, m.post_id, &m.status, &m.post_type, m.parent));
command!(AddTrashedSuffixToTrashedPosts { name: PhpValue, post_id: PostId } -> R<()>,
    |a, m| a.add_trashed_suffix_to_trashed_posts(&m.name, m.post_id));
command!(AddTrashedSuffixToPost { post: PhpValue } -> R<PhpValue>, |a, m| a.add_trashed_suffix_to_post(m.post));

command!(WpGetPostCategories { post_id: i64, args: PhpValue } -> R<PhpValue>,
    |a, m| a.wp_get_post_categories(m.post_id, m.args));
command!(WpGetPostTags { post_id: i64, args: PhpValue } -> R<PhpValue>, |a, m| a.wp_get_post_tags(m.post_id, m.args));
command!(WpGetPostTerms { post_id: i64, taxonomy: PhpValue, args: PhpValue } -> R<PhpValue>,
    |a, m| a.wp_get_post_terms(m.post_id, &m.taxonomy, m.args));
command!(WpSetPostTerms { post_id: i64, terms: PhpValue, taxonomy: String, append: bool } -> R<PhpValue>,
    |a, m| a.wp_set_post_terms(m.post_id, m.terms, &m.taxonomy, m.append));
command!(WpSetPostTags { post_id: i64, tags: PhpValue, append: bool } -> R<PhpValue>,
    |a, m| a.wp_set_post_tags(m.post_id, m.tags, m.append));
command!(WpAddPostTags { post_id: i64, tags: PhpValue } -> R<PhpValue>, |a, m| a.wp_add_post_tags(m.post_id, m.tags));
command!(WpSetPostCategories { post_id: i64, categories: PhpValue, append: bool } -> R<PhpValue>,
    |a, m| a.wp_set_post_categories(m.post_id, m.categories, m.append));
command!(UpdateTermCountOnTransitionPostStatus { new_status: String, old_status: String, post: HookValue } -> R<()>,
    |a, m| a.update_term_count_on_transition_post_status(&m.new_status, &m.old_status, &m.post));
command!(WpQueuePostsForTermMetaLazyload { posts: PhpValue } -> R<()>,
    |a, m| a.wp_queue_posts_for_term_meta_lazyload(&m.posts));

command!(WpTrashPostComments { post: PostArg } -> R<PhpValue>, |a, m| a.wp_trash_post_comments(m.post));
command!(WpUntrashPostComments { post: PostArg } -> R<PhpValue>, |a, m| a.wp_untrash_post_comments(m.post));
command!(TrackbackUrlList { tb_list: PhpValue, post: PostArg, post_id: i64 } -> R<()>,
    |a, m| a.trackback_url_list(&m.tb_list, m.post, m.post_id));
command!(AddPostTypeSubmenus {} -> R<()>, |a, _m| a.add_post_type_submenus());

command!(PostFormatStrings {} -> R<Vec<(&'static str, String)>>, |a, _m| a.post_format_strings());
command!(PostFormatSlugs {} -> R<PhpValue>, |a, _m| a.post_format_slugs());
command!(PostFormatString { slug: PhpValue } -> R<PhpValue>, |a, m| a.post_format_string(&m.slug));
command!(GetPostFormat { post: PostArg } -> R<PhpValue>, |a, m| a.get_post_format(m.post));
command!(HasPostFormat { format: PhpValue, post: PhpValue } -> R<bool>,
    |a, m| a.has_post_format(&m.format, &m.post));
command!(SetPostFormat { post: PostArg, format: PhpValue } -> R<Result<PhpValue, speedyspec_wp_posts_contracts::PostWriteError>>,
    |a, m| a.set_post_format(m.post, &m.format));
command!(GetPostFormatLink { format: PhpValue } -> R<PhpValue>, |a, m| a.get_post_format_link(&m.format));
command!(PostFormatRequest { qvs: PhpValue } -> R<PhpValue>, |a, m| a.post_format_request(m.qvs));
command!(PostFormatLink { link: PhpValue, term: PhpValue, taxonomy: PhpValue } -> R<PhpValue>,
    |a, m| a.post_format_link(&m.link, &m.term, &m.taxonomy));
command!(PostFormatGetTerm { term: PhpValue } -> R<Option<PhpValue>>, |a, m| a.post_format_get_term(&m.term));
command!(PostFormatGetTerms { terms: PhpValue, taxonomies: PhpValue, args: PhpValue } -> R<crate::TermRenames>,
    |a, m| a.post_format_get_terms(&m.terms, &m.taxonomies, &m.args));
command!(PostFormatWpGetObjectTerms { terms: PhpValue } -> R<Vec<(speedyspec_php_serialize::PhpKey, PhpValue)>>,
    |a, m| a.post_format_wp_get_object_terms(&m.terms));

macro_rules! bind_all {
    ($container:expr, $api:expr; $($c:ty),*) => {
        $( { let a = $api.clone(); bind_command_handler::<$c>($container, move |_, _| Ok(a.clone())); } )*
    };
}

/// Binds `api` as the handler of every post write message, in `post.php` order; PHP overrides one by binding the
/// same key.
pub fn register_post_write_handlers(container: &Container, api: Rc<PostWritesApi>) {
    bind_all!(container, api; StickPost, UnstickPost, SetPostType, WpDeletePost,
        ResetFrontPageSettingsForPost, ResetPrivacyPolicyPageForPost, WpTrashPost, WpUntrashPost, WpInsertPost,
        WpUpdatePost, WpPublishPost, CheckAndPublishFuturePost, WpTransitionPostStatus, AddPing,
        TransitionPostStatusDefault, FuturePostHook, PublishPostHook, CheckPostHierarchyForLoops,
        WpDeleteAutoDrafts, WpAfterInsertPost, WpResolvePostDate, WpUniquePostSlug, AddTrashedSuffixToTrashedPosts,
        AddTrashedSuffixToPost, WpInsertAttachment, WpDeleteAttachment, WpDeleteAttachmentFiles,
        WpGetPostCategories, WpGetPostTags, WpGetPostTerms, WpSetPostTerms, WpSetPostTags, WpAddPostTags,
        WpSetPostCategories, UpdateTermCountOnTransitionPostStatus, WpQueuePostsForTermMetaLazyload,
        WpTrashPostComments, WpUntrashPostComments, TrackbackUrlList, AddPostTypeSubmenus,
        GetPostFormat, HasPostFormat, SetPostFormat, GetPostFormatLink, PostFormatRequest, PostFormatLink,
        PostFormatGetTerm, PostFormatGetTerms, PostFormatWpGetObjectTerms, PostFormatStrings, PostFormatSlugs,
        PostFormatString);
}

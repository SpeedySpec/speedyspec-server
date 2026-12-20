//! The native post writing functions `post-writes.php` (the facade) calls, one per WordPress function (post.php,
//! WordPress 7.2-RC2): `wp_insert_post()`, `wp_update_post()`, `wp_transition_post_status()`, `set_post_type()`,
//! `wp_delete_post()`, `wp_trash_post()`, `wp_untrash_post()`, `wp_publish_post()`,
//! `check_and_publish_future_post()`, `stick_post()`, `unstick_post()`, `add_ping()`, `wp_delete_auto_drafts()`, and
//! the default callbacks default-filters.php and `WP_Post_Type::add_hooks()` register by name
//! (`_transition_post_status()`, `_publish_post_hook()`, `_future_post_hook()`,
//! `wp_check_post_hierarchy_for_loops()`, `_reset_front_page_settings_for_post()`,
//! `_reset_privacy_policy_page_for_post()`). Each dispatches its message through the handler bound in the container
//! (Command/CQRS), so PHP may override one by binding the same key.
//!
//! This adapter does what the use cases leave to the PHP edge:
//!
//! - `$postarr` crosses as a copy (an object with its class and public properties, which `wp_parse_args()` and
//!   `get_object_vars()` read alike);
//! - a post object a callback or caller passes stays the object itself: it is the handle the hooks receive
//!   ([`crate::PhpPostObjects`]), so the hooks share one instance, and what `wp_delete_post()`, `wp_trash_post()`
//!   and `wp_untrash_post()` return;
//! - a post argument `get_post()` would read is the global `$post` when empty, the object when one, and `(int)` when
//!   numeric; anything else is no post, answered as WordPress answers it without dispatching;
//! - a `WP_Error` the use cases answer is built as WordPress builds it: `new WP_Error( $code, __( $message ), $data )`
//!   with `$wpdb->last_error` as the data of the database errors, and a delegated one (`wp_insert_attachment()`'s)
//!   handed back as PHP holds it;
//! - a callback's exception, a port's, or one `wpdb` hid behind its answer reaches PHP as the very object
//!   (`registry::guarded`), and what WordPress wrote before it stays written.

use std::rc::Rc;

use speedyspec_container::Container;
use speedyspec_cqrs::{BusError, Command, HandlerRef};
use speedyspec_php::native::NativeError;
use speedyspec_php_ext::{Key, Value};
use speedyspec_php_serialize::semantics::{get, to_php_int, to_php_string};
use speedyspec_php_serialize::{PhpKey, PhpValue};
use speedyspec_wp_posts::{
    AddPing, AddPostTypeSubmenus, AddTrashedSuffixToPost, AddTrashedSuffixToTrashedPosts,
    CheckAndPublishFuturePost, CheckPostHierarchyForLoops, FuturePostHook, GetPostFormat,
    GetPostFormatLink, HasPostFormat, PostEntry, PostFormatGetTerm, PostFormatGetTerms,
    PostFormatLink, PostFormatRequest, PostFormatSlugs, PostFormatString, PostFormatStrings,
    PostFormatWpGetObjectTerms, PostObjects, PublishPostHook, ResetFrontPageSettingsForPost,
    ResetPrivacyPolicyPageForPost, SetPostFormat, SetPostType, StickPost, TermRenames,
    TrackbackUrlList, TransitionPostStatusDefault, UnstickPost,
    UpdateTermCountOnTransitionPostStatus, WpAddPostTags, WpAfterInsertPost, WpDeleteAttachment,
    WpDeleteAttachmentFiles, WpDeleteAutoDrafts, WpDeletePost, WpGetPostCategories, WpGetPostTags,
    WpGetPostTerms, WpInsertAttachment, WpInsertPost, WpPublishPost,
    WpQueuePostsForTermMetaLazyload, WpResolvePostDate, WpSetPostCategories, WpSetPostTags,
    WpSetPostTerms, WpTransitionPostStatus, WpTrashPost, WpTrashPostComments, WpUniquePostSlug,
    WpUntrashPost, WpUntrashPostComments, WpUpdatePost,
};
use speedyspec_wp_posts_contracts::{
    PostArg, PostError, PostId, PostObject, PostParent, PostReturn, PostStatusName, PostWriteError,
    Translator, WriteResult,
};

use crate::adapters::{PhpTranslator, truthy};
use crate::codec::{copy_php, helper, hook_in, php, to_php};
use crate::read::{PostArgKind, post_arg_kind, post_error};
use crate::registry::{Native, R, a, thrown};
use crate::write_ports::{PhpPostObjects, PhpRuntime};

/// The handlers the write natives dispatch through, each resolved once.
pub(crate) struct Writing {
    insert: HandlerRef<WpInsertPost>,
    update: HandlerRef<WpUpdatePost>,
    transition: HandlerRef<WpTransitionPostStatus>,
    set_type: HandlerRef<SetPostType>,
    default: HandlerRef<TransitionPostStatusDefault>,
    publish: HandlerRef<PublishPostHook>,
    future: HandlerRef<FuturePostHook>,
    loops: HandlerRef<CheckPostHierarchyForLoops>,
    delete: HandlerRef<WpDeletePost>,
    insert_attachment: HandlerRef<WpInsertAttachment>,
    delete_attachment: HandlerRef<WpDeleteAttachment>,
    delete_files: HandlerRef<WpDeleteAttachmentFiles>,
    trash: HandlerRef<WpTrashPost>,
    untrash: HandlerRef<WpUntrashPost>,
    publish_post: HandlerRef<WpPublishPost>,
    check_future: HandlerRef<CheckAndPublishFuturePost>,
    stick: HandlerRef<StickPost>,
    unstick: HandlerRef<UnstickPost>,
    ping: HandlerRef<AddPing>,
    auto_drafts: HandlerRef<WpDeleteAutoDrafts>,
    front_page: HandlerRef<ResetFrontPageSettingsForPost>,
    privacy_page: HandlerRef<ResetPrivacyPolicyPageForPost>,
    after_insert: HandlerRef<WpAfterInsertPost>,
    resolve_date: HandlerRef<WpResolvePostDate>,
    unique_slug: HandlerRef<WpUniquePostSlug>,
    trashed_posts: HandlerRef<AddTrashedSuffixToTrashedPosts>,
    trashed_post: HandlerRef<AddTrashedSuffixToPost>,
    get_categories: HandlerRef<WpGetPostCategories>,
    get_tags: HandlerRef<WpGetPostTags>,
    get_terms: HandlerRef<WpGetPostTerms>,
    set_terms: HandlerRef<WpSetPostTerms>,
    set_tags: HandlerRef<WpSetPostTags>,
    add_tags: HandlerRef<WpAddPostTags>,
    set_categories: HandlerRef<WpSetPostCategories>,
    term_count: HandlerRef<UpdateTermCountOnTransitionPostStatus>,
    term_meta: HandlerRef<WpQueuePostsForTermMetaLazyload>,
    trash_comments: HandlerRef<WpTrashPostComments>,
    untrash_comments: HandlerRef<WpUntrashPostComments>,
    trackbacks: HandlerRef<TrackbackUrlList>,
    submenus: HandlerRef<AddPostTypeSubmenus>,
    get_format: HandlerRef<GetPostFormat>,
    has_format: HandlerRef<HasPostFormat>,
    set_format: HandlerRef<SetPostFormat>,
    format_link: HandlerRef<GetPostFormatLink>,
    format_request: HandlerRef<PostFormatRequest>,
    format_term_link: HandlerRef<PostFormatLink>,
    format_term: HandlerRef<PostFormatGetTerm>,
    format_terms: HandlerRef<PostFormatGetTerms>,
    format_object_terms: HandlerRef<PostFormatWpGetObjectTerms>,
    format_strings: HandlerRef<PostFormatStrings>,
    format_slugs: HandlerRef<PostFormatSlugs>,
    format_string: HandlerRef<PostFormatString>,
}

impl Writing {
    pub(crate) fn new(c: &Rc<Container>) -> Writing {
        Writing {
            insert: HandlerRef::new(c.clone()),
            update: HandlerRef::new(c.clone()),
            transition: HandlerRef::new(c.clone()),
            set_type: HandlerRef::new(c.clone()),
            default: HandlerRef::new(c.clone()),
            publish: HandlerRef::new(c.clone()),
            future: HandlerRef::new(c.clone()),
            loops: HandlerRef::new(c.clone()),
            delete: HandlerRef::new(c.clone()),
            insert_attachment: HandlerRef::new(c.clone()),
            delete_attachment: HandlerRef::new(c.clone()),
            delete_files: HandlerRef::new(c.clone()),
            trash: HandlerRef::new(c.clone()),
            untrash: HandlerRef::new(c.clone()),
            publish_post: HandlerRef::new(c.clone()),
            check_future: HandlerRef::new(c.clone()),
            stick: HandlerRef::new(c.clone()),
            unstick: HandlerRef::new(c.clone()),
            ping: HandlerRef::new(c.clone()),
            auto_drafts: HandlerRef::new(c.clone()),
            front_page: HandlerRef::new(c.clone()),
            privacy_page: HandlerRef::new(c.clone()),
            after_insert: HandlerRef::new(c.clone()),
            resolve_date: HandlerRef::new(c.clone()),
            unique_slug: HandlerRef::new(c.clone()),
            trashed_posts: HandlerRef::new(c.clone()),
            trashed_post: HandlerRef::new(c.clone()),
            get_categories: HandlerRef::new(c.clone()),
            get_tags: HandlerRef::new(c.clone()),
            get_terms: HandlerRef::new(c.clone()),
            set_terms: HandlerRef::new(c.clone()),
            set_tags: HandlerRef::new(c.clone()),
            add_tags: HandlerRef::new(c.clone()),
            set_categories: HandlerRef::new(c.clone()),
            term_count: HandlerRef::new(c.clone()),
            term_meta: HandlerRef::new(c.clone()),
            trash_comments: HandlerRef::new(c.clone()),
            untrash_comments: HandlerRef::new(c.clone()),
            trackbacks: HandlerRef::new(c.clone()),
            submenus: HandlerRef::new(c.clone()),
            get_format: HandlerRef::new(c.clone()),
            has_format: HandlerRef::new(c.clone()),
            set_format: HandlerRef::new(c.clone()),
            format_link: HandlerRef::new(c.clone()),
            format_request: HandlerRef::new(c.clone()),
            format_term_link: HandlerRef::new(c.clone()),
            format_term: HandlerRef::new(c.clone()),
            format_terms: HandlerRef::new(c.clone()),
            format_object_terms: HandlerRef::new(c.clone()),
            format_strings: HandlerRef::new(c.clone()),
            format_slugs: HandlerRef::new(c.clone()),
            format_string: HandlerRef::new(c.clone()),
        }
    }
}

thread_local! {
    pub(crate) static WRITING: std::cell::RefCell<Option<Rc<Writing>>> = const { std::cell::RefCell::new(None) };
}

fn writing() -> Result<Rc<Writing>, NativeError> {
    WRITING
        .with(|w| w.borrow().clone())
        .ok_or_else(|| NativeError::throw("Error", "the post write API is not available"))
}

fn bus(e: BusError) -> NativeError {
    NativeError::throw("Error", e.to_string())
}

fn send<C: Command<Result = Result<T, PostError>>, T>(
    pick: impl FnOnce(&Writing) -> &HandlerRef<C>,
    c: C,
) -> Result<T, NativeError> {
    let w = writing()?;
    pick(&w).call(c).map_err(bus)?.map_err(post_error)
}

fn copy(value: &Value) -> Result<PhpValue, NativeError> {
    copy_php(value).map_err(thrown)
}

fn text(value: &Value) -> Result<String, NativeError> {
    Ok(String::from_utf8_lossy(&to_php_string(&copy(value)?)).into_owned())
}

/// `new WP_Error( $code, $message, $data )`.
fn wp_error(code: &str, message: &str, data: Value) -> R {
    let args = [
        Value::Str(code.to_owned()),
        Value::Str(message.to_owned()),
        data,
    ];
    php("SpeedySpec\\WpPosts\\Php\\wp_error", &args).map_err(thrown)
}

/// What `wp_insert_post()` and `wp_update_post()` return: the id, or the `WP_Error` (its message translated with
/// `__()`, as WordPress translates it).
fn write_result(result: WriteResult) -> R {
    let error = match result {
        Ok(id) => return Ok(Value::Int(i64::try_from(id.0).unwrap_or(i64::MAX))),
        Err(error) => error,
    };
    if let PostWriteError::Delegated(value) = &error {
        return to_php(value).map_err(thrown);
    }
    let (Some(code), Some(message)) = (error.code(), error.message()) else {
        return Err(NativeError::throw("Error", error.to_string()));
    };
    let message = PhpTranslator.translate(message, None).map_err(post_error)?;
    let data = match &error {
        PostWriteError::DbInsert { last_error, .. }
        | PostWriteError::DbUpdate { last_error, .. } => Value::Str(last_error.clone()),
        _ => Value::Str(String::new()),
    };
    wp_error(code, &message, data)
}

fn wp_insert_post(x: &[Value]) -> R {
    let m = WpInsertPost {
        postarr: copy(&a(x, 0))?,
        wp_error: truthy(&a(x, 1)),
        fire_after_hooks: x.get(2).is_none_or(truthy),
    };
    write_result(send(|w| &w.insert, m)?)
}

/// `wp_insert_attachment( $args, $file, $parent_post_id, $wp_error, $fire_after_hooks )`; the facade passes every
/// argument, its defaults included.
fn wp_insert_attachment(x: &[Value]) -> R {
    let m = WpInsertAttachment {
        args: copy(&a(x, 0))?,
        file: copy(&a(x, 1))?,
        parent: copy(&a(x, 2))?,
        wp_error: truthy(&a(x, 3)),
        fire_after_hooks: x.get(4).is_none_or(truthy),
    };
    write_result(send(|w| &w.insert_attachment, m)?)
}

/// `wp_delete_attachment( $post_id, $force_delete )`: the id as `%d` reads it.
fn wp_delete_attachment(x: &[Value]) -> R {
    let m = WpDeleteAttachment {
        post_id: int_arg(x, 0)?,
        force: truthy(&a(x, 1)),
    };
    post_return(send(|w| &w.delete_attachment, m)?)
}

/// `wp_delete_attachment_files( $post_id, $meta, $backup_sizes, $file )`.
fn wp_delete_attachment_files(x: &[Value]) -> R {
    let m = WpDeleteAttachmentFiles {
        post_id: int_arg(x, 0)?,
        meta: copy(&a(x, 1))?,
        backup_sizes: copy(&a(x, 2))?,
        file: copy(&a(x, 3))?,
    };
    Ok(Value::Bool(send(|w| &w.delete_files, m)?))
}

fn wp_update_post(x: &[Value]) -> R {
    let postarr = match x.first() {
        Some(value) => copy(value)?,
        None => PhpValue::Array(Vec::new()),
    };
    let m = WpUpdatePost {
        postarr,
        wp_error: truthy(&a(x, 1)),
        fire_after_hooks: x.get(2).is_none_or(truthy),
    };
    write_result(send(|w| &w.update, m)?)
}

/// `$post` as the object the transition hooks receive: the caller's own value is the handle, its columns read from
/// it now.
fn post_object(post: &Value) -> Result<PostObject, NativeError> {
    let properties = PhpPostObjects
        .read(post)
        .map_err(post_error)?
        .unwrap_or_default();
    Ok(PostObject::with_handle(
        PostEntry::from_properties(&properties),
        post.clone(),
    ))
}

fn wp_transition_post_status(x: &[Value]) -> R {
    let m = WpTransitionPostStatus {
        new: PostStatusName::new(text(&a(x, 0))?),
        old: PostStatusName::new(text(&a(x, 1))?),
        post: post_object(&a(x, 2))?,
    };
    send(|w| &w.transition, m)?;
    Ok(Value::Null)
}

fn set_post_type(x: &[Value]) -> R {
    let post_id = match x.first() {
        Some(value) => to_php_int(&copy(value)?),
        None => 0,
    };
    let post_type = match x.get(1) {
        Some(value) => copy(value)?,
        None => PhpValue::Str(b"post".to_vec()),
    };
    let m = SetPostType { post_id, post_type };
    Ok(match send(|w| &w.set_type, m)? {
        Some(rows) => Value::Int(i64::try_from(rows).unwrap_or(i64::MAX)),
        None => Value::Bool(false),
    })
}

/// An object's properties as the callbacks read it now; none for a value that is not an object.
fn properties(post: &Value) -> Result<Option<Vec<(PhpKey, PhpValue)>>, NativeError> {
    PhpPostObjects.read(post).map_err(post_error)
}

/// `$post->ID` and `$post->post_type`.
fn id_and_type(properties: &[(PhpKey, PhpValue)]) -> (PostId, String) {
    let id = get(properties, "ID").map_or(0, to_php_int);
    let post_type = get(properties, "post_type")
        .map(|t| String::from_utf8_lossy(&to_php_string(t)).into_owned())
        .unwrap_or_default();
    (PostId(u64::try_from(id).unwrap_or(0)), post_type)
}

fn transition_post_status(x: &[Value]) -> R {
    if let Some(post) = properties(&a(x, 2))? {
        let (post_id, post_type) = id_and_type(&post);
        let m = TransitionPostStatusDefault {
            new: text(&a(x, 0))?,
            old: text(&a(x, 1))?,
            post_id,
            post_type,
        };
        send(|w| &w.default, m)?;
    }
    Ok(Value::Null)
}

fn publish_post_hook(x: &[Value]) -> R {
    let post_id = to_php_int(&copy(&a(x, 0))?);
    send(|w| &w.publish, PublishPostHook { post_id })?;
    Ok(Value::Null)
}

fn future_post_hook(x: &[Value]) -> R {
    if let Some(post) = properties(&a(x, 1))? {
        let (post_id, _) = id_and_type(&post);
        let post_date = get(&post, "post_date")
            .map(to_php_string)
            .unwrap_or_default();
        send(|w| &w.future, FuturePostHook { post_id, post_date })?;
    }
    Ok(Value::Null)
}

fn check_post_hierarchy_for_loops(x: &[Value]) -> R {
    let m = CheckPostHierarchyForLoops {
        post_parent: copy(&a(x, 0))?,
        post_id: copy(&a(x, 1))?,
    };
    to_php(&send(|w| &w.loops, m)?).map_err(thrown)
}

/// `wp_after_insert_post( $post, $update, $post_before )` (post.php 5594-5613): an object goes to the use case as it
/// is (it re-reads one that is not raw); anything else is `get_post()` first, and nothing runs without a post.
fn wp_after_insert_post(x: &[Value]) -> R {
    let mut post = a(x, 0);
    if !crate::codec::is_object(&post) {
        post = php("get_post", &[post]).map_err(thrown)?;
        if !crate::codec::is_object(&post) {
            return Ok(Value::Null);
        }
    }
    let m = WpAfterInsertPost {
        post,
        update: truthy(&a(x, 1)),
        before: a(x, 2),
    };
    send(|w| &w.after_insert, m)?;
    Ok(Value::Null)
}

/// `wp_resolve_post_date( $post_date = '', $post_date_gmt = '' )` (post.php 5761-5784): the date, or `false`.
fn wp_resolve_post_date(x: &[Value]) -> R {
    let m = WpResolvePostDate {
        date: to_php_string(&copy(&a(x, 0))?),
        date_gmt: to_php_string(&copy(&a(x, 1))?),
    };
    Ok(match send(|w| &w.resolve_date, m)? {
        Some(date) => Value::Str(String::from_utf8_lossy(&date).into_owned()),
        None => Value::Bool(false),
    })
}

/// `wp_unique_post_slug( $slug, $post_id, $post_status, $post_type, $post_parent )` (post.php 5796-5963).
fn wp_unique_post_slug(x: &[Value]) -> R {
    let id = |i| int_arg(x, i).map(|v| PostId(u64::try_from(v).unwrap_or(0)));
    let m = WpUniquePostSlug {
        slug: to_php_string(&copy(&a(x, 0))?),
        post_id: id(1)?,
        status: text(&a(x, 2))?,
        post_type: text(&a(x, 3))?,
        parent: PostParent::from(id(4)?),
    };
    to_php(&send(|w| &w.unique_slug, m)?).map_err(thrown)
}

/// `wp_add_trashed_suffix_to_post_name_for_trashed_posts( $post_name, $post_id = 0 )` (post.php 8821-8838).
fn add_trashed_suffix_to_trashed_posts(x: &[Value]) -> R {
    let m = AddTrashedSuffixToTrashedPosts {
        name: copy(&a(x, 0))?,
        post_id: PostId(u64::try_from(int_arg(x, 1)?).unwrap_or(0)),
    };
    send(|w| &w.trashed_posts, m)?;
    Ok(Value::Null)
}

/// `wp_add_trashed_suffix_to_post_name_for_post( $post )` (post.php 8855-8868): the slug.
fn add_trashed_suffix_to_post(x: &[Value]) -> R {
    let post = copy(&a(x, 0))?;
    to_php(&send(|w| &w.trashed_post, AddTrashedSuffixToPost { post })?).map_err(thrown)
}

/// A term answer (`wp_get_object_terms()`, `wp_set_object_terms()`) back to PHP.
fn terms_answer(value: PhpValue) -> R {
    to_php(&value).map_err(thrown)
}

/// `wp_get_post_categories( $post_id, $args )`.
fn wp_get_post_categories(x: &[Value]) -> R {
    let m = WpGetPostCategories {
        post_id: int_arg(x, 0)?,
        args: copy(&a(x, 1))?,
    };
    terms_answer(send(|w| &w.get_categories, m)?)
}

/// `wp_get_post_tags( $post_id, $args )`.
fn wp_get_post_tags(x: &[Value]) -> R {
    let m = WpGetPostTags {
        post_id: int_arg(x, 0)?,
        args: copy(&a(x, 1))?,
    };
    terms_answer(send(|w| &w.get_tags, m)?)
}

/// `wp_get_post_terms( $post_id, $taxonomy, $args )`: the taxonomy a name or a list of names.
fn wp_get_post_terms(x: &[Value]) -> R {
    let m = WpGetPostTerms {
        post_id: int_arg(x, 0)?,
        taxonomy: copy(&a(x, 1))?,
        args: copy(&a(x, 2))?,
    };
    terms_answer(send(|w| &w.get_terms, m)?)
}

/// `wp_set_post_terms( $post_id, $terms, $taxonomy, $append )`.
fn wp_set_post_terms(x: &[Value]) -> R {
    let m = WpSetPostTerms {
        post_id: int_arg(x, 0)?,
        terms: copy(&a(x, 1))?,
        taxonomy: text(&a(x, 2))?,
        append: truthy(&a(x, 3)),
    };
    terms_answer(send(|w| &w.set_terms, m)?)
}

/// `wp_set_post_tags( $post_id, $tags, $append )`.
fn wp_set_post_tags(x: &[Value]) -> R {
    let m = WpSetPostTags {
        post_id: int_arg(x, 0)?,
        tags: copy(&a(x, 1))?,
        append: truthy(&a(x, 2)),
    };
    terms_answer(send(|w| &w.set_tags, m)?)
}

/// `wp_add_post_tags( $post_id, $tags )`.
fn wp_add_post_tags(x: &[Value]) -> R {
    let m = WpAddPostTags {
        post_id: int_arg(x, 0)?,
        tags: copy(&a(x, 1))?,
    };
    terms_answer(send(|w| &w.add_tags, m)?)
}

/// `wp_set_post_categories( $post_id, $post_categories, $append )`.
fn wp_set_post_categories(x: &[Value]) -> R {
    let m = WpSetPostCategories {
        post_id: int_arg(x, 0)?,
        categories: copy(&a(x, 1))?,
        append: truthy(&a(x, 2)),
    };
    terms_answer(send(|w| &w.set_categories, m)?)
}

/// `_update_term_count_on_transition_post_status( $new_status, $old_status, $post )`: `$post` the object the
/// transition hooks share.
fn update_term_count_on_transition_post_status(x: &[Value]) -> R {
    let m = UpdateTermCountOnTransitionPostStatus {
        new_status: text(&a(x, 0))?,
        old_status: text(&a(x, 1))?,
        post: a(x, 2),
    };
    send(|w| &w.term_count, m)?;
    Ok(Value::Null)
}

/// `wp_queue_posts_for_term_meta_lazyload( $posts )`. It reads only each `WP_Post`'s `ID` and `post_type`, so only
/// those are copied: the main query's posts, content and all, are not.
fn wp_queue_posts_for_term_meta_lazyload(x: &[Value]) -> R {
    let posts = a(x, 0);
    let posts = match &posts {
        Value::Array(items) => {
            let mut live = Vec::new();
            for (_, post) in items {
                if is_wp_post(post)? {
                    live.push((Key::Int(live.len() as i64), post.clone()));
                }
            }
            let live = Value::Array(live);
            let column = |name: &str| {
                php("array_column", &[live.clone(), Value::Str(name.into())]).map_err(thrown)
            };
            let (ids, types) = (copy(&column("ID")?)?, copy(&column("post_type")?)?);
            let (PhpValue::Array(ids), PhpValue::Array(types)) = (ids, types) else {
                return Ok(Value::Null);
            };
            PhpValue::Array(
                ids.into_iter()
                    .zip(types)
                    .map(|((order, id), (_, post_type))| {
                        let properties = vec![
                            (PhpKey::Str(b"ID".to_vec()), id),
                            (PhpKey::Str(b"post_type".to_vec()), post_type),
                        ];
                        let class = "WP_Post".to_owned();
                        (order, PhpValue::Object { class, properties })
                    })
                    .collect(),
            )
        }
        _ => copy(&posts)?,
    };
    let m = WpQueuePostsForTermMetaLazyload { posts };
    send(|w| &w.term_meta, m)?;
    Ok(Value::Null)
}

/// `wp_trash_post_comments( $post = null )`: no post is `null`.
fn wp_trash_post_comments(x: &[Value]) -> R {
    let Some(post) = post_ref_arg(&a(x, 0))? else {
        return Ok(Value::Null);
    };
    to_php(&send(|w| &w.trash_comments, WpTrashPostComments { post })?).map_err(thrown)
}

/// `wp_untrash_post_comments( $post = null )`: no post is `null`.
fn wp_untrash_post_comments(x: &[Value]) -> R {
    let Some(post) = post_ref_arg(&a(x, 0))? else {
        return Ok(Value::Null);
    };
    to_php(&send(
        |w| &w.untrash_comments,
        WpUntrashPostComments { post },
    )?)
    .map_err(thrown)
}

/// `trackback_url_list( $tb_list, $post_id )`: `$post_id` as `get_post()` takes it, and `(int)` for `trackback()`.
fn trackback_url_list(x: &[Value]) -> R {
    let tb_list = copy(&a(x, 0))?;
    if speedyspec_php_serialize::semantics::is_empty(&tb_list) {
        return Ok(Value::Null);
    }
    let Some(post) = post_ref_arg(&a(x, 1))? else {
        return Ok(Value::Null);
    };
    let m = TrackbackUrlList {
        tb_list,
        post,
        post_id: int_arg(x, 1)?,
    };
    send(|w| &w.trackbacks, m)?;
    Ok(Value::Null)
}

/// `_add_post_type_submenus()`.
fn add_post_type_submenus(_x: &[Value]) -> R {
    send(|w| &w.submenus, AddPostTypeSubmenus {})?;
    Ok(Value::Null)
}

/// `get_post_format( $post = null )`: no post is `false`.
fn get_post_format(x: &[Value]) -> R {
    let Some(post) = post_ref_arg(&a(x, 0))? else {
        return Ok(Value::Bool(false));
    };
    to_php(&send(|w| &w.get_format, GetPostFormat { post })?).map_err(thrown)
}

/// `has_post_format( $format = array(), $post = null )`.
fn has_post_format(x: &[Value]) -> R {
    let m = HasPostFormat {
        format: x.first().map_or(Ok(PhpValue::Array(Vec::new())), copy)?,
        post: copy(&a(x, 1))?,
    };
    Ok(Value::Bool(send(|w| &w.has_format, m)?))
}

/// `set_post_format( $post, $format )`: no post is the `invalid_post` error.
fn set_post_format(x: &[Value]) -> R {
    let format = copy(&a(x, 1))?;
    let answer = match post_ref_arg(&a(x, 0))? {
        Some(post) => send(|w| &w.set_format, SetPostFormat { post, format })?,
        None => Err(PostWriteError::InvalidPost),
    };
    match answer {
        Ok(value) => to_php(&value).map_err(thrown),
        Err(error) => write_result(Err(error)),
    }
}

/// `get_post_format_strings()`.
fn get_post_format_strings(_x: &[Value]) -> R {
    let strings = send(|w| &w.format_strings, PostFormatStrings {})?;
    Ok(Value::Array(
        strings
            .into_iter()
            .map(|(slug, label)| (Key::Str(slug.to_owned()), Value::Str(label)))
            .collect(),
    ))
}

/// `get_post_format_slugs()`.
fn get_post_format_slugs(_x: &[Value]) -> R {
    to_php(&send(|w| &w.format_slugs, PostFormatSlugs {})?).map_err(thrown)
}

/// `get_post_format_string( $slug )`.
fn get_post_format_string(x: &[Value]) -> R {
    let m = PostFormatString {
        slug: copy(&a(x, 0))?,
    };
    let label = send(|w| &w.format_string, m)?;
    to_php(&label).map_err(thrown)
}

/// `get_post_format_link( $format )`.
fn get_post_format_link(x: &[Value]) -> R {
    let m = GetPostFormatLink {
        format: copy(&a(x, 0))?,
    };
    to_php(&send(|w| &w.format_link, m)?).map_err(thrown)
}

/// `_post_format_request( $qvs )`.
fn post_format_request(x: &[Value]) -> R {
    let m = PostFormatRequest {
        qvs: copy(&a(x, 0))?,
    };
    to_php(&send(|w| &w.format_request, m)?).map_err(thrown)
}

/// `_post_format_link( $link, $term, $taxonomy )`.
fn post_format_link(x: &[Value]) -> R {
    let m = PostFormatLink {
        link: copy(&a(x, 0))?,
        term: copy(&a(x, 1))?,
        taxonomy: copy(&a(x, 2))?,
    };
    to_php(&send(|w| &w.format_term_link, m)?).map_err(thrown)
}

/// `$object->name = $name` on the live term object.
fn rename(object: &Value, name: &PhpValue) -> Result<(), NativeError> {
    let args = [
        object.clone(),
        Value::Str("name".into()),
        to_php(name).map_err(thrown)?,
    ];
    helper("set_property", &args).map_err(thrown)?;
    Ok(())
}

/// The live element of `terms` at `order`.
fn element<'a>(terms: &'a Value, order: &PhpKey) -> Option<&'a Value> {
    let Value::Array(items) = terms else {
        return None;
    };
    items.iter().find_map(|(k, v)| match (k, order) {
        (Key::Int(a), PhpKey::Int(b)) if a == b => Some(v),
        (Key::Str(a), PhpKey::Str(b)) if a.as_bytes() == b.as_slice() => Some(v),
        _ => None,
    })
}

/// Each named term object of `terms` renamed in place; `terms` back as it came.
fn rename_each(terms: Value, renames: Vec<(PhpKey, PhpValue)>) -> R {
    for (order, name) in renames {
        if let Some(object) = element(&terms, &order) {
            rename(object, &name)?;
        }
    }
    Ok(terms)
}

/// `_post_format_get_term( $term )`: the same object, renamed when it has a slug.
fn post_format_get_term(x: &[Value]) -> R {
    let term = a(x, 0);
    let m = PostFormatGetTerm { term: copy(&term)? };
    if let Some(name) = send(|w| &w.format_term, m)? {
        rename(&term, &name)?;
    }
    Ok(term)
}

/// `_post_format_get_terms( $terms, $taxonomies, $args )`. It runs on every `get_terms()`: the terms are copied only
/// when `post_format` is among the taxonomies, the one case that touches them.
fn post_format_get_terms(x: &[Value]) -> R {
    let terms = a(x, 0);
    let taxonomies = copy(&a(x, 1))?;
    if !names_post_format(&taxonomies) {
        return Ok(terms);
    }
    let m = PostFormatGetTerms {
        terms: copy(&terms)?,
        taxonomies,
        args: copy(&a(x, 2))?,
    };
    match send(|w| &w.format_terms, m)? {
        TermRenames::Unchanged => Ok(terms),
        TermRenames::Names(names) => to_php(&names).map_err(thrown),
        TermRenames::Objects(renames) => rename_each(terms, renames),
    }
}

/// `_post_format_wp_get_object_terms( $terms )`. It runs on every `wp_get_object_terms()`: the terms are copied only
/// when one of them could be a post format (`array_column()` finds a `post_format` taxonomy).
fn post_format_wp_get_object_terms(x: &[Value]) -> R {
    let terms = a(x, 0);
    if let Value::Array(_) = &terms {
        let taxonomies = php(
            "array_column",
            &[terms.clone(), Value::Str("taxonomy".into())],
        )
        .map_err(thrown)?;
        if !names_post_format(&copy(&taxonomies)?) {
            return Ok(terms);
        }
    }
    let m = PostFormatWpGetObjectTerms {
        terms: copy(&terms)?,
    };
    let renames = send(|w| &w.format_object_terms, m)?;
    rename_each(terms, renames)
}

/// `in_array( 'post_format', (array) $taxonomies, true )`.
fn names_post_format(taxonomies: &PhpValue) -> bool {
    let is = |v: &PhpValue| matches!(v, PhpValue::Str(s) if s.as_slice() == b"post_format");
    match taxonomies {
        PhpValue::Array(items) => items.iter().any(|(_, v)| is(v)),
        other => is(other),
    }
}

/// `$post instanceof WP_Post`.
fn is_wp_post(value: &Value) -> Result<bool, NativeError> {
    if speedyspec_php::object_id(&value.read()).is_none() {
        return Ok(false);
    }
    let r = php("is_a", &[value.clone(), Value::Str("WP_Post".into())]).map_err(thrown)?;
    Ok(matches!(copy(&r)?, PhpValue::Bool(true)))
}

/// `(int) $value`, 0 for an argument not passed.
fn int_arg(x: &[Value], i: usize) -> Result<i64, NativeError> {
    match x.get(i) {
        Some(value) => Ok(to_php_int(&copy(value)?)),
        None => Ok(0),
    }
}

/// `$post` as `get_post( $post )` takes it ([`post_arg_kind`]): an empty value is the global `$post`, an object is
/// itself (the handle the hooks receive), a numeric value is `(int)` it; `None` where `get_post()` gives null (`true`,
/// an array, `'6abc'`, an id below 1), which the caller answers as WordPress does without dispatching.
fn post_ref_arg(value: &Value) -> Result<Option<PostArg>, NativeError> {
    Ok(match post_arg_kind(value)? {
        PostArgKind::Missing => None,
        PostArgKind::Ref(post) => Some(PostArg::Ref(post)),
        PostArgKind::Object => Some(PostArg::Object(Box::new(post_object(value)?))),
    })
}

/// What `wp_delete_post()`, `wp_trash_post()` and `wp_untrash_post()` return: the post (the very object the hooks
/// received), or the other value as PHP holds it.
fn post_return(answer: PostReturn) -> R {
    match answer {
        PostReturn::Post(object) => {
            let handle = match &object.handle {
                Some(handle) => handle.clone(),
                None => PhpPostObjects.handle(&object).map_err(post_error)?,
            };
            hook_in(handle).map_err(thrown)
        }
        PostReturn::Value(value) => to_php(&value).map_err(thrown),
    }
}

fn wp_delete_post(x: &[Value]) -> R {
    let m = WpDeletePost {
        post_id: int_arg(x, 0)?,
        force: truthy(&a(x, 1)),
    };
    post_return(send(|w| &w.delete, m)?)
}

/// `wp_trash_post( $post_id )` with an argument `get_post()` reads as null: without `EMPTY_TRASH_DAYS`,
/// `wp_delete_post( $post_id, true )` (which casts it with `(int)`), else `null`. An undefined constant is PHP's
/// `Error`, as in WordPress.
fn trash_missing(post_id: &Value) -> R {
    use speedyspec_wp_posts::Runtime;
    let days = PhpRuntime
        .constant("EMPTY_TRASH_DAYS")
        .map_err(post_error)?
        .ok_or_else(|| NativeError::throw("Error", "Undefined constant \"EMPTY_TRASH_DAYS\""))?;
    if !speedyspec_php_serialize::semantics::is_empty(&days) {
        return Ok(Value::Null);
    }
    let m = WpDeletePost {
        post_id: to_php_int(&copy(post_id)?),
        force: true,
    };
    post_return(send(|w| &w.delete, m)?)
}

fn wp_trash_post(x: &[Value]) -> R {
    let Some(post) = post_ref_arg(&a(x, 0))? else {
        return trash_missing(&a(x, 0));
    };
    post_return(send(|w| &w.trash, WpTrashPost { post })?)
}

fn wp_untrash_post(x: &[Value]) -> R {
    let Some(post) = post_ref_arg(&a(x, 0))? else {
        return Ok(Value::Null);
    };
    post_return(send(|w| &w.untrash, WpUntrashPost { post })?)
}

fn wp_publish_post(x: &[Value]) -> R {
    if let Some(post) = post_ref_arg(&a(x, 0))? {
        send(|w| &w.publish_post, WpPublishPost { post })?;
    }
    Ok(Value::Null)
}

fn check_and_publish_future_post(x: &[Value]) -> R {
    if let Some(post) = post_ref_arg(&a(x, 0))? {
        send(|w| &w.check_future, CheckAndPublishFuturePost { post })?;
    }
    Ok(Value::Null)
}

fn stick_post(x: &[Value]) -> R {
    send(
        |w| &w.stick,
        StickPost {
            post_id: int_arg(x, 0)?,
        },
    )?;
    Ok(Value::Null)
}

fn unstick_post(x: &[Value]) -> R {
    send(
        |w| &w.unstick,
        UnstickPost {
            post_id: int_arg(x, 0)?,
        },
    )?;
    Ok(Value::Null)
}

fn add_ping(x: &[Value]) -> R {
    let Some(post) = post_ref_arg(&a(x, 0))? else {
        return Ok(Value::Bool(false));
    };
    let m = AddPing {
        post,
        uri: copy(&a(x, 1))?,
    };
    Ok(match send(|w| &w.ping, m)? {
        Some(rows) => Value::Int(i64::try_from(rows).unwrap_or(i64::MAX)),
        None => Value::Bool(false),
    })
}

fn wp_delete_auto_drafts(_: &[Value]) -> R {
    send(|w| &w.auto_drafts, WpDeleteAutoDrafts {})?;
    Ok(Value::Null)
}

fn reset_front_page_settings_for_post(x: &[Value]) -> R {
    let m = ResetFrontPageSettingsForPost {
        post_id: copy(&a(x, 0))?,
    };
    send(|w| &w.front_page, m)?;
    Ok(Value::Null)
}

fn reset_privacy_policy_page_for_post(x: &[Value]) -> R {
    let m = ResetPrivacyPolicyPageForPost {
        post_id: int_arg(x, 0)?,
    };
    send(|w| &w.privacy_page, m)?;
    Ok(Value::Null)
}

/// The functions the facade calls, with WordPress's names.
pub(crate) const ENTRIES: &[(&str, Native)] = &[
    ("stick_post", stick_post),
    ("unstick_post", unstick_post),
    ("set_post_type", set_post_type),
    ("wp_insert_post", wp_insert_post),
    ("wp_delete_post", wp_delete_post),
    ("wp_insert_attachment", wp_insert_attachment),
    ("wp_delete_attachment", wp_delete_attachment),
    ("wp_delete_attachment_files", wp_delete_attachment_files),
    ("wp_get_post_categories", wp_get_post_categories),
    ("wp_get_post_tags", wp_get_post_tags),
    ("wp_get_post_terms", wp_get_post_terms),
    ("wp_set_post_terms", wp_set_post_terms),
    ("wp_set_post_tags", wp_set_post_tags),
    ("wp_add_post_tags", wp_add_post_tags),
    ("wp_set_post_categories", wp_set_post_categories),
    (
        "_update_term_count_on_transition_post_status",
        update_term_count_on_transition_post_status,
    ),
    (
        "wp_queue_posts_for_term_meta_lazyload",
        wp_queue_posts_for_term_meta_lazyload,
    ),
    (
        "_reset_front_page_settings_for_post",
        reset_front_page_settings_for_post,
    ),
    (
        "_reset_privacy_policy_page_for_post",
        reset_privacy_policy_page_for_post,
    ),
    ("wp_trash_post", wp_trash_post),
    ("wp_trash_post_comments", wp_trash_post_comments),
    ("wp_untrash_post_comments", wp_untrash_post_comments),
    ("trackback_url_list", trackback_url_list),
    ("_add_post_type_submenus", add_post_type_submenus),
    ("get_post_format", get_post_format),
    ("has_post_format", has_post_format),
    ("set_post_format", set_post_format),
    ("get_post_format_strings", get_post_format_strings),
    ("get_post_format_slugs", get_post_format_slugs),
    ("get_post_format_string", get_post_format_string),
    ("get_post_format_link", get_post_format_link),
    ("_post_format_request", post_format_request),
    ("_post_format_link", post_format_link),
    ("_post_format_get_term", post_format_get_term),
    ("_post_format_get_terms", post_format_get_terms),
    (
        "_post_format_wp_get_object_terms",
        post_format_wp_get_object_terms,
    ),
    ("wp_untrash_post", wp_untrash_post),
    ("wp_update_post", wp_update_post),
    ("wp_publish_post", wp_publish_post),
    (
        "check_and_publish_future_post",
        check_and_publish_future_post,
    ),
    ("add_ping", add_ping),
    ("wp_delete_auto_drafts", wp_delete_auto_drafts),
    ("wp_transition_post_status", wp_transition_post_status),
    ("_transition_post_status", transition_post_status),
    ("_future_post_hook", future_post_hook),
    ("_publish_post_hook", publish_post_hook),
    (
        "wp_check_post_hierarchy_for_loops",
        check_post_hierarchy_for_loops,
    ),
    ("wp_after_insert_post", wp_after_insert_post),
    ("wp_resolve_post_date", wp_resolve_post_date),
    ("wp_unique_post_slug", wp_unique_post_slug),
    (
        "wp_add_trashed_suffix_to_post_name_for_trashed_posts",
        add_trashed_suffix_to_trashed_posts,
    ),
    (
        "wp_add_trashed_suffix_to_post_name_for_post",
        add_trashed_suffix_to_post,
    ),
];

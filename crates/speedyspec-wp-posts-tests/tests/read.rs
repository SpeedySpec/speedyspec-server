//! The post read use cases (`PostsApi`) over `MemoryPostRepository` (counted), `WpHookApi` over the memory store,
//! the Rust object cache, phase 3's `MetadataApi` over memory meta, the registries `create_initial_post_types()`
//! fills, and fixed port fakes, following WordPress 7.2-RC2's `post.php`. Cache keys, values and hook orders are
//! the ones compat/posts-read recorded.

mod support;

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use speedyspec_container::Container;
use speedyspec_cqrs::{Command, Query};
use speedyspec_php_serialize::{PhpKey, PhpValue, from_hook_value, to_hook_value};
use speedyspec_wp_hooks::WpHookApi;
use speedyspec_wp_hooks_contracts::{Callback, HookError, HookName, HookValue};
use speedyspec_wp_meta::{MetaDeps, MetaKeyRegistry, MetadataApi, UnfilteredProtection};
use speedyspec_wp_meta_contracts::{
    Installing, MetaKey, MetaType, Metadata, ObjectId, ObjectSubtypes,
};
use speedyspec_wp_meta_memory::MemoryMetaRepositories;
use speedyspec_wp_object_cache::{ObjectCachePorts, WpObjectCache};
use speedyspec_wp_options_contracts::{Options, OptionsError};
use speedyspec_wp_posts::{
    CacheInvalidation, CleanPostCache, GetPost, InitialOptions, Microtime, PostEntry, PostObject,
    PostRead, PostStatusRegistry, PostTypePorts, PostTypeRegistry, PostsApi, PostsDeps,
    PrimePostCaches, Taxonomy, Untranslated, UpdatePostCaches, UpdatePostParentCaches, Users,
    WpCountPosts, create_initial_post_types, read_hooks, register_posts_handlers,
};
use speedyspec_wp_posts_contracts::{
    CurrentPost, Filter, LastPostField, MimeFilter, MimeType, PageRow, Post, PostDateTime,
    PostError, PostId, PostParent, PostRef, PostRepository, PostRow, PostStatusName, PostTypeArg,
    PostTypeName, Posts, RewriteContext, RowValue, Slug, Timezone, TitleSanitizer, WriteOutcome,
};
use speedyspec_wp_posts_memory::MemoryPostRepository;

// ---- fixed ports and a counting repository ----

/// `post` as the row `wp_insert_post()` writes, with `$data['ID']` set when `id` is given.
fn data_row(post: &Post, id: Option<i64>) -> PostRow {
    let row = PostRow::from_post(post);
    match id {
        Some(id) => row.with("ID", RowValue::Int(id)),
        None => row,
    }
}

/// Every repository call, by name and arguments.
type Calls = Rc<RefCell<Vec<String>>>;

struct Counting {
    inner: MemoryPostRepository,
    calls: Calls,
}

impl Counting {
    fn note(&self, call: String) {
        self.calls.borrow_mut().push(call);
    }
}

impl PostRepository for Counting {
    fn engine(&self) -> String {
        self.inner.engine()
    }
    fn find(&self, id: PostId) -> Result<Option<Post>, PostError> {
        self.note(format!("find({})", id.0));
        self.inner.find(id)
    }
    fn insert(&self, row: &PostRow) -> Result<WriteOutcome<PostId>, PostError> {
        self.inner.insert(row)
    }
    fn attachment_slug_owner(
        &self,
        slug: &Slug,
        except: PostId,
    ) -> Result<Option<Slug>, PostError> {
        self.inner.attachment_slug_owner(slug, except)
    }
    fn hierarchical_slug_owner(
        &self,
        slug: &Slug,
        post_type: &PostTypeName,
        except: PostId,
        parent: PostParent,
    ) -> Result<Option<Slug>, PostError> {
        self.inner
            .hierarchical_slug_owner(slug, post_type, except, parent)
    }
    fn flat_slug_owner(
        &self,
        slug: &Slug,
        post_type: &PostTypeName,
        except: PostId,
    ) -> Result<Option<Slug>, PostError> {
        self.inner.flat_slug_owner(slug, post_type, except)
    }
    fn find_many(&self, ids: &[PostId]) -> Result<Vec<Post>, PostError> {
        let list: Vec<String> = ids.iter().map(|i| i.0.to_string()).collect();
        self.note(format!("find_many({})", list.join(",")));
        self.inner.find_many(ids)
    }
    fn parent_ids(&self, ids: &[PostId]) -> Result<Vec<(PostId, PostId)>, PostError> {
        let list: Vec<String> = ids.iter().map(|i| i.0.to_string()).collect();
        self.note(format!("parent_ids({})", list.join(",")));
        self.inner.parent_ids(ids)
    }
    fn pages_by_names(
        &self,
        names: &[Slug],
        post_types: &[PostTypeName],
    ) -> Result<Vec<PageRow>, PostError> {
        self.note("pages_by_names".into());
        self.inner.pages_by_names(names, post_types)
    }
    fn all_page_ids(&self) -> Result<Vec<PostId>, PostError> {
        self.note("all_page_ids".into());
        self.inner.all_page_ids()
    }
    fn count_by_status(
        &self,
        post_type: &PostTypeName,
        reader: Option<u64>,
    ) -> Result<Vec<(PostStatusName, u64)>, PostError> {
        self.note(format!("count_by_status({post_type},{reader:?})"));
        self.inner.count_by_status(post_type, reader)
    }
    fn count_attachments(
        &self,
        mime_type: Option<&MimeFilter>,
    ) -> Result<(Vec<(MimeType, u64)>, u64), PostError> {
        self.note("count_attachments".into());
        self.inner.count_attachments(mime_type)
    }
    fn last_post_time(
        &self,
        field: LastPostField,
        post_types: &[PostTypeName],
        timezone: Timezone,
    ) -> Result<Option<PostDateTime>, PostError> {
        self.note("last_post_time".into());
        self.inner.last_post_time(field, post_types, timezone)
    }
    fn available_mime_types(&self, post_type: &PostTypeName) -> Result<Vec<MimeType>, PostError> {
        self.inner.available_mime_types(post_type)
    }

    fn update(&self, id: PostId, row: &PostRow) -> Result<WriteOutcome<u64>, PostError> {
        self.inner.update(id, row)
    }

    fn update_name(&self, id: PostId, name: &Slug) -> Result<Option<u64>, PostError> {
        self.inner.update_name(id, name)
    }

    fn update_guid(&self, id: PostId, guid: &[u8]) -> Result<Option<u64>, PostError> {
        self.inner.update_guid(id, guid)
    }

    fn update_status(&self, id: PostId, status: &PostStatusName) -> Result<Option<u64>, PostError> {
        self.inner.update_status(id, status)
    }

    fn update_pinged(&self, id: PostId, pinged: &[u8]) -> Result<Option<u64>, PostError> {
        self.inner.update_pinged(id, pinged)
    }

    fn update_post_type(
        &self,
        id: i64,
        post_type: &PostTypeName,
    ) -> Result<Option<u64>, PostError> {
        self.inner.update_post_type(id, post_type)
    }

    fn import_id_taken(&self, id: i64) -> Result<bool, PostError> {
        self.inner.import_id_taken(id)
    }

    fn raw_row(&self, id: PostId) -> Result<Option<Post>, PostError> {
        self.inner.raw_row(id)
    }

    fn children_of_type(
        &self,
        parent: PostId,
        post_type: &PostTypeName,
    ) -> Result<Vec<Post>, PostError> {
        self.inner.children_of_type(parent, post_type)
    }

    fn reparent_children(
        &self,
        from: PostId,
        to: PostParent,
        post_type: &PostTypeName,
    ) -> Result<Option<u64>, PostError> {
        self.inner.reparent_children(from, to, post_type)
    }

    fn revision_ids(&self, parent: PostId) -> Result<Vec<PostId>, PostError> {
        self.inner.revision_ids(parent)
    }

    fn reparent_attachments(&self, from: PostId, to: PostParent) -> Result<Option<u64>, PostError> {
        self.inner.reparent_attachments(from, to)
    }

    fn remove(&self, id: PostId) -> Result<Option<u64>, PostError> {
        self.inner.remove(id)
    }

    fn auto_drafts_older_than_a_week(&self) -> Result<Vec<PostId>, PostError> {
        self.inner.auto_drafts_older_than_a_week()
    }
}

/// The global `$post`.
#[derive(Default)]
struct Global(RefCell<Option<PhpValue>>);
impl CurrentPost for Global {
    fn current(&self) -> Option<PhpValue> {
        self.0.borrow().clone()
    }
}

/// A user id (0 is logged out) and whether it may read private posts.
#[derive(Default)]
struct Reader {
    id: Cell<u64>,
    can_read_private: Cell<bool>,
    asked: RefCell<Vec<PhpValue>>,
}
impl Users for Reader {
    fn is_user_logged_in(&self) -> Result<bool, PostError> {
        Ok(self.id.get() != 0)
    }
    fn get_current_user_id(&self) -> Result<u64, PostError> {
        Ok(self.id.get())
    }
    fn current_user_can(&self, capability: &PhpValue) -> Result<bool, PostError> {
        self.asked.borrow_mut().push(capability.clone());
        Ok(self.can_read_private.get())
    }
}

/// Records each terms call.
#[derive(Default)]
struct Terms(RefCell<Vec<String>>);
impl Taxonomy for Terms {
    fn update_object_term_cache(
        &self,
        ids: &[PostId],
        types: &[PhpValue],
    ) -> Result<(), PostError> {
        let ids: Vec<String> = ids.iter().map(|i| i.0.to_string()).collect();
        let types: Vec<String> = types
            .iter()
            .map(|t| {
                String::from_utf8_lossy(&speedyspec_php_serialize::semantics::to_php_string(t))
                    .into_owned()
            })
            .collect();
        self.0
            .borrow_mut()
            .push(format!("update({};{})", ids.join(","), types.join(",")));
        Ok(())
    }
    fn clean_object_term_cache(&self, ids: &[PostId], object_type: &str) -> Result<(), PostError> {
        self.0
            .borrow_mut()
            .push(format!("clean({};{object_type})", ids[0].0));
        Ok(())
    }
    fn post_term_fields(
        &self,
        _: &PhpValue,
        taxonomy: &str,
        field: &str,
    ) -> Result<PhpValue, PostError> {
        Ok(s(&format!("{taxonomy}.{field}")))
    }
}

/// `microtime()`: `0.00000000 1700000000`, then one second later each call.
#[derive(Default)]
struct Clock(Cell<u64>);
impl Microtime for Clock {
    fn microtime(&self) -> String {
        self.0.set(self.0.get() + 1);
        format!("0.00000000 {}", 1_700_000_000 + self.0.get())
    }
}

#[derive(Default)]
struct Suspend(Cell<bool>);
impl CacheInvalidation for Suspend {
    fn suspended(&self) -> bool {
        self.0.get()
    }
}

struct PostSubtype;
impl ObjectSubtypes for PostSubtype {
    fn subtype_of(&self, _: &MetaType, _: ObjectId) -> String {
        "post".into()
    }
}

struct NotInstalling;
impl Installing for NotInstalling {
    fn installing(&self) -> bool {
        false
    }
}

struct NoRewrite;
impl RewriteContext for NoRewrite {
    fn rewrite_applies(&self) -> Result<bool, PostError> {
        Ok(false)
    }
}

struct Same;
impl TitleSanitizer for Same {
    fn sanitize_title_with_dashes(&self, title: &[u8]) -> Vec<u8> {
        title.to_vec()
    }
}

/// Each hook run, with its arguments.
type Log = Rc<RefCell<Vec<(String, Vec<PhpValue>)>>>;

struct Fixture {
    api: Rc<PostsApi>,
    hooks: Rc<WpHookApi>,
    cache: Rc<WpObjectCache>,
    metadata: Rc<MetadataApi>,
    calls: Calls,
    global: Rc<Global>,
    users: Rc<Reader>,
    terms: Rc<Terms>,
    suspend: Rc<Suspend>,
    uploads: Rc<FakeUploads>,
    site: Rc<FakeSite>,
    icons: Rc<FakeIcons>,
    log: Log,
}

fn post(id: u64, post_type: &str, name: &str, parent: u64, status: &str, author: u64) -> Post {
    Post {
        id: PostId(id),
        author,
        title: format!("Title {id}").into_bytes(),
        status: PostStatusName::new(status),
        name: Slug::from(name),
        parent: PostParent::from(PostId(parent)),
        menu_order: id as i64,
        post_type: PostTypeName::new(post_type),
        date: speedyspec_wp_posts_contracts::PostDate {
            local: PostDateTime::new(format!("2026-01-{id:02} 10:00:00")),
            gmt: PostDateTime::new(format!("2026-01-{id:02} 08:00:00")),
        },
        ..Post::default()
    }
}

fn fixture() -> Fixture {
    fixture_with(vec![
        post(1, "post", "hello-world", 0, "publish", 1),
        post(2, "page", "about", 0, "publish", 1),
        post(3, "page", "team", 2, "publish", 1),
        post(4, "post", "secret", 0, "private", 1),
        post(5, "post", "mine", 0, "private", 2),
        post(6, "post", "draft", 0, "draft", 2),
        post(9, "attachment", "photo", 1, "inherit", 1),
    ])
}

fn fixture_with(posts: Vec<Post>) -> Fixture {
    fixture_with_cache(posts, WpObjectCache::new(ObjectCachePorts::rust(), None))
}

fn fixture_with_cache(posts: Vec<Post>, cache: WpObjectCache) -> Fixture {
    let hooks = support::hooks();
    let cache = Rc::new(cache);
    let repository = MemoryPostRepository::new();
    for p in posts {
        repository
            .insert(&data_row(&p, Some(p.id.0 as i64)))
            .unwrap();
    }
    let calls: Calls = Rc::default();
    let metadata = MetadataApi::new(MetaDeps {
        hooks: hooks.clone(),
        cache: cache.clone(),
        repositories: Rc::new(MemoryMetaRepositories::new(&["post"])),
        keys: Rc::new(MetaKeyRegistry::new()),
        subtypes: Rc::new(PostSubtype),
        protection: Rc::new(UnfilteredProtection),
        installing: Rc::new(NotInstalling),
    });
    let mut types = PostTypeRegistry::new();
    let mut statuses = PostStatusRegistry::new();
    create_initial_post_types(
        &mut types,
        &mut statuses,
        &InitialOptions {
            attachment_pages_enabled: false,
        },
        &PostTypePorts {
            translator: &Untranslated,
            rewrite: &NoRewrite,
            titles: &Same,
        },
    )
    .unwrap();
    let global: Rc<Global> = Rc::default();
    let users: Rc<Reader> = Rc::default();
    let terms: Rc<Terms> = Rc::default();
    let suspend: Rc<Suspend> = Rc::default();
    let uploads: Rc<FakeUploads> = Rc::default();
    let site: Rc<FakeSite> = Rc::default();
    let icons: Rc<FakeIcons> = Rc::default();
    let api = PostsApi::new(PostsDeps {
        hooks: hooks.clone(),
        cache: cache.clone(),
        repository: Rc::new(Counting {
            inner: repository,
            calls: calls.clone(),
        }),
        metadata: metadata.clone(),
        types: Rc::new(types),
        statuses: Rc::new(statuses),
        current: global.clone(),
        formatting: Rc::new(support::RustFormatting::new(hooks.clone())),
        users: users.clone(),
        terms: terms.clone(),
        clock: Rc::new(Clock::default()),
        invalidation: suspend.clone(),
        options: Rc::new(NoOptions),
        translator: Rc::new(speedyspec_wp_posts::Untranslated),
        mime_lists: Rc::new(speedyspec_wp_posts::NoMimeLists),
        author_sql: Rc::new(speedyspec_wp_posts::PlainAuthorSql),
        uploads: uploads.clone(),
        site: site.clone(),
        media_icons: icons.clone(),
    });
    Fixture {
        api,
        hooks,
        cache,
        metadata,
        calls,
        global,
        users,
        terms,
        suspend,
        uploads,
        site,
        icons,
        log: Rc::default(),
    }
}

fn s(text: &str) -> PhpValue {
    PhpValue::Str(text.as_bytes().to_vec())
}

fn hs(text: &str) -> HookValue {
    HookValue::Str(text.into())
}

fn group(name: &str) -> HookValue {
    hs(name)
}

fn cached(f: &Fixture, key: HookValue, group_name: &str) -> Option<PhpValue> {
    f.cache
        .peek(&key, &group(group_name))
        .map(|v| from_hook_value(&v).unwrap())
}

fn calls(f: &Fixture) -> Vec<String> {
    f.calls.borrow().clone()
}

fn property<'a>(object: &'a PhpValue, name: &str) -> Option<&'a PhpValue> {
    match object {
        PhpValue::Object { properties, .. } => {
            speedyspec_php_serialize::semantics::get(properties, name)
        }
        _ => None,
    }
}

/// Logs each run of `hook` with its arguments, at priority 10; the callback answers `answer(args)`.
fn on(f: &Fixture, hook: &str, answer: impl Fn(&[HookValue]) -> HookValue + 'static) {
    let log = f.log.clone();
    let name = hook.to_owned();
    f.hooks
        .add_filter(
            &HookName::from(hook),
            Callback::rust(&format!("on_{hook}"), move |args: &[HookValue]| {
                let args_php = args.iter().map(|a| from_hook_value(a).unwrap()).collect();
                log.borrow_mut().push((name.clone(), args_php));
                Ok::<_, HookError>(answer(args))
            }),
            &HookValue::Int(10),
            99,
        )
        .unwrap();
}

/// Logs each run of `hook`, answering its first argument.
fn record(f: &Fixture, hook: &str) {
    on(f, hook, |args| {
        args.first().cloned().unwrap_or(HookValue::Null)
    });
}

fn fired(f: &Fixture) -> Vec<String> {
    f.log.borrow().iter().map(|(h, _)| h.clone()).collect()
}

fn args_of(f: &Fixture, hook: &str) -> Vec<PhpValue> {
    f.log
        .borrow()
        .iter()
        .find(|(h, _)| h == hook)
        .map(|(_, a)| a.clone())
        .unwrap_or_else(|| panic!("{hook} did not run"))
}

/// A callback on `hook` that fails with a payload, returned for comparison.
fn failing(f: &Fixture, hook: &str) -> Rc<dyn std::any::Any> {
    let payload: Rc<dyn std::any::Any> = Rc::new(format!("exception from {hook}"));
    let kept = payload.clone();
    f.hooks
        .add_filter(
            &HookName::from(hook),
            Callback::rust(&format!("fail_{hook}"), move |_: &[HookValue]| {
                Err::<HookValue, _>(HookError {
                    message: "thrown".into(),
                    payload: Some(kept.clone()),
                })
            }),
            &HookValue::Int(10),
            1,
        )
        .unwrap();
    payload
}

fn same_payload(error: PostError, payload: &Rc<dyn std::any::Any>) {
    match error {
        PostError::Hook(e) => assert!(Rc::ptr_eq(e.payload.as_ref().unwrap(), payload)),
        other => panic!("expected a hook error, got {other:?}"),
    }
}

// ---- get_post ----

#[test]
fn get_post_zero_reads_current_post() {
    let f = fixture();
    // No global: get_post( 0 ) and get_post() are null, with no statement.
    assert_eq!(
        f.api.get(PostRef::Id(PostId(0)), Filter::Raw).unwrap(),
        None
    );
    assert_eq!(f.api.get(PostRef::Current, Filter::Raw).unwrap(), None);
    assert!(calls(&f).is_empty());

    // A raw WP_Post global is used as it is: its properties, not the table's, and no statement.
    let mut global = PostEntry::raw_properties(&post(1, "post", "hello-world", 0, "publish", 1));
    speedyspec_php_serialize::semantics::set(&mut global, "post_title", s("Global"));
    *f.global.0.borrow_mut() = Some(PostEntry::wp_post(global));
    for zero in [PostRef::Id(PostId(0)), PostRef::Current] {
        let read = f.api.get(zero, Filter::Raw).unwrap().unwrap();
        assert_eq!(read.id, PostId(1));
        assert_eq!(read.title, b"Global");
    }
    assert!(calls(&f).is_empty());
    // An id is not the global.
    assert_eq!(
        f.api
            .get(PostRef::Id(PostId(2)), Filter::Raw)
            .unwrap()
            .unwrap()
            .title,
        b"Title 2"
    );

    // A WP_Post global filtered for display is re-read by its ID (WP_Post::filter( 'raw' )).
    let mut display = PostEntry::raw_properties(&post(3, "page", "team", 2, "publish", 1));
    speedyspec_php_serialize::semantics::set(&mut display, "post_title", s("Escaped &amp;"));
    speedyspec_php_serialize::semantics::set(&mut display, "filter", s("display"));
    *f.global.0.borrow_mut() = Some(PostEntry::wp_post(display));
    assert_eq!(
        f.api
            .get(PostRef::Current, Filter::Raw)
            .unwrap()
            .unwrap()
            .title,
        b"Title 3"
    );

    // A numeric global is an id; a non-numeric one is null (get-global-not-a-post).
    *f.global.0.borrow_mut() = Some(PhpValue::Int(2));
    assert_eq!(
        f.api
            .get(PostRef::Current, Filter::Raw)
            .unwrap()
            .unwrap()
            .id,
        PostId(2)
    );
    *f.global.0.borrow_mut() = Some(s("abc"));
    assert_eq!(f.api.get(PostRef::Current, Filter::Raw).unwrap(), None);

    // The readers beside get_post() fall back the same way.
    *f.global.0.borrow_mut() = Some(PhpValue::Int(3));
    assert_eq!(f.api.parent_id(PostRef::Current).unwrap(), Some(PostId(2)));
    assert_eq!(
        f.api.page_uri(PostRef::Current).unwrap(),
        Some(b"about/team".to_vec())
    );
    assert_eq!(
        f.api
            .field("post_name", PostRef::Id(PostId(0)), Filter::Display)
            .unwrap(),
        s("team")
    );
}

#[test]
fn reads_php_shaped_post_entry() {
    let f = fixture();
    // A stdClass another PHP process cached: string numbers, filter raw, a property the table does not have.
    let entry = PhpValue::Object {
        class: "stdClass".into(),
        properties: vec![
            (PhpKey::Str(b"ID".to_vec()), PhpValue::Int(7)),
            (PhpKey::Str(b"post_author".to_vec()), s("3")),
            (PhpKey::Str(b"post_title".to_vec()), s("From PHP")),
            (PhpKey::Str(b"post_status".to_vec()), s("publish")),
            (PhpKey::Str(b"post_name".to_vec()), s("from-php")),
            (PhpKey::Str(b"post_parent".to_vec()), PhpValue::Int(2)),
            (PhpKey::Str(b"post_type".to_vec()), s("page")),
            (PhpKey::Str(b"comment_count".to_vec()), s("4")),
            (PhpKey::Str(b"extra".to_vec()), s("kept")),
            (PhpKey::Str(b"filter".to_vec()), s("raw")),
        ],
    };
    f.cache
        .set(
            &HookValue::Int(7),
            to_hook_value(&entry),
            &group("posts"),
            0,
        )
        .unwrap();
    let read = f
        .api
        .get(PostRef::Id(PostId(7)), Filter::Raw)
        .unwrap()
        .unwrap();
    assert_eq!(read.id, PostId(7));
    assert_eq!(read.author, 3);
    assert_eq!(read.title, b"From PHP");
    assert_eq!(read.parent, PostParent::Int(2));
    assert_eq!(read.comment_count, 4);
    assert_eq!(read.post_type.as_str(), "page");
    assert!(calls(&f).is_empty(), "no statement: {:?}", calls(&f));
    // The entry is left as PHP wrote it, and its other properties are WP_Post's.
    assert_eq!(cached(&f, HookValue::Int(7), "posts"), Some(entry));
    let object = f
        .api
        .get_post_object(PostRef::Id(PostId(7)))
        .unwrap()
        .unwrap();
    assert_eq!(property(&object, "extra"), Some(&s("kept")));
    assert_eq!(
        f.api.page_uri(PostRef::Id(PostId(7))).unwrap(),
        Some(b"about/from-php".to_vec())
    );

    f.calls.borrow_mut().clear();
    // An unfiltered entry is sanitized raw first: (int) on ID, post_parent and menu_order (cache-php-entry-unfiltered).
    let unfiltered = PhpValue::Object {
        class: "stdClass".into(),
        properties: vec![
            (PhpKey::Str(b"ID".to_vec()), s("8")),
            (PhpKey::Str(b"post_parent".to_vec()), s("3")),
            (PhpKey::Str(b"post_title".to_vec()), s("<b>raw</b>")),
        ],
    };
    f.cache
        .set(
            &HookValue::Int(8),
            to_hook_value(&unfiltered),
            &group("posts"),
            0,
        )
        .unwrap();
    let object = f
        .api
        .get_post_object(PostRef::Id(PostId(8)))
        .unwrap()
        .unwrap();
    assert_eq!(property(&object, "ID"), Some(&PhpValue::Int(8)));
    assert_eq!(property(&object, "post_parent"), Some(&PhpValue::Int(3)));
    assert_eq!(property(&object, "post_title"), Some(&s("<b>raw</b>")));
    assert_eq!(property(&object, "filter"), Some(&s("raw")));
    assert!(calls(&f).is_empty());
}

#[test]
fn non_object_entry_is_a_miss() {
    let f = fixture();
    for (id, bad) in [
        (1u64, s("stale")),
        (
            2,
            PhpValue::Array(vec![(PhpKey::Str(b"ID".to_vec()), PhpValue::Int(2))]),
        ),
        (
            3,
            PhpValue::Object {
                class: "stdClass".into(),
                properties: vec![(PhpKey::Str(b"post_title".to_vec()), s("no ID"))],
            },
        ),
        (
            9,
            PhpValue::Object {
                class: "ArrayObject".into(),
                properties: vec![(PhpKey::Str(b"ID".to_vec()), PhpValue::Int(9))],
            },
        ),
    ] {
        let key = HookValue::Int(id as i64);
        f.cache
            .set(&key, to_hook_value(&bad), &group("posts"), 0)
            .unwrap();
        let read = f
            .api
            .get(PostRef::Id(PostId(id)), Filter::Raw)
            .unwrap()
            .unwrap();
        assert_eq!(read.id, PostId(id));
        // Replaced with wp_cache_set(), not add: the row's raw entry is there now.
        assert_eq!(cached(&f, key, "posts"), Some(PostEntry::to_entry(&read)));
    }
    assert_eq!(calls(&f), ["find(1)", "find(2)", "find(3)", "find(9)"]);
}

#[test]
fn get_post_caches_on_miss_once() {
    let f = fixture();
    let first = f
        .api
        .get(PostRef::Id(PostId(1)), Filter::Raw)
        .unwrap()
        .unwrap();
    let second = f
        .api
        .get(PostRef::Id(PostId(1)), Filter::Raw)
        .unwrap()
        .unwrap();
    assert_eq!(first, second);
    assert_eq!(calls(&f), ["find(1)"]);
    // The entry is the recorded shape: ints for ID, post_parent and menu_order, strings otherwise, filter raw.
    let entry = cached(&f, HookValue::Int(1), "posts").unwrap();
    assert_eq!(entry, PostEntry::to_entry(&first));
    assert!(matches!(&entry, PhpValue::Object { class, .. } if class == "stdClass"));
    assert_eq!(property(&entry, "post_author"), Some(&s("1")));
    assert_eq!(property(&entry, "menu_order"), Some(&PhpValue::Int(1)));
    assert_eq!(property(&entry, "comment_count"), Some(&s("0")));
    assert_eq!(property(&entry, "filter"), Some(&s("raw")));

    // A missing post is not cached: each read queries (get-missing).
    f.calls.borrow_mut().clear();
    assert_eq!(
        f.api.get(PostRef::Id(PostId(999)), Filter::Raw).unwrap(),
        None
    );
    assert_eq!(
        f.api.get(PostRef::Id(PostId(999)), Filter::Raw).unwrap(),
        None
    );
    assert_eq!(calls(&f), ["find(999)", "find(999)"]);

    // The readers share the entry.
    f.calls.borrow_mut().clear();
    assert_eq!(
        f.api
            .post_type(PostRef::Id(PostId(1)))
            .unwrap()
            .unwrap()
            .as_str(),
        "post"
    );
    assert_eq!(
        f.api.ancestors(PostRef::Id(PostId(3))).unwrap(),
        [PostId(2)]
    );
    assert_eq!(calls(&f), ["find(3)", "find(2)"]);
    // An attachment inheriting from a published parent is published, through the get_post_status filter.
    record(&f, "get_post_status");
    assert_eq!(
        f.api
            .status(PostRef::Id(PostId(9)))
            .unwrap()
            .unwrap()
            .as_str(),
        "publish"
    );
    // The parent's status runs twice (the trash check, then its value), then the attachment's own.
    assert_eq!(
        fired(&f),
        ["get_post_status", "get_post_status", "get_post_status"]
    );
}

// ---- get_page_by_path ----

#[test]
fn page_by_path_uses_salted_cache() {
    let f = fixture();
    let page = PostTypeArg::One(PostTypeName::new("page"));
    let found = f.api.page_by_path("about/team", &page).unwrap().unwrap();
    assert_eq!(found.id, PostId(3));
    // The key and salt as recorded (page-path-cache): md5( $path . serialize( 'page' ) ), the ID as a string.
    let key = hs("get_page_by_path:291347b13b493a4537ef2fcd911be425");
    let salt = cached(&f, hs("last_changed"), "posts").unwrap();
    assert_eq!(salt, s("0.00000000 1700000001"));
    assert_eq!(
        cached(&f, key.clone(), "post-queries"),
        Some(PhpValue::Array(vec![
            (PhpKey::Str(b"data".to_vec()), s("3")),
            (PhpKey::Str(b"salt".to_vec()), salt.clone()),
        ]))
    );
    assert_eq!(calls(&f), ["pages_by_names", "find(3)"]);

    // A hit sends no statement; a miss is cached as 0.
    f.calls.borrow_mut().clear();
    assert_eq!(
        f.api.page_by_path("about/team", &page).unwrap().unwrap().id,
        PostId(3)
    );
    assert_eq!(f.api.page_by_path("nope", &page).unwrap(), None);
    assert_eq!(f.api.page_by_path("nope", &page).unwrap(), None);
    assert_eq!(calls(&f), ["pages_by_names"]);
    assert_eq!(
        cached(
            &f,
            hs("get_page_by_path:89b57f44d88ecc0737e96622a191d046"),
            "post-queries"
        ),
        Some(PhpValue::Array(vec![
            (PhpKey::Str(b"data".to_vec()), PhpValue::Int(0)),
            (PhpKey::Str(b"salt".to_vec()), salt),
        ]))
    );

    // clean_post_cache() moves last_changed, so the old entry no longer counts.
    f.api.clean_cache(PostId(2)).unwrap();
    f.calls.borrow_mut().clear();
    assert_eq!(
        f.api.page_by_path("about/team", &page).unwrap().unwrap().id,
        PostId(3)
    );
    assert_eq!(calls(&f), ["pages_by_names"]);

    // Case: the parts go through sanitize_title, and the match is ===, so "About" finds nothing without a
    // lower-casing filter, and finds about with one.
    assert_eq!(f.api.page_by_path("About", &page).unwrap(), None);
    // The miss is cached under the same salt, so the filter only counts once last_changed moves.
    on(&f, "sanitize_title", |args| match &args[0] {
        HookValue::Str(t) => HookValue::Str(t.to_lowercase()),
        other => other.clone(),
    });
    assert_eq!(f.api.page_by_path("About", &page).unwrap(), None);
    f.api.wp_cache_set_posts_last_changed().unwrap();
    assert_eq!(
        f.api.page_by_path("About", &page).unwrap().unwrap().id,
        PostId(2)
    );
    assert_eq!(
        args_of(&f, "sanitize_title"),
        [s("About"), s("About"), s("query")]
    );
    // A path that is not the full chain from the top does not match.
    assert_eq!(f.api.page_by_path("team", &page).unwrap(), None);
}

// ---- wp_count_posts ----

fn counts(object: &PhpValue) -> Vec<(String, PhpValue)> {
    match object {
        PhpValue::Object { properties, .. } => properties
            .iter()
            .map(|(k, v)| {
                (
                    speedyspec_php_serialize::semantics::key_to_string(k),
                    v.clone(),
                )
            })
            .collect(),
        other => panic!("not an object: {other:?}"),
    }
}

fn count_of(object: &PhpValue, status: &str) -> PhpValue {
    property(object, status).cloned().unwrap_or(PhpValue::Null)
}

#[test]
fn count_posts_readable_adds_private_for_author() {
    let f = fixture();
    let post = PostTypeName::new("post");
    // Logged out: the plain statement and key, every private post counted.
    let all = f.api.count_posts(&post, "readable").unwrap();
    assert_eq!(count_of(&all, "private"), s("2"));
    assert!(cached(&f, hs("posts-post"), "counts").is_some());

    // An author who cannot read private posts: the UNION statement, the reader's own private posts, its own key.
    f.users.id.set(2);
    let out = f.api.count_posts(&post, "readable").unwrap();
    assert_eq!(count_of(&out, "private"), s("1"));
    assert_eq!(count_of(&out, "publish"), s("1"));
    assert_eq!(count_of(&out, "draft"), s("1"));
    // Statuses with no posts are int 0, in get_post_stati() order (count-readable-author).
    assert_eq!(count_of(&out, "pending"), PhpValue::Int(0));
    let names: Vec<String> = counts(&out).into_iter().map(|(k, _)| k).collect();
    assert_eq!(
        names,
        [
            "publish",
            "future",
            "draft",
            "pending",
            "private",
            "trash",
            "auto-draft",
            "inherit",
            "request-pending",
            "request-confirmed",
            "request-failed",
            "request-completed"
        ]
    );
    assert_eq!(
        cached(&f, hs("posts-post_readable_2"), "counts"),
        Some(out.clone())
    );
    assert_eq!(
        calls(&f),
        [
            "count_by_status(post,None)",
            "count_by_status(post,Some(2))"
        ]
    );
    // The capability asked is the type's read_private_posts, twice: the key, then the statement.
    assert_eq!(
        *f.users.asked.borrow(),
        [s("read_private_posts"), s("read_private_posts")]
    );

    // The second read is the cache; an admin shares the plain key.
    f.calls.borrow_mut().clear();
    assert_eq!(f.api.count_posts(&post, "readable").unwrap(), out);
    f.users.can_read_private.set(true);
    assert_eq!(
        count_of(&f.api.count_posts(&post, "readable").unwrap(), "private"),
        s("2")
    );
    assert!(calls(&f).is_empty());

    // An unknown type is an empty stdClass, with no statement.
    assert_eq!(
        f.api.count_posts(&PostTypeName::new("nope"), "").unwrap(),
        PhpValue::Object {
            class: "stdClass".into(),
            properties: Vec::new()
        }
    );
}

#[test]
fn count_posts_filter_runs_last() {
    let f = fixture();
    record(&f, "pre_wp_count_posts");
    on(&f, "wp_count_posts", |_| HookValue::Str("filtered".into()));
    let post = PostTypeName::new("post");
    assert_eq!(f.api.count_posts(&post, "").unwrap(), s("filtered"));
    assert_eq!(fired(&f), ["pre_wp_count_posts", "wp_count_posts"]);
    assert_eq!(
        args_of(&f, "pre_wp_count_posts"),
        [PhpValue::Null, s("post"), s("")]
    );
    // The filter gets the counts the cache holds, then the type and perm; the cache keeps the unfiltered counts.
    let unfiltered = cached(&f, hs("posts-post"), "counts").unwrap();
    assert_eq!(
        args_of(&f, "wp_count_posts"),
        [unfiltered.clone(), s("post"), s("")]
    );
    assert_eq!(count_of(&unfiltered, "publish"), s("1"));

    // A stdClass from pre_wp_count_posts skips the cache and statement, gains the missing statuses as 0, and is
    // still filtered (count-pre-filter).
    let f = fixture();
    on(&f, "pre_wp_count_posts", |_| {
        to_hook_value(&PhpValue::Object {
            class: "stdClass".into(),
            properties: vec![(PhpKey::Str(b"publish".to_vec()), PhpValue::Int(42))],
        })
    });
    record(&f, "wp_count_posts");
    let out = f.api.count_posts(&post, "").unwrap();
    assert_eq!(count_of(&out, "publish"), PhpValue::Int(42));
    assert_eq!(count_of(&out, "trash"), PhpValue::Int(0));
    assert_eq!(fired(&f), ["pre_wp_count_posts", "wp_count_posts"]);
    assert!(calls(&f).is_empty());
    assert_eq!(cached(&f, hs("posts-post"), "counts"), None);

    // A cached count from before a status was registered gains it as 0 (count-new-status).
    let f = fixture();
    f.cache
        .set(
            &hs("posts-post"),
            to_hook_value(&PhpValue::Object {
                class: "stdClass".into(),
                properties: vec![(PhpKey::Str(b"publish".to_vec()), s("9"))],
            }),
            &group("counts"),
            0,
        )
        .unwrap();
    let out = f.api.count_posts(&post, "").unwrap();
    assert_eq!(count_of(&out, "publish"), s("9"));
    assert_eq!(count_of(&out, "inherit"), PhpValue::Int(0));
    assert!(calls(&f).is_empty());
}

// ---- the post caches ----

#[test]
fn clean_post_cache_fires_actions_and_bumps_last_changed() {
    let f = fixture();
    assert_eq!(f.api.all_page_ids().unwrap(), [PostId(2), PostId(3)]);
    assert_eq!(
        cached(&f, hs("all_page_ids"), "posts"),
        Some(PhpValue::Array(vec![
            (PhpKey::Int(0), s("2")),
            (PhpKey::Int(1), s("3"))
        ]))
    );
    f.api.get(PostRef::Id(PostId(2)), Filter::Raw).unwrap();
    f.api.prime_parent_caches(&[PostId(2)]).unwrap();
    f.metadata
        .add(
            &MetaType::new("post").unwrap(),
            ObjectId(2),
            &MetaKey::from("k"),
            s("v"),
            false,
        )
        .unwrap();
    f.metadata
        .get(&MetaType::new("post").unwrap(), ObjectId(2), None, false)
        .unwrap();
    assert!(cached(&f, HookValue::Int(2), "post_meta").is_some());
    assert_eq!(
        cached(&f, hs("post_parent:2"), "posts"),
        Some(PhpValue::Int(0))
    );
    record(&f, "clean_post_cache");
    record(&f, "clean_page_cache");
    record(&f, "wp_cache_set_last_changed");

    f.api.clean_cache(PostId(2)).unwrap();
    assert_eq!(
        fired(&f),
        [
            "clean_post_cache",
            "clean_page_cache",
            "wp_cache_set_last_changed"
        ]
    );
    // ( $post->ID, $post ) with the WP_Post as recorded (cache-clean-page), then ( $post->ID ).
    let args = args_of(&f, "clean_post_cache");
    assert_eq!(args[0], PhpValue::Int(2));
    assert!(matches!(&args[1], PhpValue::Object { class, .. } if class == "WP_Post"));
    assert_eq!(property(&args[1], "filter"), Some(&s("raw")));
    assert_eq!(args_of(&f, "clean_page_cache"), [PhpValue::Int(2)]);
    assert_eq!(
        args_of(&f, "wp_cache_set_last_changed"),
        [
            s("posts"),
            s("0.00000000 1700000001"),
            PhpValue::Bool(false)
        ]
    );
    for (key, group_name) in [
        (HookValue::Int(2), "posts"),
        (hs("post_parent:2"), "posts"),
        (HookValue::Int(2), "post_meta"),
        (hs("all_page_ids"), "posts"),
    ] {
        assert_eq!(
            cached(&f, key.clone(), group_name),
            None,
            "{key:?} in {group_name}"
        );
    }
    assert_eq!(
        cached(&f, hs("last_changed"), "posts"),
        Some(s("0.00000000 1700000001"))
    );
    assert_eq!(*f.terms.0.borrow(), ["clean(2;page)"]);

    // A post is not a page: no clean_page_cache, all_page_ids stays; last_changed moves again.
    f.log.borrow_mut().clear();
    f.api.all_page_ids().unwrap();
    f.api.clean_cache(PostId(1)).unwrap();
    assert_eq!(fired(&f), ["clean_post_cache", "wp_cache_set_last_changed"]);
    assert!(cached(&f, hs("all_page_ids"), "posts").is_some());
    assert_eq!(
        cached(&f, hs("last_changed"), "posts"),
        Some(s("0.00000000 1700000002"))
    );

    // Suspended invalidation and a missing post do nothing.
    f.log.borrow_mut().clear();
    f.suspend.0.set(true);
    f.api.clean_cache(PostId(1)).unwrap();
    f.suspend.0.set(false);
    f.api.clean_cache(PostId(999)).unwrap();
    assert!(fired(&f).is_empty());
}

#[test]
fn prime_skips_cached_ids() {
    let f = fixture();
    f.api.get(PostRef::Id(PostId(1)), Filter::Raw).unwrap();
    f.calls.borrow_mut().clear();
    f.api
        .prime_caches(&[PostId(1), PostId(2), PostId(3), PostId(2)], false, false)
        .unwrap();
    assert_eq!(calls(&f), ["find_many(2,3)"]);
    assert_eq!(
        cached(&f, HookValue::Int(3), "posts"),
        Some(PostEntry::to_entry(&post(
            3, "page", "team", 2, "publish", 1
        )))
    );
    f.calls.borrow_mut().clear();
    f.api
        .prime_caches(&[PostId(1), PostId(2), PostId(3)], false, false)
        .unwrap();
    assert!(calls(&f).is_empty());
    assert!(f.terms.0.borrow().is_empty());

    // With meta, update_postmeta_cache() for every id given; with terms, the distinct types, false for no post.
    f.metadata
        .add(
            &MetaType::new("post").unwrap(),
            ObjectId(1),
            &MetaKey::from("k"),
            s("v"),
            false,
        )
        .unwrap();
    f.api
        .prime_caches(&[PostId(1), PostId(2), PostId(999)], true, true)
        .unwrap();
    assert!(cached(&f, HookValue::Int(1), "post_meta").is_some());
    assert!(cached(&f, HookValue::Int(999), "post_meta").is_some());
    assert_eq!(*f.terms.0.borrow(), ["update(1,2,999;post,page,)"]);

    // Parent ids: only the missing keys are read, each cached as an int.
    f.calls.borrow_mut().clear();
    f.api
        .prime_parent_caches(&[PostId(3), PostId(3), PostId(1)])
        .unwrap();
    f.api.prime_parent_caches(&[PostId(3), PostId(9)]).unwrap();
    assert_eq!(calls(&f), ["parent_ids(3,1)", "parent_ids(9)"]);
    assert_eq!(
        cached(&f, hs("post_parent:3"), "posts"),
        Some(PhpValue::Int(2))
    );
}

#[test]
fn hook_error_stops_before_cache_write() {
    let f = fixture();
    let payload = failing(&f, "sanitize_title");
    let page = PostTypeArg::One(PostTypeName::new("page"));
    same_payload(f.api.page_by_path("about", &page).unwrap_err(), &payload);
    let hash: String = <md5::Md5 as md5::Digest>::digest(b"abouts:4:\"page\";")
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    assert_eq!(
        cached(&f, hs(&format!("get_page_by_path:{hash}")), "post-queries"),
        None
    );
    assert!(!calls(&f).contains(&"pages_by_names".to_string()));

    let payload = failing(&f, "pre_wp_count_posts");
    same_payload(
        f.api
            .count_posts(&PostTypeName::new("post"), "")
            .unwrap_err(),
        &payload,
    );
    assert_eq!(cached(&f, hs("posts-post"), "counts"), None);
    assert!(calls(&f).is_empty());

    // A failing clean_post_cache callback stops before clean_page_cache and last_changed.
    // get_page_by_path() read last_changed before its filter failed; the failing clean leaves it alone.
    let before = cached(&f, hs("last_changed"), "posts");
    assert!(before.is_some());
    let payload = failing(&f, "clean_post_cache");
    record(&f, "clean_page_cache");
    same_payload(f.api.clean_cache(PostId(2)).unwrap_err(), &payload);
    assert!(fired(&f).is_empty());
    assert_eq!(cached(&f, hs("last_changed"), "posts"), before);

    // get_post_status' filter error reaches the caller.
    let payload = failing(&f, "get_post_status");
    same_payload(f.api.status(PostRef::Id(PostId(1))).unwrap_err(), &payload);
}

#[test]
fn read_hooks_lists_get_post_metadata_free_path() {
    let names = |read| -> Vec<String> {
        read_hooks(read)
            .iter()
            .map(|n| match n.value() {
                HookValue::Str(s) => s.clone(),
                other => panic!("{other:?}"),
            })
            .collect()
    };
    // get_post() fires no hook and reads no metadata, so it is native whenever the cache and table are.
    assert!(names(PostRead::Get).is_empty());
    assert!(names(PostRead::PostType).is_empty());
    assert!(names(PostRead::Ancestors).is_empty());
    assert!(
        names(PostRead::Field {
            name: b"post_title",
            context: "raw"
        })
        .is_empty()
    );
    assert_eq!(
        names(PostRead::Field {
            name: b"post_title",
            context: "display"
        }),
        ["post_title"]
    );
    assert_eq!(
        names(PostRead::Field {
            name: b"post_content",
            context: "edit"
        }),
        [
            "edit_post_content",
            "content_edit_pre",
            "user_can_richedit",
            "format_to_edit"
        ]
    );
    // A meta key reads post meta.
    assert_eq!(
        names(PostRead::Field {
            name: b"color",
            context: "raw"
        }),
        [
            "get_post_metadata",
            "update_post_metadata_cache",
            "default_post_metadata"
        ]
    );
    // page_template reads _wp_page_template, so a cold post_meta entry runs update_post_metadata_cache.
    assert_eq!(
        names(PostRead::Field {
            name: b"page_template",
            context: "raw"
        }),
        [
            "get_post_metadata",
            "update_post_metadata_cache",
            "default_post_metadata"
        ]
    );
    assert_eq!(
        names(PostRead::UpdatePostParentCaches),
        ["update_post_metadata_cache"]
    );
    assert!(names(PostRead::UpdatePostCaches { meta: false }).is_empty());
    assert_eq!(
        names(PostRead::Status),
        [
            "get_post_metadata",
            "update_post_metadata_cache",
            "default_post_metadata",
            "get_post_status"
        ]
    );
    assert_eq!(
        names(PostRead::CountPosts),
        ["pre_wp_count_posts", "wp_count_posts"]
    );
    assert_eq!(
        names(PostRead::CleanCache),
        [
            "clean_post_cache",
            "clean_page_cache",
            "wp_cache_set_last_changed"
        ]
    );
    assert_eq!(
        names(PostRead::PrimeCaches { meta: true }),
        ["update_post_metadata_cache"]
    );
}

// ---- the readers beside get_post ----

#[test]
fn field_reads_columns_magic_and_meta() {
    let f = fixture();
    let one = PostRef::Id(PostId(1));
    assert_eq!(
        f.api.field("post_title", one, Filter::Raw).unwrap(),
        s("Title 1")
    );
    assert_eq!(
        f.api.field("ID", one, Filter::Display).unwrap(),
        PhpValue::Int(1)
    );
    assert_eq!(f.api.field("nope", one, Filter::Display).unwrap(), s(""));
    assert_eq!(
        f.api
            .field("post_title", PostRef::Id(PostId(999)), Filter::Display)
            .unwrap(),
        s("")
    );
    assert_eq!(
        f.api
            .field("ancestors", PostRef::Id(PostId(3)), Filter::Display)
            .unwrap(),
        PhpValue::Array(vec![(PhpKey::Int(0), PhpValue::Int(2))])
    );
    assert_eq!(
        f.api.field("tags_input", one, Filter::Raw).unwrap(),
        s("post_tag.name")
    );
    let post_meta = MetaType::new("post").unwrap();
    f.metadata
        .add(
            &post_meta,
            ObjectId(1),
            &MetaKey::from("color"),
            s("blue"),
            false,
        )
        .unwrap();
    f.metadata
        .add(
            &post_meta,
            ObjectId(1),
            &MetaKey::from("_wp_page_template"),
            s("tpl.php"),
            false,
        )
        .unwrap();
    record(&f, "post_color");
    assert_eq!(
        f.api.field("color", one, Filter::Display).unwrap(),
        s("blue")
    );
    assert_eq!(
        args_of(&f, "post_color"),
        [s("blue"), PhpValue::Int(1), s("display")]
    );
    assert_eq!(
        f.api.field("page_template", one, Filter::Raw).unwrap(),
        s("tpl.php")
    );
}

#[test]
fn status_follows_a_trashed_parent() {
    let f = fixture();
    let meta = MetaType::new("post").unwrap();
    // Trash the parent of attachment 9 (post 1), remembering it was published as "private".
    let mut trashed = post(1, "post", "hello-world", 0, "trash", 1);
    trashed.title = b"Trashed".to_vec();
    f.cache
        .set(
            &HookValue::Int(1),
            to_hook_value(&PostEntry::to_entry(&trashed)),
            &group("posts"),
            0,
        )
        .unwrap();
    assert_eq!(
        f.api
            .status(PostRef::Id(PostId(9)))
            .unwrap()
            .unwrap()
            .as_str(),
        "publish"
    );
    f.metadata
        .add(
            &meta,
            ObjectId(1),
            &MetaKey::from("_wp_trash_meta_status"),
            s("private"),
            false,
        )
        .unwrap();
    record(&f, "get_post_status");
    assert_eq!(
        f.api
            .status(PostRef::Id(PostId(9)))
            .unwrap()
            .unwrap()
            .as_str(),
        "private"
    );
    // The parent's status runs once for the trash check, then the attachment's own filter.
    assert_eq!(fired(&f), ["get_post_status", "get_post_status"]);
    assert_eq!(f.api.status(PostRef::Id(PostId(999))).unwrap(), None);
}

#[test]
fn last_post_times_cache_and_compare() {
    let f = fixture();
    let any = PostTypeName::new("any");
    assert_eq!(
        f.api.last_post_date("GMT", &any).unwrap(),
        s("2026-01-03 08:00:00")
    );
    assert_eq!(
        cached(&f, hs("lastpostdate:gmt"), "timeinfo"),
        Some(s("2026-01-03 08:00:00"))
    );
    assert_eq!(
        f.api.last_post_date("gmt", &any).unwrap(),
        s("2026-01-03 08:00:00")
    );
    assert_eq!(calls(&f), ["last_post_time"]);
    // An unknown timezone sends nothing and is false.
    assert_eq!(
        f.api.last_post_date("nope", &any).unwrap(),
        PhpValue::Bool(false)
    );
    assert_eq!(calls(&f), ["last_post_time"]);
    // A cached modified time older than the date is raised to it (last-modified-older-than-date).
    f.cache
        .set(
            &hs("lastpostmodified:gmt"),
            hs("2000-01-01 00:00:00"),
            &group("timeinfo"),
            0,
        )
        .unwrap();
    assert_eq!(
        f.api.last_post_modified("gmt", &any).unwrap(),
        s("2026-01-03 08:00:00")
    );
    // The key carries sanitize_key( $post_type ).
    f.api
        .last_post_date("blog", &PostTypeName::new("Page"))
        .unwrap();
    assert_eq!(
        cached(&f, hs("lastpostdate:blog:page"), "timeinfo"),
        Some(s("2026-01-03 10:00:00"))
    );
}

#[test]
fn handlers_answer_through_the_buses() {
    let f = fixture();
    let container = Rc::new(Container::new());
    register_posts_handlers(&container, f.api.clone());
    assert!(container.has(<GetPost as Query>::KEY));
    assert!(container.has(<WpCountPosts as Query>::KEY));
    assert!(container.has(<CleanPostCache as Command>::KEY));
    assert!(container.has(<PrimePostCaches as Command>::KEY));
    assert!(container.has(<UpdatePostCaches as Command>::KEY));
    assert!(container.has(<UpdatePostParentCaches as Command>::KEY));
    assert_eq!(
        <GetPost as Query>::KEY,
        "SpeedySpec\\WpPosts\\GetPostHandler"
    );
    let bus = speedyspec_cqrs::QueryBus::new(container.clone());
    let read = bus
        .ask(GetPost {
            post: PostRef::Id(PostId(2)),
        })
        .unwrap()
        .unwrap();
    assert_eq!(read.unwrap().id, PostId(2));
}

// ---- fix round 1 ----

/// The `posts` and `post_meta` entries a recorded step's state holds, by id.
fn recorded_group(step: &serde_json::Value, group_name: &str) -> Vec<(PhpKey, PhpValue)> {
    let state = step["state"]["array"].as_array().unwrap();
    let Some(pair) = state
        .iter()
        .find(|pair| pair[0].as_str() == Some(&format!("cache:{group_name}")))
    else {
        return Vec::new();
    };
    let PhpValue::Array(entries) = support::decode(&pair[1]).unwrap() else {
        panic!("a group is an array");
    };
    entries
}

#[test]
fn update_post_parent_caches_replays_recording() {
    let (name, _, steps) = support::scenarios("cache-update-parent-caches")
        .into_iter()
        .next()
        .unwrap();
    // The step after update_post_parent_caches( [ $p3, $p4, $p9 ] ) holds every post involved, and post 1's meta.
    let after = &steps[6];
    let state = after["state"]["array"].as_array().unwrap();
    let posts_pair = state
        .iter()
        .find(|pair| pair[0].as_str() == Some("cache:posts"))
        .unwrap();
    let recorded_posts: Vec<(i64, PhpValue)> = posts_pair[1]["array"]
        .as_array()
        .unwrap()
        .iter()
        .map(|pair| (pair[0].as_i64().unwrap(), support::decode_kept(&pair[1])))
        .collect();
    let rows: Vec<Post> = recorded_posts
        .iter()
        .map(|(_, entry)| PostEntry::from_entry(entry).unwrap())
        .collect();
    let f = fixture_with(rows);
    let post_meta = MetaType::new("post").unwrap();
    for (id, entry) in recorded_group(after, "post_meta") {
        let PhpKey::Int(id) = id else { panic!("an id") };
        let PhpValue::Array(keys) = entry else {
            panic!("a meta entry")
        };
        for (key, values) in keys {
            let PhpKey::Str(key) = key else {
                panic!("a key")
            };
            let PhpValue::Array(values) = values else {
                panic!("values")
            };
            for (_, value) in values {
                f.metadata
                    .add(
                        &post_meta,
                        ObjectId(id as u64),
                        &MetaKey::new(key.clone()),
                        value,
                        false,
                    )
                    .unwrap();
            }
        }
    }

    // get_post( 3 ), ( 4 ), ( 9 ); then the parents 1, 2 and 3 leave the cache.
    let read = |id| {
        f.api
            .get(PostRef::Id(PostId(id)), Filter::Raw)
            .unwrap()
            .unwrap()
    };
    let posts = [read(3), read(4), read(9)];
    for id in [1, 2, 3] {
        f.cache
            .delete(&HookValue::Int(id), &group("posts"))
            .unwrap();
    }
    f.calls.borrow_mut().clear();
    f.api.update_post_parent_caches(&posts).unwrap();
    // One posts statement for the parents (2, 3, 1 in order), and their meta (one update_meta_cache).
    assert_eq!(calls(&f), ["find_many(2,3,1)"], "{name}");
    for (id, entry) in &recorded_posts {
        // The repository's insert, like wp_insert_post(), never writes comment_count, so the seeded rows hold 0.
        let mut entry = entry.clone();
        if let PhpValue::Object { properties, .. } = &mut entry {
            speedyspec_php_serialize::semantics::set(properties, "comment_count", s("0"));
        }
        let entry = &entry;
        assert_eq!(
            cached(&f, HookValue::Int(*id), "posts").as_ref(),
            Some(entry),
            "{name}: post {id}"
        );
    }
    for (id, entry) in recorded_group(after, "post_meta") {
        let PhpKey::Int(id) = id else { panic!("an id") };
        assert_eq!(
            cached(&f, HookValue::Int(id), "post_meta"),
            Some(entry),
            "{name}: meta {id}"
        );
    }
    assert!(
        f.terms.0.borrow().is_empty(),
        "no term cache: _prime_post_caches( $ids, false )"
    );

    // update_post_parent_caches( array() ): nothing.
    f.calls.borrow_mut().clear();
    f.api.update_post_parent_caches(&[]).unwrap();
    assert!(calls(&f).is_empty());
}

#[test]
fn update_post_caches_caches_posts_terms_and_meta() {
    let f = fixture();
    let p1 = post(1, "post", "hello-world", 0, "publish", 1);
    let p2 = post(2, "page", "about", 0, "publish", 1);
    let posts = [p1.clone(), p2.clone(), p1.clone()];
    // A falsy type is 'any': the posts' own types, array_unique()d; every id, repeats kept.
    f.api
        .update_post_caches(&posts, &s(""), true, true)
        .unwrap();
    assert_eq!(*f.terms.0.borrow(), ["update(1,2,1;post,page)"]);
    assert_eq!(
        cached(&f, HookValue::Int(2), "posts"),
        Some(PostEntry::to_entry(&p2))
    );
    assert!(cached(&f, HookValue::Int(1), "post_meta").is_some());
    assert!(cached(&f, HookValue::Int(2), "post_meta").is_some());
    assert!(calls(&f).is_empty(), "the posts are given, not read");

    // A type, or an array of them, is used as given; no terms or meta when not asked; no posts, nothing.
    f.terms.0.borrow_mut().clear();
    f.api
        .update_post_caches(std::slice::from_ref(&p1), &s("page"), true, false)
        .unwrap();
    f.api
        .update_post_caches(
            std::slice::from_ref(&p1),
            &PhpValue::Array(vec![(PhpKey::Int(0), s("a")), (PhpKey::Int(1), s("b"))]),
            true,
            false,
        )
        .unwrap();
    f.api
        .update_post_caches(std::slice::from_ref(&p1), &s("any"), false, false)
        .unwrap();
    f.api
        .update_post_caches(&[], &s("any"), true, true)
        .unwrap();
    assert_eq!(*f.terms.0.borrow(), ["update(1;page)", "update(1;a,b)"]);

    // An entry already cached stays (wp_cache_add_multiple).
    let mut changed = p1.clone();
    changed.title = b"Changed".to_vec();
    f.api
        .update_post_caches(&[changed], &s("post"), false, false)
        .unwrap();
    assert_eq!(
        cached(&f, HookValue::Int(1), "posts"),
        Some(PostEntry::to_entry(&p1))
    );
}

#[test]
fn negative_cached_page_id_is_null_not_the_global() {
    let f = fixture();
    *f.global.0.borrow_mut() = Some(PhpValue::Int(1));
    let page = PostTypeArg::One(PostTypeName::new("page"));
    let salt = f.api.wp_cache_get_last_changed("posts").unwrap();
    let hash: String = <md5::Md5 as md5::Digest>::digest(b"abouts:4:\"page\";")
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    let entry = |data: PhpValue| {
        to_hook_value(&PhpValue::Array(vec![
            (PhpKey::Str(b"data".to_vec()), data),
            (PhpKey::Str(b"salt".to_vec()), salt.clone()),
        ]))
    };
    let key = hs(&format!("get_page_by_path:{hash}"));
    // get_post( -1 ) is null: -1 is not empty, and get_instance() rejects it.
    f.cache
        .set(&key, entry(s("-1")), &group("post-queries"), 0)
        .unwrap();
    assert_eq!(f.api.page_by_path("about", &page).unwrap(), None);
    // get_post( (int) 'abc' ) is get_post( 0 ), which reads the global $post, as WordPress does.
    f.cache
        .set(&key, entry(s("abc")), &group("post-queries"), 0)
        .unwrap();
    assert_eq!(
        f.api.page_by_path("about", &page).unwrap().unwrap().id,
        PostId(1)
    );
    assert!(calls(&f).iter().all(|c| c != "pages_by_names"));
}

#[test]
fn entry_with_any_set_id_is_used() {
    let f = fixture();
    // WordPress only asks isset( $_post->ID ): "abc" is used (as ID 0) with no query.
    let entry = PhpValue::Object {
        class: "stdClass".into(),
        properties: vec![
            (PhpKey::Str(b"ID".to_vec()), s("abc")),
            (PhpKey::Str(b"post_title".to_vec()), s("Odd")),
            (PhpKey::Str(b"filter".to_vec()), s("raw")),
        ],
    };
    f.cache
        .set(
            &HookValue::Int(5),
            to_hook_value(&entry),
            &group("posts"),
            0,
        )
        .unwrap();
    let read = f
        .api
        .get(PostRef::Id(PostId(5)), Filter::Raw)
        .unwrap()
        .unwrap();
    assert_eq!(read.title, b"Odd");
    assert_eq!(read.id, PostId(0));
    assert!(calls(&f).is_empty());
    assert_eq!(PostEntry::from_entry(&entry).unwrap().id, PostId(0));
}

#[test]
fn null_property_is_not_a_meta_lookup() {
    let f = fixture();
    let post_meta = MetaType::new("post").unwrap();
    f.metadata
        .add(
            &post_meta,
            ObjectId(1),
            &MetaKey::from("post_title"),
            s("from meta"),
            false,
        )
        .unwrap();
    // A raw object whose post_title is null: the property is accessible, so isset() is false with no __isset().
    *f.global.0.borrow_mut() = Some(PhpValue::Object {
        class: "stdClass".into(),
        properties: vec![
            (PhpKey::Str(b"ID".to_vec()), PhpValue::Int(1)),
            (PhpKey::Str(b"post_title".to_vec()), PhpValue::Null),
            (PhpKey::Str(b"filter".to_vec()), s("raw")),
        ],
    });
    record(&f, "get_post_metadata");
    assert_eq!(
        f.api
            .field("post_title", PostRef::Current, Filter::Raw)
            .unwrap(),
        s("")
    );
    assert!(fired(&f).is_empty());
}

#[test]
fn update_post_cache_objects_key_string_ids_as_ints() {
    let f = fixture();
    let object = PhpValue::Object {
        class: "stdClass".into(),
        properties: vec![
            (PhpKey::Str(b"ID".to_vec()), s("5")),
            (PhpKey::Str(b"post_title".to_vec()), s("Keyed")),
            (PhpKey::Str(b"filter".to_vec()), s("raw")),
        ],
    };
    f.api
        .update_post_cache_objects(vec![object.clone()])
        .unwrap();
    assert_eq!(cached(&f, HookValue::Int(5), "posts"), Some(object));
    assert_eq!(
        f.api
            .get(PostRef::Id(PostId(5)), Filter::Raw)
            .unwrap()
            .unwrap()
            .title,
        b"Keyed"
    );
    assert!(calls(&f).is_empty());
}

/// No option exists (`get_option()` answers false).
struct NoOptions;

impl Options for NoOptions {
    fn get_option(
        &self,
        _name: &str,
        default: Option<HookValue>,
    ) -> Result<HookValue, OptionsError> {
        Ok(default.unwrap_or(HookValue::Bool(false)))
    }

    fn add_option(
        &self,
        _name: &str,
        _value: HookValue,
        _deprecated: HookValue,
        _autoload: HookValue,
    ) -> Result<bool, OptionsError> {
        Ok(false)
    }

    fn update_option(
        &self,
        _name: &str,
        _value: HookValue,
        _autoload: HookValue,
    ) -> Result<bool, OptionsError> {
        Ok(false)
    }

    fn delete_option(&self, _name: &str) -> Result<bool, OptionsError> {
        Ok(false)
    }
}

/// A warm read by id lends the cached entry (PostObject::Entry), the very handle the cache holds; the first read,
/// a miss, built the object; an entry PHP shaped differently is copied (PostObject::Object).
#[test]
fn warm_read_lends_the_cached_entry() {
    let f = fixture();
    let first = f.api.post_object(PostRef::Id(PostId(1))).unwrap().unwrap();
    assert!(matches!(first, PostObject::Object(_)));
    let warm = f.api.post_object(PostRef::Id(PostId(1))).unwrap().unwrap();
    let PostObject::Entry(HookValue::Opaque(lent)) = &warm else {
        panic!("not lent: {warm:?}");
    };
    let held = f
        .cache
        .get_with(&HookValue::Int(1), &group("posts"), false, |v| v.cloned())
        .unwrap();
    let Some(HookValue::Opaque(held)) = held else {
        panic!("no entry");
    };
    assert!(Rc::ptr_eq(lent, &held));
    // Lent or copied, the object is the same.
    assert_eq!(
        warm.into_value().unwrap(),
        f.api
            .get_post_object(PostRef::Id(PostId(1)))
            .unwrap()
            .unwrap()
    );
    let mut entry = PostEntry::raw_properties(&post(1, "post", "hello-world", 0, "publish", 1));
    entry.push((PhpKey::Str(b"extra".to_vec()), s("x")));
    f.cache
        .set(
            &HookValue::Int(1),
            to_hook_value(&PhpValue::Object {
                class: "stdClass".into(),
                properties: entry,
            }),
            &group("posts"),
            0,
        )
        .unwrap();
    assert!(matches!(
        f.api.post_object(PostRef::Id(PostId(1))).unwrap().unwrap(),
        PostObject::Object(_)
    ));
}

/// The uploads directory `wp_get_upload_dir()` reports: in error until a test sets one.
struct FakeUploads(RefCell<speedyspec_wp_posts_contracts::UploadDir>);
impl Default for FakeUploads {
    fn default() -> Self {
        FakeUploads(RefCell::new(speedyspec_wp_posts_contracts::UploadDir {
            error: true,
            ..Default::default()
        }))
    }
}
impl FakeUploads {
    fn at(&self, basedir: &str) {
        *self.0.borrow_mut() = speedyspec_wp_posts_contracts::UploadDir {
            basedir: basedir.as_bytes().to_vec(),
            baseurl: b"http://example.org/wp-content/uploads".to_vec(),
            error: false,
        };
    }
}
impl speedyspec_wp_posts_contracts::Uploads for FakeUploads {
    fn delete_file_from_directory(&self, _: &[u8], _: &[u8]) -> Result<bool, PostError> {
        panic!("no file is deleted here")
    }
    fn clean_dirsize_cache(&self, _: &[u8]) -> Result<(), PostError> {
        panic!("no directory size is cleaned here")
    }
    fn attachment_image(&self, _: i64, _: &PhpValue) -> Result<bool, PostError> {
        Ok(false)
    }
    fn thumbnail_shared(&self, _: &[u8], _: PostId) -> Result<bool, PostError> {
        Ok(false)
    }
    fn upload_dir(&self) -> Result<speedyspec_wp_posts_contracts::UploadDir, PostError> {
        Ok(self.0.borrow().clone())
    }
    fn path_join(&self, base: &[u8], path: &[u8]) -> Result<Vec<u8>, PostError> {
        Ok(if path.starts_with(b"/") {
            path.to_vec()
        } else {
            [base, b"/", path].concat()
        })
    }
    /// `wp_check_filetype()`'s extension over a short allowed list.
    fn file_extension(&self, file: &[u8]) -> Result<Option<Vec<u8>>, PostError> {
        let ext = file
            .rsplit(|b| *b == b'.')
            .next()
            .unwrap_or_default()
            .to_ascii_lowercase();
        Ok([&b"jpg"[..], b"png", b"mp3", b"mp4", b"psd", b"pdf"]
            .contains(&ext.as_slice())
            .then_some(ext))
    }
    fn audio_extensions(&self) -> Result<PhpValue, PostError> {
        Ok(PhpValue::Array(vec![(PhpKey::Int(0), s("mp3"))]))
    }
    fn video_extensions(&self) -> Result<PhpValue, PostError> {
        Ok(PhpValue::Array(vec![(PhpKey::Int(0), s("mp4"))]))
    }
    fn attachment_image_url(
        &self,
        attachment: i64,
        size: &PhpValue,
    ) -> Result<PhpValue, PostError> {
        Ok(match (attachment, size) {
            (10, PhpValue::Str(size)) if size == b"thumbnail" => {
                s("http://example.org/thumb-150x150.jpg")
            }
            _ => PhpValue::Bool(false),
        })
    }
}

/// The site functions: `http://example.org`, SSL and the admin as set, `set_url_scheme()` to `https` under SSL.
#[derive(Default)]
struct FakeSite {
    ssl: Cell<bool>,
    admin: Cell<bool>,
    pagenow: RefCell<Option<Vec<u8>>>,
    includes_calls: Cell<u32>,
    url_ids: RefCell<Vec<(Vec<u8>, u64)>>,
}
impl speedyspec_wp_posts_contracts::SiteUrls for FakeSite {
    fn is_ssl(&self) -> Result<bool, PostError> {
        Ok(self.ssl.get())
    }
    fn is_admin(&self) -> Result<bool, PostError> {
        Ok(self.admin.get())
    }
    fn is_multisite(&self) -> Result<bool, PostError> {
        Ok(false)
    }
    fn pagenow(&self) -> Result<Option<Vec<u8>>, PostError> {
        Ok(self.pagenow.borrow().clone())
    }
    fn set_url_scheme(&self, url: &PhpValue) -> Result<PhpValue, PostError> {
        let PhpValue::Str(url) = url else {
            return Ok(url.clone());
        };
        Ok(PhpValue::Str(match url.strip_prefix(b"http://") {
            Some(rest) if self.ssl.get() => [&b"https://"[..], rest].concat(),
            _ => url.clone(),
        }))
    }
    fn home_url(&self, path: &[u8]) -> Result<Vec<u8>, PostError> {
        Ok([&b"http://example.org"[..], path].concat())
    }
    fn includes_url(&self, path: &[u8]) -> Result<Vec<u8>, PostError> {
        self.includes_calls.set(self.includes_calls.get() + 1);
        Ok([&b"http://example.org/wp-includes/"[..], path].concat())
    }
    fn url_to_postid(&self, url: &[u8]) -> Result<u64, PostError> {
        Ok(self
            .url_ids
            .borrow()
            .iter()
            .find(|(u, _)| u == url)
            .map_or(0, |(_, id)| *id))
    }
    fn the_guid(&self, post: PostId) -> Result<PhpValue, PostError> {
        Ok(s(&format!("http://example.org/?attachment_id={}", post.0)))
    }
    fn add_query_arg(&self, _: &str, _: &[u8], url: &[u8]) -> Result<Vec<u8>, PostError> {
        Ok(url.to_vec())
    }
    fn remove_query_arg(&self, _: &str, url: &[u8]) -> Result<Vec<u8>, PostError> {
        Ok(url.to_vec())
    }
}

/// An icon directory held in memory: `/w/images/media` with the stock names, and `wp_match_mime_types()` as exact
/// or `type/`-prefix matches.
/// An icon directory and the files it holds.
type IconDir = (Vec<u8>, Vec<Vec<u8>>);

#[derive(Default)]
struct FakeIcons {
    extra: RefCell<Vec<IconDir>>,
}
impl speedyspec_wp_posts::MediaIcons for FakeIcons {
    fn default_dir(&self) -> Vec<u8> {
        b"/w/images/media".to_vec()
    }
    fn list(&self, dir: &[u8]) -> Option<Vec<Vec<u8>>> {
        if dir == b"/w/images/media" {
            return Some(
                [
                    ".",
                    "..",
                    "default.svg",
                    "default.png",
                    "video.svg",
                    "video.png",
                    "audio.svg",
                    "archive.svg",
                ]
                .iter()
                .map(|n| n.as_bytes().to_vec())
                .collect(),
            );
        }
        self.extra
            .borrow()
            .iter()
            .find(|(d, _)| d == dir)
            .map(|(_, e)| e.clone())
    }
    fn is_dir(&self, path: &[u8]) -> bool {
        self.extra.borrow().iter().any(|(d, _)| d == path)
    }
    fn match_mime_types(
        &self,
        wildcard: &PhpValue,
        real: &PhpValue,
    ) -> Result<PhpValue, PostError> {
        let list = |v: &PhpValue| match v {
            PhpValue::Array(items) => items.iter().map(|(_, v)| v.clone()).collect::<Vec<_>>(),
            _ => Vec::new(),
        };
        let mut out = Vec::new();
        for wild in list(wildcard) {
            let PhpValue::Str(w) = &wild else { continue };
            let hits: Vec<PhpValue> = list(real)
                .into_iter()
                .filter(|r| matches!(r, PhpValue::Str(r) if r == w || r.starts_with(&[w.as_slice(), b"/"].concat())))
                .collect();
            if !hits.is_empty() {
                out.push((
                    PhpKey::Str(w.clone()),
                    PhpValue::Array(
                        hits.into_iter()
                            .enumerate()
                            .map(|(i, v)| (PhpKey::Int(i as i64), v))
                            .collect(),
                    ),
                ));
            }
        }
        Ok(PhpValue::Array(out))
    }
}

fn attachment_fixture() -> Fixture {
    let mut pic = post(10, "attachment", "pic", 1, "inherit", 1);
    pic.excerpt = b"A caption".to_vec();
    fixture_with(vec![post(1, "post", "hello-world", 0, "publish", 1), pic])
}

fn set_meta(f: &Fixture, id: u64, key: &str, value: PhpValue) {
    f.metadata
        .add(
            &MetaType::new("post").unwrap(),
            ObjectId(id),
            &MetaKey::new(key.as_bytes().to_vec()),
            value,
            false,
        )
        .unwrap();
}

fn meta_of(f: &Fixture, id: u64, key: &str) -> PhpValue {
    f.metadata
        .get(
            &MetaType::new("post").unwrap(),
            ObjectId(id),
            Some(&MetaKey::new(key.as_bytes().to_vec())),
            true,
        )
        .unwrap()
}

#[test]
fn attached_file_missing_meta_is_an_empty_string() {
    let f = attachment_fixture();
    assert_eq!(
        f.api.get_attached_file(&PhpValue::Int(10), false).unwrap(),
        s("")
    );
}

#[test]
fn attached_file_absolute_kept() {
    let f = attachment_fixture();
    f.uploads.at("/u");
    set_meta(&f, 10, "_wp_attached_file", s("/abs/a.jpg"));
    assert_eq!(
        f.api.get_attached_file(&PhpValue::Int(10), false).unwrap(),
        s("/abs/a.jpg")
    );
}

#[test]
fn attached_file_joins_basedir_without_error() {
    let f = attachment_fixture();
    f.uploads.at("/u");
    set_meta(&f, 10, "_wp_attached_file", s("2026/12/a.jpg"));
    assert_eq!(
        f.api.get_attached_file(&PhpValue::Int(10), false).unwrap(),
        s("/u/2026/12/a.jpg")
    );
}

#[test]
fn attached_file_upload_dir_error_keeps_relative() {
    let f = attachment_fixture();
    set_meta(&f, 10, "_wp_attached_file", s("2026/12/a.jpg"));
    assert_eq!(
        f.api.get_attached_file(&PhpValue::Int(10), true).unwrap(),
        s("2026/12/a.jpg")
    );
}

#[test]
fn attached_file_non_numeric_id_is_false() {
    let f = attachment_fixture();
    assert_eq!(
        f.api.get_attached_file(&s("pic"), true).unwrap(),
        PhpValue::Bool(false)
    );
}

#[test]
fn update_attached_file_stores_the_relative_path() {
    let f = attachment_fixture();
    f.uploads.at("/u");
    let id = PhpValue::Int(10);
    let stored = f
        .api
        .update_attached_file(Some(PostRef::Id(PostId(10))), &id, s("/u/2026/a.jpg"))
        .unwrap();
    assert!(
        matches!(stored, PhpValue::Int(_)),
        "the new meta id, got {stored:?}"
    );
    assert_eq!(meta_of(&f, 10, "_wp_attached_file"), s("2026/a.jpg"));
    // An empty path deletes the meta.
    let deleted = f
        .api
        .update_attached_file(Some(PostRef::Id(PostId(10))), &id, s(""))
        .unwrap();
    assert_eq!(deleted, PhpValue::Bool(true));
    assert_eq!(meta_of(&f, 10, "_wp_attached_file"), s(""));
    // No post: false.
    assert_eq!(
        f.api
            .update_attached_file(Some(PostRef::Id(PostId(99))), &PhpValue::Int(99), s("x"))
            .unwrap(),
        PhpValue::Bool(false)
    );
}

#[test]
fn metadata_non_array_is_false_unless_unfiltered() {
    let f = attachment_fixture();
    set_meta(&f, 10, "_wp_attachment_metadata", s("x"));
    let id = PhpValue::Int(10);
    assert_eq!(
        f.api.wp_get_attachment_metadata(&id, false).unwrap(),
        PhpValue::Bool(false)
    );
    assert_eq!(
        f.api.wp_get_attachment_metadata(&id, true).unwrap(),
        PhpValue::Bool(false)
    );
}

#[test]
fn metadata_sizes_not_an_array_is_emptied_after_the_filter() {
    let f = attachment_fixture();
    let data = PhpValue::Array(vec![
        (PhpKey::Str(b"width".to_vec()), PhpValue::Int(5)),
        (PhpKey::Str(b"sizes".to_vec()), s("x")),
    ]);
    set_meta(&f, 10, "_wp_attachment_metadata", data.clone());
    let id = PhpValue::Int(10);
    assert_eq!(f.api.wp_get_attachment_metadata(&id, true).unwrap(), data);
    assert_eq!(
        f.api.wp_get_attachment_metadata(&id, false).unwrap(),
        PhpValue::Array(vec![
            (PhpKey::Str(b"width".to_vec()), PhpValue::Int(5)),
            (PhpKey::Str(b"sizes".to_vec()), PhpValue::Array(Vec::new())),
        ])
    );
}

#[test]
fn caption_only_for_attachments() {
    let f = attachment_fixture();
    assert_eq!(
        f.api.wp_get_attachment_caption(&PhpValue::Int(10)).unwrap(),
        s("A caption")
    );
    assert_eq!(
        f.api.wp_get_attachment_caption(&PhpValue::Int(1)).unwrap(),
        PhpValue::Bool(false)
    );
    assert_eq!(
        f.api.wp_get_attachment_caption(&PhpValue::Int(99)).unwrap(),
        PhpValue::Bool(false)
    );
}

#[test]
fn edit_root_follows_meta_and_is_deleted_everywhere() {
    let f = attachment_fixture();
    set_meta(&f, 10, "_wp_attachment_edit_root_id", s("1"));
    assert_eq!(
        f.api
            .wp_get_edit_root_attachment_id(&PhpValue::Int(10))
            .unwrap(),
        1
    );
    assert_eq!(
        f.api
            .wp_get_edit_root_attachment_id(&PhpValue::Int(1))
            .unwrap(),
        0
    );
    f.api
        .wp_delete_edit_root_attachment_id(&PhpValue::Int(1))
        .unwrap();
    assert_eq!(
        f.api
            .wp_get_edit_root_attachment_id(&PhpValue::Int(10))
            .unwrap(),
        0
    );
}

fn attachment_with_file(mime: &str, file: &str) -> Fixture {
    let mut pic = post(10, "attachment", "pic", 1, "inherit", 1);
    pic.mime_type = speedyspec_wp_posts_contracts::MimeType::from(mime);
    let f = fixture_with(vec![post(1, "post", "hello-world", 0, "publish", 1), pic]);
    f.uploads.at("/srv/wp-content/uploads");
    if !file.is_empty() {
        set_meta(&f, 10, "_wp_attached_file", s(file));
    }
    f
}

#[test]
fn url_https_front_end_matching_host() {
    let f = attachment_with_file("image/jpeg", "2026/01/a.jpg");
    f.site.ssl.set(true);
    assert_eq!(
        f.api.wp_get_attachment_url(&PhpValue::Int(10)).unwrap(),
        s("https://example.org/wp-content/uploads/2026/01/a.jpg")
    );
}

#[test]
fn url_in_admin_keeps_scheme() {
    let f = attachment_with_file("image/jpeg", "2026/01/a.jpg");
    f.site.ssl.set(true);
    f.site.admin.set(true);
    assert_eq!(
        f.api.wp_get_attachment_url(&PhpValue::Int(10)).unwrap(),
        s("http://example.org/wp-content/uploads/2026/01/a.jpg")
    );
    // Nor on the login screen.
    f.site.admin.set(false);
    *f.site.pagenow.borrow_mut() = Some(b"wp-login.php".to_vec());
    assert_eq!(
        f.api.wp_get_attachment_url(&PhpValue::Int(10)).unwrap(),
        s("http://example.org/wp-content/uploads/2026/01/a.jpg")
    );
}

#[test]
fn url_without_file_uses_guid() {
    let f = attachment_with_file("image/jpeg", "");
    assert_eq!(
        f.api.wp_get_attachment_url(&PhpValue::Int(10)).unwrap(),
        s("http://example.org/?attachment_id=10")
    );
    // An upload-dir error leaves the URL empty, so the GUID too.
    let f = attachment_with_file("image/jpeg", "2026/01/a.jpg");
    *f.uploads.0.borrow_mut() = speedyspec_wp_posts_contracts::UploadDir {
        error: true,
        ..Default::default()
    };
    assert_eq!(
        f.api.wp_get_attachment_url(&PhpValue::Int(10)).unwrap(),
        s("http://example.org/?attachment_id=10")
    );
}

#[test]
fn url_of_a_file_elsewhere_under_uploads() {
    // Absolute, under another uploads root: the relative path after `wp-content/uploads`, on the base URL.
    let f = attachment_with_file("image/jpeg", "/old/wp-content/uploads/2007/06/a.jpg");
    assert_eq!(
        f.api.wp_get_attachment_url(&PhpValue::Int(10)).unwrap(),
        s("http://example.org/wp-content/uploads/2007/06/a.jpg")
    );
}

#[test]
fn url_non_attachment_is_false() {
    let f = attachment_with_file("image/jpeg", "2026/01/a.jpg");
    assert_eq!(
        f.api.wp_get_attachment_url(&PhpValue::Int(1)).unwrap(),
        PhpValue::Bool(false)
    );
    assert_eq!(
        f.api.wp_get_attachment_url(&PhpValue::Int(404)).unwrap(),
        PhpValue::Bool(false)
    );
}

#[test]
fn url_filter_answering_empty_is_false() {
    let f = attachment_with_file("image/jpeg", "2026/01/a.jpg");
    on(&f, "wp_get_attachment_url", |_| {
        HookValue::Str(String::new())
    });
    assert_eq!(
        f.api.wp_get_attachment_url(&PhpValue::Int(10)).unwrap(),
        PhpValue::Bool(false)
    );
}

#[test]
fn thumb_url_reads_the_thumbnail_size() {
    let f = attachment_with_file("image/jpeg", "2026/01/a.jpg");
    assert_eq!(
        f.api
            .wp_get_attachment_thumb_url(&PhpValue::Int(10))
            .unwrap(),
        s("http://example.org/thumb-150x150.jpg")
    );
    assert_eq!(
        f.api
            .wp_get_attachment_thumb_url(&PhpValue::Int(1))
            .unwrap(),
        PhpValue::Bool(false)
    );
}

#[test]
fn attachment_is_image_by_extension_then_mime() {
    let at = |mime: &str, file: &str, kind: &str| {
        let f = attachment_with_file(mime, file);
        f.api
            .wp_attachment_is(&s(kind), Some(PostRef::Id(PostId(10))))
            .unwrap()
    };
    // The MIME type's prefix first.
    assert!(at("image/jpeg", "2026/01/a.weird", "image"));
    // Else the checked extension must be the type itself...
    assert!(!at("application/octet-stream", "2026/01/a.jpg", "image"));
    assert!(at("application/pdf", "2026/01/a.pdf", "pdf"));
    // ...unless the MIME type is `import`: then the image, audio and video lists.
    assert!(at("import", "2026/01/a.jpg", "image"));
    assert!(at("import", "2026/01/a.mp3", "audio"));
    assert!(at("import", "2026/01/a.mp4", "video"));
    assert!(!at("import", "2026/01/a.psd", "image"));
    // No file, no answer.
    assert!(!at("image/jpeg", "", "image"));
    // Not a post.
    let f = attachment_with_file("image/jpeg", "2026/01/a.jpg");
    assert!(
        !f.api
            .wp_attachment_is(&s("image"), Some(PostRef::Id(PostId(404))))
            .unwrap()
    );
    assert!(!f.api.wp_attachment_is(&s("image"), None).unwrap());
}

#[test]
fn original_image_beside_the_scaled_copy() {
    let f = attachment_with_file("image/jpeg", "2026/01/a-scaled.jpg");
    set_meta(
        &f,
        10,
        "_wp_attachment_metadata",
        PhpValue::Array(vec![(PhpKey::Str(b"original_image".to_vec()), s("a.jpg"))]),
    );
    let post = Some(PostRef::Id(PostId(10)));
    assert_eq!(
        f.api
            .wp_get_original_image_path(post, &PhpValue::Int(10), false)
            .unwrap(),
        s("/srv/wp-content/uploads/2026/01/a.jpg")
    );
    assert_eq!(
        f.api
            .wp_get_original_image_url(post, &PhpValue::Int(10))
            .unwrap(),
        s("http://example.org/wp-content/uploads/2026/01/a.jpg")
    );
}

#[test]
fn original_image_is_the_file_without_meta_and_false_for_non_images() {
    let f = attachment_with_file("image/jpeg", "2026/01/a.jpg");
    let post = Some(PostRef::Id(PostId(10)));
    assert_eq!(
        f.api
            .wp_get_original_image_path(post, &PhpValue::Int(10), false)
            .unwrap(),
        s("/srv/wp-content/uploads/2026/01/a.jpg")
    );
    let f = attachment_with_file("application/pdf", "2026/01/a.pdf");
    assert_eq!(
        f.api
            .wp_get_original_image_path(post, &PhpValue::Int(10), false)
            .unwrap(),
        PhpValue::Bool(false)
    );
    assert_eq!(
        f.api
            .wp_get_original_image_url(post, &PhpValue::Int(10))
            .unwrap(),
        PhpValue::Bool(false)
    );
}

#[test]
fn local_attachment_by_query_or_url() {
    let f = attachment_with_file("image/jpeg", "2026/01/a.jpg");
    assert!(
        !f.api
            .is_local_attachment(&s("http://elsewhere.test/?attachment_id=10"))
            .unwrap()
    );
    assert!(
        f.api
            .is_local_attachment(&s("http://example.org/?attachment_id=10"))
            .unwrap()
    );
    f.site
        .url_ids
        .borrow_mut()
        .push((b"http://example.org/pic/".to_vec(), 10));
    f.site
        .url_ids
        .borrow_mut()
        .push((b"http://example.org/hello/".to_vec(), 1));
    assert!(
        f.api
            .is_local_attachment(&s("http://example.org/pic/"))
            .unwrap()
    );
    assert!(
        !f.api
            .is_local_attachment(&s("http://example.org/hello/"))
            .unwrap()
    );
    assert!(
        !f.api
            .is_local_attachment(&s("http://example.org/none/"))
            .unwrap()
    );
}

#[test]
fn mime_type_icon_by_mime_and_by_post() {
    let f = attachment_with_file("video/mp4", "2026/01/a.mp4");
    assert_eq!(
        f.api
            .wp_mime_type_icon(&s("video/mp4"), &s(".svg"))
            .unwrap(),
        s("http://example.org/wp-includes/images/media/video.svg")
    );
    // A post id: its file's extension, then its MIME type; the png set when asked.
    let f = attachment_with_file("video/mp4", "2026/01/a.mp4");
    assert_eq!(
        f.api
            .wp_mime_type_icon(&PhpValue::Int(10), &s("png"))
            .unwrap(),
        s("http://example.org/wp-includes/images/media/video.png")
    );
    // No match: the default icon.
    let f = attachment_with_file("video/mp4", "2026/01/a.mp4");
    assert_eq!(
        f.api
            .wp_mime_type_icon(&s("application/x-unknown"), &s(".svg"))
            .unwrap(),
        s("http://example.org/wp-includes/images/media/default.svg")
    );
}

#[test]
fn mime_type_icon_static_cache_per_request() {
    // The icon list is kept (in the object cache, as 7.2 keeps it): the second call scans nothing.
    let f = attachment_with_file("video/mp4", "2026/01/a.mp4");
    f.api
        .wp_mime_type_icon(&s("video/mp4"), &s(".svg"))
        .unwrap();
    assert_eq!(f.site.includes_calls.get(), 1);
    f.api
        .wp_mime_type_icon(&s("audio/mpeg"), &s(".svg"))
        .unwrap();
    assert_eq!(f.site.includes_calls.get(), 1);
    // The per-type answer is cached too.
    assert_eq!(
        cached(&f, hs("mime_type_icon_video/mp4"), ""),
        Some(s("http://example.org/wp-includes/images/media/video.svg"))
    );
}

/// A second-level cache that keeps nothing and records each `add`'s group, key and expiry.
#[derive(Default)]
struct RecordingStore {
    adds: RefCell<Vec<(String, String, Option<std::time::Duration>)>>,
}

impl speedyspec_cache::CachingStore for RecordingStore {
    fn name(&self) -> &str {
        "recording"
    }
    fn get(&self, _: &str, _: &str) -> Result<Option<Vec<u8>>, speedyspec_cache::CacheError> {
        Ok(None)
    }
    fn get_many(
        &self,
        _: &str,
        keys: &[&str],
    ) -> Result<Vec<Option<Vec<u8>>>, speedyspec_cache::CacheError> {
        Ok(vec![None; keys.len()])
    }
    fn set(
        &self,
        _: &str,
        _: &str,
        _: &[u8],
        _: Option<std::time::Duration>,
    ) -> Result<(), speedyspec_cache::CacheError> {
        Ok(())
    }
    fn add(
        &self,
        group: &str,
        key: &str,
        _: &[u8],
        expiry: Option<std::time::Duration>,
    ) -> Result<bool, speedyspec_cache::CacheError> {
        self.adds
            .borrow_mut()
            .push((group.to_owned(), key.to_owned(), expiry));
        Ok(true)
    }
    fn replace(
        &self,
        _: &str,
        _: &str,
        _: &[u8],
        _: Option<std::time::Duration>,
    ) -> Result<bool, speedyspec_cache::CacheError> {
        Ok(false)
    }
    fn delete(&self, _: &str, _: &str) -> Result<bool, speedyspec_cache::CacheError> {
        Ok(false)
    }
    fn increment(
        &self,
        _: &str,
        _: &str,
        _: i64,
    ) -> Result<Option<i64>, speedyspec_cache::CacheError> {
        Ok(None)
    }
    fn decrement(
        &self,
        _: &str,
        _: &str,
        _: i64,
    ) -> Result<Option<i64>, speedyspec_cache::CacheError> {
        Ok(None)
    }
    fn flush(&self) -> Result<(), speedyspec_cache::CacheError> {
        Ok(())
    }
    fn flush_group(&self, _: &str) -> Result<(), speedyspec_cache::CacheError> {
        Ok(())
    }
}

#[test]
fn mime_type_icon_files_expire_after_ten_minutes() {
    // `wp_cache_add( 'icon_files', $icon_files, 'default', 600 )`: a persistent cache rescans after ten minutes.
    let store = Rc::new(RecordingStore::default());
    let mut pic = post(10, "attachment", "pic", 1, "inherit", 1);
    pic.mime_type = speedyspec_wp_posts_contracts::MimeType::from("video/mp4");
    let f = fixture_with_cache(
        vec![post(1, "post", "hello-world", 0, "publish", 1), pic],
        WpObjectCache::new(ObjectCachePorts::rust(), Some(store.clone())),
    );
    f.api
        .wp_mime_type_icon(&s("video/mp4"), &s(".svg"))
        .unwrap();
    let adds = store.adds.borrow();
    let icon = adds
        .iter()
        .find(|(_, key, _)| key.contains("icon_files"))
        .expect("icon_files reaches the second level");
    assert_eq!(icon.2, Some(std::time::Duration::from_secs(600)));
}

#[test]
fn mime_type_icon_dirs_filter_adds_a_directory() {
    let f = attachment_with_file("video/mp4", "2026/01/a.mp4");
    f.icons
        .extra
        .borrow_mut()
        .push((b"/theme/icons".to_vec(), vec![b"spreadsheet.svg".to_vec()]));
    on(&f, "icon_dirs", |args| {
        let mut dirs = match from_hook_value(&args[0]).unwrap() {
            PhpValue::Array(items) => items,
            _ => Vec::new(),
        };
        dirs.push((
            PhpKey::Str(b"/theme/icons".to_vec()),
            s("http://example.org/theme/icons"),
        ));
        to_hook_value(&PhpValue::Array(dirs))
    });
    assert_eq!(
        f.api
            .wp_mime_type_icon(&s("spreadsheet"), &s(".svg"))
            .unwrap(),
        s("http://example.org/theme/icons/spreadsheet.svg")
    );
}

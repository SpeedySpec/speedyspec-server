//! The fakes the content areas' tests share (`speedyspec-admin-content`, `-posts`, `-media`): the ports a test builds [`ContentPorts`] from: WordPress's helpers (English, a fixed admin URL, the
//! registered post types), an identity that grants a fixed set of capabilities and records every check, posts, and the
//! rest unreachable.

use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::rc::Rc;

use speedyspec_admin::MemoryPageRegistry;
use speedyspec_admin::text::TextHelpers;
use speedyspec_admin_content::{
    ContentHelpers, ContentPorts, ContentPortsFactory, HookArg, PostTypeInfo, UploadedFile,
};
use speedyspec_admin_contracts::{
    AdminCall, AdminError, AdminPath, AnswerBuilders, AnswerFamily, BuiltAnswer, BulkActions,
    BulkHandlers, BulkOutcome, BulkRun, ClassicAdmin, ClassicEnvironment, CoreBuilder, DieCapture,
    FormPost, RouteName, ScreenEntry, ScreenScope, WriteScope,
};
use speedyspec_admin_shell::{ShellFailure, ShellHooks};
use speedyspec_operation_contracts::{Identity, Value};
use speedyspec_php_serialize::PhpValue;
use speedyspec_rest_contracts::RestMethod;
use speedyspec_wp_hooks_contracts::HookValue;
use speedyspec_wp_meta_contracts::{
    Meta, MetaId, MetaKey, MetaType, Metadata, MetadataError, ObjectId, UpdateOutcome,
};
use speedyspec_wp_options_contracts::{Options, OptionsError};
use speedyspec_wp_posts_contracts::{
    Filter, MimeFilter, MimeType, Post, PostError, PostId, PostRef, PostStatusName, PostTypeArg,
    PostTypeName, Posts,
};
use speedyspec_wp_users_contracts::UserId;

pub const ADMIN: &str = "https://example.test/wp-admin/";

/// The core screens of the term family: `edit-tags` and `term`.
pub const TERM_SCREENS: &[CoreBuilder] = &[
    CoreBuilder {
        screen: "edit-tags",
        function: "wp_admin_terms_list_answer",
    },
    CoreBuilder {
        screen: "term",
        function: "wp_admin_term_answer",
    },
];

/// WordPress's helpers over [`ADMIN`]: `add_query_arg()` and `remove_query_arg()` as WordPress edits a query (a key
/// already there keeps its place), `__()` as English.
#[derive(Default)]
pub struct FakeHelpers {
    pub failure: RefCell<Option<ShellFailure>>,
    /// The registered post types.
    pub types: RefCell<Vec<PostTypeInfo>>,
}

impl TextHelpers for FakeHelpers {
    fn kses_inline(&self, html: &str) -> String {
        html.to_owned()
    }
    fn strip_all_tags(&self, s: &str) -> String {
        s.to_owned()
    }
    fn entity_decode(&self, s: &str) -> String {
        s.to_owned()
    }
    fn admin_url(&self, path: &str) -> String {
        format!("{ADMIN}{path}")
    }
    fn validate_redirect(&self, url: &str, fallback: &str) -> String {
        if url.starts_with("https://example.test/") {
            url.to_owned()
        } else {
            fallback.to_owned()
        }
    }
}

fn split(url: &str) -> (String, Vec<(String, String)>) {
    match url.split_once('?') {
        None => (url.to_owned(), Vec::new()),
        Some((base, query)) => (
            base.to_owned(),
            query
                .split('&')
                .filter(|p| !p.is_empty())
                .map(|p| match p.split_once('=') {
                    Some((k, v)) => (k.to_owned(), v.to_owned()),
                    None => (p.to_owned(), String::new()),
                })
                .collect(),
        ),
    }
}

fn join(base: &str, pairs: &[(String, String)]) -> String {
    if pairs.is_empty() {
        return base.to_owned();
    }
    let query: Vec<String> = pairs.iter().map(|(k, v)| format!("{k}={v}")).collect();
    format!("{base}?{}", query.join("&"))
}

impl ContentHelpers for FakeHelpers {
    fn apply_filters_with(&self, _: &str, _: &[HookArg]) -> Result<Value, ShellFailure> {
        unimplemented!()
    }
    fn do_action_with(&self, _: &str, _: &[HookArg]) -> Result<(), ShellFailure> {
        unimplemented!()
    }
    fn translate(&self, text: &str) -> String {
        text.to_owned()
    }
    fn translate_with_context(&self, text: &str, _: &str) -> String {
        text.to_owned()
    }
    fn add_query_arg(&self, args: &[(String, String)], url: &str) -> String {
        let (base, mut pairs) = split(url);
        for (key, value) in args {
            match pairs.iter_mut().find(|(k, _)| k == key) {
                Some(pair) => pair.1 = value.clone(),
                None => pairs.push((key.clone(), value.clone())),
            }
        }
        join(&base, &pairs)
    }
    fn remove_query_arg(&self, keys: &[&str], url: &str) -> String {
        let (base, pairs) = split(url);
        let kept: Vec<(String, String)> = pairs
            .into_iter()
            .filter(|(k, _)| !keys.contains(&k.as_str()))
            .collect();
        join(&base, &kept)
    }
    fn current_user_id(&self) -> u64 {
        1
    }
    fn post_type(&self, name: &str) -> Option<PostTypeInfo> {
        self.types.borrow().iter().find(|t| t.name == name).cloned()
    }
    fn post_types(&self) -> Vec<PostTypeInfo> {
        self.types.borrow().clone()
    }
    fn post_status_exists(&self, status: &str) -> bool {
        ["publish", "draft", "pending", "private", "future", "trash"].contains(&status)
    }
    fn mysql2date(&self, _: &str, _: &str, _: bool) -> String {
        unimplemented!()
    }
    fn html_excerpt(&self, _: &str, _: usize, _: &str) -> String {
        unimplemented!()
    }
    fn edit_post_link(&self, _: u64, _: &str) -> Option<String> {
        unimplemented!()
    }
    fn uploaded_file(&self, _: &str) -> Option<UploadedFile> {
        unimplemented!()
    }
    fn take_failure(&self) -> Option<ShellFailure> {
        self.failure.borrow_mut().take()
    }
}

/// The answer builders: the core screens, then `extra` (a plugin's), each time the filter fires.
#[derive(Default)]
pub struct FakeAnswers {
    pub extra: Vec<String>,
    pub fired: RefCell<Vec<AnswerFamily>>,
}

impl AnswerBuilders for FakeAnswers {
    fn screens(
        &self,
        family: AnswerFamily,
        core: &[CoreBuilder],
    ) -> Result<Vec<String>, AdminError> {
        self.fired.borrow_mut().push(family);
        Ok(core
            .iter()
            .map(|b| b.screen.to_owned())
            .chain(self.extra.iter().cloned())
            .collect())
    }
    fn build(
        &self,
        _: AnswerFamily,
        _: &[CoreBuilder],
        _: &str,
        _: &'static str,
        _: &Value,
    ) -> Result<BuiltAnswer, AdminError> {
        unimplemented!()
    }
}

/// WordPress's hooks: each filter recorded; `wp_sprintf_l` and the rest answer their first argument.
#[derive(Default)]
pub struct FakeHooks {
    pub filters: RefCell<Vec<String>>,
}

impl ShellHooks for FakeHooks {
    fn apply_filters(&self, hook: &str, args: &[Value]) -> Result<Value, ShellFailure> {
        self.filters.borrow_mut().push(hook.to_owned());
        Ok(args.first().cloned().unwrap_or(Value::Null))
    }
    fn do_action(&self, _: &str, _: &[Value]) -> Result<(), ShellFailure> {
        unimplemented!()
    }
    fn apply_filters_with_user(
        &self,
        _: &str,
        _: &[Value],
        _: UserId,
    ) -> Result<Value, ShellFailure> {
        unimplemented!()
    }
}

/// The ports no shared piece reaches.
pub struct Unused;

/// An identity that grants the capabilities in `allowed` (whatever the arguments) and records every check.
#[derive(Default)]
pub struct FakeIdentity {
    pub allowed: RefCell<Vec<String>>,
    pub checks: RefCell<Vec<(String, Vec<Value>)>>,
}

impl FakeIdentity {
    pub fn allow(&self, caps: &[&str]) {
        *self.allowed.borrow_mut() = caps.iter().map(|c| (*c).to_owned()).collect();
    }
    pub fn checked(&self) -> Vec<String> {
        self.checks
            .borrow()
            .iter()
            .map(|(c, _)| c.clone())
            .collect()
    }
}

impl Identity for FakeIdentity {
    fn can(&self, _: Option<u64>, capability: &str, args: &[Value]) -> bool {
        self.checks
            .borrow_mut()
            .push((capability.to_owned(), args.to_vec()));
        self.allowed.borrow().iter().any(|c| c == capability)
    }
}

/// Posts by id, counting every read.
#[derive(Default)]
pub struct FakePosts {
    pub posts: RefCell<BTreeMap<u64, Post>>,
    pub reads: Cell<usize>,
}

impl FakePosts {
    pub fn add(&self, id: u64, post_type: &str) {
        self.posts.borrow_mut().insert(
            id,
            Post {
                id: PostId(id),
                post_type: PostTypeName::new(post_type),
                ..Post::default()
            },
        );
    }
}

impl Posts for FakePosts {
    fn get(&self, id: PostRef, _: Filter) -> Result<Option<Post>, PostError> {
        self.reads.set(self.reads.get() + 1);
        let PostRef::Id(PostId(id)) = id else {
            return Ok(None);
        };
        Ok(self.posts.borrow().get(&id).cloned())
    }
    fn field(&self, _: &str, _: PostRef, _: Filter) -> Result<PhpValue, PostError> {
        unimplemented!()
    }
    fn status(&self, _: PostRef) -> Result<Option<PostStatusName>, PostError> {
        unimplemented!()
    }
    fn post_type(&self, _: PostRef) -> Result<Option<PostTypeName>, PostError> {
        unimplemented!()
    }
    fn mime_type(&self, _: PostRef) -> Result<Option<MimeType>, PostError> {
        unimplemented!()
    }
    fn ancestors(&self, _: PostRef) -> Result<Vec<PostId>, PostError> {
        unimplemented!()
    }
    fn parent_id(&self, _: PostRef) -> Result<Option<PostId>, PostError> {
        unimplemented!()
    }
    fn page_by_path(&self, _: &str, _: &PostTypeArg) -> Result<Option<Post>, PostError> {
        unimplemented!()
    }
    fn page_uri(&self, _: PostRef) -> Result<Option<Vec<u8>>, PostError> {
        unimplemented!()
    }
    fn all_page_ids(&self) -> Result<Vec<PostId>, PostError> {
        unimplemented!()
    }
    fn count_posts(&self, _: &PostTypeName, _: &str) -> Result<PhpValue, PostError> {
        unimplemented!()
    }
    fn count_attachments(&self, _: Option<&MimeFilter>) -> Result<PhpValue, PostError> {
        unimplemented!()
    }
    fn last_post_date(&self, _: &str, _: &PostTypeName) -> Result<PhpValue, PostError> {
        unimplemented!()
    }
    fn last_post_modified(&self, _: &str, _: &PostTypeName) -> Result<PhpValue, PostError> {
        unimplemented!()
    }
    fn available_mime_types(&self, _: &PostTypeName) -> Result<Vec<MimeType>, PostError> {
        unimplemented!()
    }
    fn update_cache(&self, _: &[Post]) -> Result<(), PostError> {
        unimplemented!()
    }
    fn clean_cache(&self, _: PostId) -> Result<(), PostError> {
        unimplemented!()
    }
    fn prime_caches(&self, _: &[PostId], _: bool, _: bool) -> Result<(), PostError> {
        unimplemented!()
    }
    fn prime_parent_caches(&self, _: &[PostId]) -> Result<(), PostError> {
        unimplemented!()
    }
}

impl Options for Unused {
    fn get_option(&self, _: &str, _: Option<HookValue>) -> Result<HookValue, OptionsError> {
        unimplemented!()
    }
    fn add_option(
        &self,
        _: &str,
        _: HookValue,
        _: HookValue,
        _: HookValue,
    ) -> Result<bool, OptionsError> {
        unimplemented!()
    }
    fn update_option(&self, _: &str, _: HookValue, _: HookValue) -> Result<bool, OptionsError> {
        unimplemented!()
    }
    fn delete_option(&self, _: &str) -> Result<bool, OptionsError> {
        unimplemented!()
    }
}

impl Metadata for Unused {
    fn add(
        &self,
        _: &MetaType,
        _: ObjectId,
        _: &MetaKey,
        _: PhpValue,
        _: bool,
    ) -> Result<Option<MetaId>, MetadataError> {
        unimplemented!()
    }
    fn update(
        &self,
        _: &MetaType,
        _: ObjectId,
        _: &MetaKey,
        _: PhpValue,
        _: Option<PhpValue>,
    ) -> Result<UpdateOutcome, MetadataError> {
        unimplemented!()
    }
    fn delete(
        &self,
        _: &MetaType,
        _: ObjectId,
        _: &MetaKey,
        _: Option<PhpValue>,
        _: bool,
    ) -> Result<bool, MetadataError> {
        unimplemented!()
    }
    fn get(
        &self,
        _: &MetaType,
        _: ObjectId,
        _: Option<&MetaKey>,
        _: bool,
    ) -> Result<PhpValue, MetadataError> {
        unimplemented!()
    }
    fn get_raw(
        &self,
        _: &MetaType,
        _: ObjectId,
        _: Option<&MetaKey>,
        _: bool,
    ) -> Result<Option<PhpValue>, MetadataError> {
        unimplemented!()
    }
    fn get_default(
        &self,
        _: &MetaType,
        _: ObjectId,
        _: &MetaKey,
        _: bool,
    ) -> Result<PhpValue, MetadataError> {
        unimplemented!()
    }
    fn exists(&self, _: &MetaType, _: ObjectId, _: &MetaKey) -> Result<bool, MetadataError> {
        unimplemented!()
    }
    fn get_by_mid(&self, _: &MetaType, _: MetaId) -> Result<Option<Meta>, MetadataError> {
        unimplemented!()
    }
    fn update_by_mid(
        &self,
        _: &MetaType,
        _: MetaId,
        _: PhpValue,
        _: Option<&MetaKey>,
    ) -> Result<bool, MetadataError> {
        unimplemented!()
    }
    fn delete_by_mid(&self, _: &MetaType, _: MetaId) -> Result<bool, MetadataError> {
        unimplemented!()
    }
    fn update_cache(
        &self,
        _: &MetaType,
        _: &[ObjectId],
    ) -> Result<Option<PhpValue>, MetadataError> {
        unimplemented!()
    }
}

impl WriteScope for Unused {
    fn run(
        &self,
        _: &str,
        _: &mut dyn FnMut() -> Result<Value, AdminError>,
    ) -> Result<Value, AdminError> {
        unimplemented!()
    }
    fn without_posted_body(
        &self,
        _: &mut dyn FnMut() -> Result<Value, AdminError>,
    ) -> Result<Value, AdminError> {
        unimplemented!()
    }
}

impl DieCapture for Unused {
    fn run(
        &self,
        _: &str,
        _: u16,
        _: &mut dyn FnMut() -> Result<Value, AdminError>,
    ) -> Result<Value, AdminError> {
        unimplemented!()
    }
}

impl BulkActions for Unused {
    fn run(
        &self,
        _: &str,
        _: &BTreeMap<String, String>,
        _: &[Value],
    ) -> Result<BulkOutcome, AdminError> {
        unimplemented!()
    }
    fn in_screen(
        &self,
        _: &str,
        _: &[(String, String)],
        _: Option<&str>,
        _: &mut dyn FnMut(&dyn BulkHandlers) -> Result<Value, AdminError>,
    ) -> Result<BulkRun, AdminError> {
        unimplemented!()
    }
}

impl ClassicEnvironment for Unused {
    fn enter(
        &self,
        _: &ScreenEntry,
        _: Option<&FormPost>,
    ) -> Result<Box<dyn ScreenScope>, AdminError> {
        unimplemented!()
    }
}

impl ClassicAdmin for Unused {
    fn plugin_page_hook(&self, _: &str, _: &str) -> Option<String> {
        unimplemented!()
    }
    fn user_can_access(&self, _: &AdminPath, _: Option<u64>) -> bool {
        unimplemented!()
    }
    fn page_title(&self) -> String {
        unimplemented!()
    }
    fn page_parent(&self) -> Option<String> {
        unimplemented!()
    }
    fn resolve_legacy(&self, _: &str, _: Option<u64>) -> Option<Value> {
        unimplemented!()
    }
    fn importer_screen(&self, _: &str) -> Option<Value> {
        unimplemented!()
    }
}

/// The fakes behind one [`ContentPorts`].
#[derive(Default)]
pub struct World {
    pub helpers: Rc<FakeHelpers>,
    pub identity: Rc<FakeIdentity>,
    pub posts: Rc<FakePosts>,
    pub answers: Rc<FakeAnswers>,
    pub hooks: Rc<FakeHooks>,
    /// Whether `posts` is bound.
    pub posts_unbound: bool,
}

impl World {
    /// A world where `post` and `page` are registered, shown in the admin, with their own capabilities.
    pub fn with_types() -> Self {
        let world = World::default();
        *world.helpers.types.borrow_mut() = vec![
            post_type("post", "edit_posts"),
            post_type("page", "edit_pages"),
            post_type("attachment", "edit_posts"),
        ];
        world
    }

    pub fn ports(&self) -> ContentPorts {
        let unused = Rc::new(Unused);
        ContentPorts {
            identity: self.identity.clone(),
            options: unused.clone(),
            meta: unused.clone(),
            hooks: self.hooks.clone(),
            helpers: self.helpers.clone(),
            write_scope: unused.clone(),
            die_capture: unused.clone(),
            bulk: unused.clone(),
            answers: self.answers.clone(),
            pages: Rc::new(MemoryPageRegistry::new()),
            classic: unused.clone(),
            classic_admin: unused,
            multisite: false,
            nonces: None,
            profiles: None,
            users: None,
            avatars: None,
            posts: (!self.posts_unbound).then(|| self.posts.clone() as Rc<dyn Posts>),
            post_writes: None,
            post_query: None,
            post_editing: None,
            post_locks: None,
            taxonomies: None,
            list_tables: None,
            attachments: None,
            uploads: None,
        }
    }

    /// The ports as the factory the registrars take.
    pub fn factory(self: &Rc<Self>) -> ContentPortsFactory {
        let world = self.clone();
        Rc::new(move || world.ports())
    }
}

/// A registered post type that is shown in the admin, whose `edit_posts` capability is `edit_cap`.
pub fn post_type(name: &str, edit_cap: &str) -> PostTypeInfo {
    PostTypeInfo {
        name: name.to_owned(),
        label: name.to_owned(),
        singular_name: name.to_owned(),
        public: true,
        show_ui: true,
        hierarchical: name == "page",
        caps: BTreeMap::from([("edit_posts".to_owned(), edit_cap.to_owned())]),
        supports: Vec::new(),
    }
}

/// A `POST` call of `ss-admin-api/test` with `body`, `query` and `path` parameters.
pub fn call(body: Value, query: &[(&str, Value)], path: &[(&str, Value)]) -> AdminCall {
    AdminCall {
        route: RouteName::new("ss-admin-api/test").unwrap(),
        method: RestMethod::Post,
        path_params: path
            .iter()
            .map(|(k, v)| ((*k).to_owned(), v.clone()))
            .collect(),
        query: query
            .iter()
            .map(|(k, v)| ((*k).to_owned(), v.clone()))
            .collect(),
        body,
        user: Some(1),
        headers: BTreeMap::new(),
        raw_body: Vec::new(),
    }
}

/// `s` as a value.
pub fn s(text: &str) -> Value {
    Value::from(text)
}

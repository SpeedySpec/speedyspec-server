//! The ports a content test builds [`ContentPorts`] from: WordPress's URL helpers over a fixed admin URL, the answer
//! builders' screens (recording each time their filter fires), the hooks (recording each filter), and the rest
//! unreachable.
#![allow(dead_code)]

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::Rc;

use speedyspec_admin::MemoryPageRegistry;
use speedyspec_admin::text::TextHelpers;
use speedyspec_admin_content::{ContentHelpers, ContentPorts, HookArg, PostTypeInfo, UploadedFile};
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
    fn post_type(&self, _: &str) -> Option<PostTypeInfo> {
        unimplemented!()
    }
    fn post_types(&self) -> Vec<PostTypeInfo> {
        unimplemented!()
    }
    fn post_status_exists(&self, _: &str) -> bool {
        unimplemented!()
    }
    fn mysql2date(&self, _: &str, _: &str, _: bool) -> String {
        unimplemented!()
    }
    fn html_excerpt(&self, _: &str, _: usize, _: &str) -> String {
        unimplemented!()
    }
    fn edit_post_link(&self, _: u64) -> Option<String> {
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

impl Identity for Unused {
    fn can(&self, _: Option<u64>, _: &str, _: &[Value]) -> bool {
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
    pub answers: Rc<FakeAnswers>,
    pub hooks: Rc<FakeHooks>,
}

impl World {
    pub fn ports(&self) -> ContentPorts {
        let unused = Rc::new(Unused);
        ContentPorts {
            identity: unused.clone(),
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
            posts: None,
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

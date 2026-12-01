//! compat/query-functions' site as the functions replay's doubles answer it: the query-loop area's posts with the
//! posts a scenario inserts and updates, the post types with the properties the functions read (`hierarchical`,
//! `randomable`), the wpdb whose answers are the step's recorded statements, the object cache, the frozen clock, the
//! link templates under the scenario's permalink structure with `wp_redirect()` captured as setup.php's filter
//! captures it, and the world that holds them ([`FnWorld`]).

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use speedyspec_data::Statement as DataStatement;
use speedyspec_php_serialize::semantics::{to_php_int, to_php_string};
use speedyspec_php_serialize::{PhpKey, PhpValue};
use speedyspec_wp_db_contracts::{Field, QueryOutcome, WpDbError, WpRow, WpValue, Wpdb};
use speedyspec_wp_hooks::WpHookApi;
use speedyspec_wp_hooks_contracts::{Callback, HookName, HookValue};
use speedyspec_wp_posts_contracts::{
    PostError, PostQuery, PostStatusObject, PostStatuses, PostType, PostTypeName, PostTypes,
};
use speedyspec_wp_query::php_builtins::Mt19937;
use speedyspec_wp_query::{
    DateQueryApi, MemoryGlobals, MetaQueryApi, NoComments, NoMenuItems, NoMimeTypes, NoStickies,
    ParserPorts, PlainObjects, PostFamilyApi, QueryLoopApi, QueryParserApi, QueryRunnerApi,
    RandomContentApi, RedirectApi, RunnerPorts, SurfacePorts, WpdbMetaTables,
};
use speedyspec_wp_query_contracts::{
    HookRegistry, Links, PostObjects, QueryError, Random, Request, Responses, RewriteRules,
    SqlText, Terms, Users,
};

use super::date::{TestDates, TestEscaper, TestOptions};
use super::loop_site::{LoopNotices, LoopPost, LoopPosts, LoopTerms, LoopUsers, loop_posts};
use super::run::{Answer, FrozenClock, RecorderSqlText, RecordingCache, SetupStrings, Statement};
use super::run_site::{RunTaxQuery, RunTerms};
use super::site::{
    SiteFormatting, SiteStrings, SiteTranslator, run_post_statuses, sanitize_title_with_dashes,
};
use super::{php_key, s};

/// The site's home URL.
pub const HOME: &str = "http://example.org";

// ---- the posts ----

impl LoopPosts {
    /// compat_change's `update_post`: the row's columns changed as `$wpdb->update()` changes them.
    pub fn update(&self, id: i64, fields: &[(PhpKey, PhpValue)]) {
        let text = |v: &PhpValue| String::from_utf8_lossy(&to_php_string(v)).into_owned();
        let mut posts = self.posts.borrow_mut();
        let Some(post) = posts.iter_mut().find(|p| p.id == id) else {
            return;
        };
        for (k, v) in fields {
            let PhpKey::Str(name) = k else { continue };
            match name.as_slice() {
                b"post_name" => post.name = text(v),
                b"post_title" => post.title = text(v),
                b"post_content" => post.content = text(v),
                b"post_excerpt" => post.excerpt = text(v),
                b"post_date" => post.date = text(v),
                b"post_status" => post.status = text(v),
                b"post_type" => post.post_type = text(v),
                b"post_password" => post.password = text(v),
                b"post_parent" => post.parent = to_php_int(v),
                b"menu_order" => post.menu_order = to_php_int(v),
                b"post_author" => post.author = to_php_int(v),
                _ => {}
            }
        }
    }

    /// compat_change's `delete_post`: the row gone.
    pub fn delete(&self, id: i64) {
        self.posts.borrow_mut().retain(|p| p.id != id);
    }

    /// A post by ID, as the site holds it.
    pub fn row_of(&self, id: i64) -> Option<LoopPost> {
        self.posts.borrow().iter().find(|p| p.id == id).cloned()
    }
}

/// compat/query-functions' posts: the query-loop area's, then the random suite's 100 `cassatt` and 101 `baseball`.
pub fn fn_posts() -> Vec<LoopPost> {
    let mut posts = loop_posts();
    for (id, name, title, date, author) in [
        (100, "cassatt", "Cassatt", "1844-05-22 00:00:00", 7),
        (101, "baseball", "Baseball", "2005-10-27 04:01:00", 6),
    ] {
        let mut post = super::loop_site::row(id, "post", "publish", author);
        post.name = name.into();
        post.title = title.into();
        post.date = date.into();
        post.modified = date.into();
        posts.push(post);
    }
    posts.sort_by_key(|p| p.id);
    posts
}

// ---- the registries ----

/// A `bool` property.
fn flag(name: &str, value: bool) -> (PhpKey, PhpValue) {
    (php_key(name), PhpValue::Bool(value))
}

/// A post type with the properties the functions read: `public`, `exclude_from_search`, `hierarchical`,
/// `randomable` (RC2's `publicly_queryable && has_archive` where not given, `post` true and `page` and `attachment`
/// false) and `has_archive`.
pub fn fn_post_type(
    name: &str,
    public: bool,
    hierarchical: bool,
    randomable: bool,
    builtin: bool,
) -> PostType {
    PostType::new(
        PostTypeName::new(name),
        vec![
            (php_key("name"), s(name)),
            flag("public", public),
            flag("exclude_from_search", !public),
            flag("hierarchical", hierarchical),
            flag("randomable", randomable),
            flag("_builtin", builtin),
        ],
    )
}

/// The post types the area registers: `create_initial_post_types()`'s, then `book`, `wptests_pt` and `quote`
/// (query-loop's setup).
pub fn fn_post_types() -> Vec<PostType> {
    let mut types: Vec<PostType> = [
        ("post", true, false, true),
        ("page", true, true, false),
        ("attachment", true, false, false),
        ("revision", false, false, false),
        ("nav_menu_item", false, false, false),
        ("custom_css", false, false, false),
        ("customize_changeset", false, false, false),
        ("oembed_cache", false, false, false),
        ("user_request", false, false, false),
        ("wp_block", false, false, false),
        ("wp_template", false, false, false),
        ("wp_template_part", false, false, false),
        ("wp_global_styles", false, false, false),
        ("wp_navigation", false, false, false),
        ("wp_font_family", false, false, false),
        ("wp_font_face", false, false, false),
    ]
    .iter()
    .map(|(name, public, hierarchical, randomable)| {
        fn_post_type(name, *public, *hierarchical, *randomable, true)
    })
    .collect();
    types.push(fn_post_type("book", true, false, true, false));
    let mut pt = fn_post_type("wptests_pt", true, false, false, false);
    pt = PostType::new(
        PostTypeName::new("wptests_pt"),
        pt.properties()
            .iter()
            .map(|(k, v)| {
                if *k == php_key("exclude_from_search") {
                    (k.clone(), PhpValue::Bool(true))
                } else {
                    (k.clone(), v.clone())
                }
            })
            .collect(),
    );
    types.push(pt);
    types.push(fn_post_type("quote", true, false, true, false));
    types
}

/// The registries: post types and statuses in registration order.
pub struct FnRegistry {
    pub post_types: RefCell<Vec<PostType>>,
    pub statuses: RefCell<Vec<PostStatusObject>>,
}

impl Default for FnRegistry {
    fn default() -> Self {
        FnRegistry {
            post_types: RefCell::new(fn_post_types()),
            statuses: RefCell::new(run_post_statuses()),
        }
    }
}

impl PostTypes for FnRegistry {
    fn post_type(&self, name: &str) -> Option<PostType> {
        self.post_types
            .borrow()
            .iter()
            .find(|t| t.name().as_str() == name)
            .cloned()
    }

    fn post_types(&self) -> Vec<PostType> {
        self.post_types.borrow().clone()
    }
}

impl PostStatuses for FnRegistry {
    fn status(&self, name: &str) -> Option<PostStatusObject> {
        self.statuses
            .borrow()
            .iter()
            .find(|s| s.name().as_str() == name)
            .cloned()
    }

    fn statuses(&self) -> Vec<PostStatusObject> {
        self.statuses.borrow().clone()
    }
}

// ---- wpdb ----

/// Whether a statement is a port's (`get_post()`'s row read) rather than the function's own.
pub fn port_statement(sql: &[u8]) -> bool {
    sql.starts_with(b"SELECT * FROM wp_posts WHERE ID = ")
}

/// The functions' wpdb: WordPress's own `prepare()`, and each statement answered from the step's recorded ones, the
/// first with its bytes. The function's own statements run are kept in order; one the recording lacks is kept as
/// missing and answered with no rows.
pub struct FnWpdb {
    pub prepared: super::TestWpdb,
    script: RefCell<Vec<Statement>>,
    /// Which statements are the function's own (the rest the ports').
    pub own: Cell<fn(&[u8]) -> bool>,
    /// The step's `query` filter twins: a statement holding the first text becomes the second, as setup.php's
    /// `compat_fn_highest_post_id()` and `compat_fn_no_posts_max_id()` rewrite `SELECT MAX(ID)`.
    pub query_filters: RefCell<Vec<(&'static str, &'static str)>>,
    /// The function's own statements, in the order they ran.
    pub ran: RefCell<Vec<Vec<u8>>>,
    /// The statements that ran with no recorded answer.
    pub missing: RefCell<Vec<Vec<u8>>>,
}

impl Default for FnWpdb {
    fn default() -> Self {
        FnWpdb {
            prepared: super::TestWpdb::default(),
            script: RefCell::default(),
            own: Cell::new(|sql| !port_statement(sql)),
            query_filters: RefCell::default(),
            ran: RefCell::default(),
            missing: RefCell::default(),
        }
    }
}

impl FnWpdb {
    /// The step's recorded statements.
    pub fn expect(&self, statements: Vec<Statement>) {
        *self.script.borrow_mut() = statements;
        self.ran.borrow_mut().clear();
        self.missing.borrow_mut().clear();
    }

    /// The rows of a recorded answer.
    fn rows(statement: &Statement) -> Vec<WpRow> {
        let one = |value: String| WpRow {
            fields: vec![("ID".into(), Some(value.into_bytes()))],
        };
        match &statement.answer {
            Answer::Ids(ids) | Answer::Posts(ids) => {
                ids.iter().map(|id| one(id.to_string())).collect()
            }
            Answer::Col(values) => values
                .iter()
                .map(|v| WpRow {
                    fields: vec![(
                        "col".into(),
                        match v {
                            PhpValue::Null => None,
                            other => Some(to_php_string(other)),
                        },
                    )],
                })
                .collect(),
            Answer::Rows(columns, rows) => rows
                .iter()
                .map(|values| WpRow {
                    fields: columns
                        .iter()
                        .zip(values)
                        .map(|(c, v)| (c.clone(), Some(v.clone().into_bytes())))
                        .collect(),
                })
                .collect(),
            _ => Vec::new(),
        }
    }
}

impl Wpdb for FnWpdb {
    fn table_name(&self, logical: &str) -> String {
        self.prepared.table_name(logical)
    }

    fn query_statement(&self, _stmt: DataStatement) -> Result<QueryOutcome, WpDbError> {
        unimplemented!("the functions run their SQL as text")
    }

    fn query_bytes(&self, sql: &[u8]) -> Result<QueryOutcome, WpDbError> {
        let mut sql = RecorderSqlText
            .remove_placeholder_escape(sql)
            .expect("the escape removed");
        for (holding, becomes) in self.query_filters.borrow().iter() {
            if String::from_utf8_lossy(&sql).contains(holding) {
                sql = becomes.as_bytes().to_vec();
            }
        }
        if (self.own.get())(&sql) {
            self.ran.borrow_mut().push(sql.clone());
        }
        let mut script = self.script.borrow_mut();
        match script
            .iter()
            .position(|st| st.sql == sql || super::run::matches_with_markers(&sql, &st.sql))
        {
            Some(at) => {
                let statement = script.remove(at);
                Ok(QueryOutcome::Rows(Rc::new(Self::rows(&statement))))
            }
            None => {
                self.missing.borrow_mut().push(sql);
                Ok(QueryOutcome::Rows(Rc::new(Vec::new())))
            }
        }
    }

    fn prepare(&self, query: Option<&[u8]>, args: &[WpValue]) -> Option<Vec<u8>> {
        self.prepared.prepare(query, args)
    }

    fn process_fields(
        &self,
        _table: &str,
        _data: &[(String, WpValue)],
        _format: Option<&[String]>,
    ) -> Result<Vec<Field>, WpDbError> {
        unimplemented!("the functions write nothing")
    }

    fn insert(
        &self,
        _table: &str,
        _data: &[(String, WpValue)],
        _format: Option<&[String]>,
    ) -> Result<u64, WpDbError> {
        unimplemented!("the functions write nothing")
    }

    fn update(
        &self,
        _table: &str,
        _data: &[(String, WpValue)],
        _conditions: &[(String, WpValue)],
        _format: Option<&[String]>,
        _where_format: Option<&[String]>,
    ) -> Result<u64, WpDbError> {
        unimplemented!("the functions write nothing")
    }

    fn delete(
        &self,
        _table: &str,
        _conditions: &[(String, WpValue)],
        _where_format: Option<&[String]>,
    ) -> Result<u64, WpDbError> {
        unimplemented!("the functions write nothing")
    }

    fn insert_id(&self) -> u64 {
        0
    }

    fn suppress_errors(&self, _suppress: bool) -> bool {
        false
    }

    fn charset(&self) -> String {
        "utf8mb4".into()
    }
}

// ---- the link templates ----

/// A post's category slug, as `%category%` writes it: the random suite's 100 (`arts`) and 101 (`sport`), none for
/// every other.
fn category(id: i64) -> &'static str {
    match id {
        100 => "arts",
        101 => "sport",
        // The seed holds no default category term, so `%category%` is empty and `home_url()` drops the slash.
        _ => "",
    }
}

/// `untrailingslashit()`: every trailing `/` and `\` removed.
fn untrailingslashit(text: &str) -> &str {
    text.trim_end_matches(['/', '\\'])
}

/// link-template.php under the scenario's permalink structure, and `wp_redirect()` as setup.php's `wp_redirect`
/// filter captures it (`{location, status}`, then `exit` is never reached; `prevent` answers false).
pub struct FnLinks {
    pub structure: RefCell<String>,
    pub posts: Rc<LoopPosts>,
    /// `$GLOBALS['compat_redirect']`.
    pub capture: Rc<RefCell<Option<PhpValue>>>,
    /// Whether `wp_redirect()` is prevented (`redirect: prevent`) rather than captured.
    pub prevent: Cell<bool>,
    /// A `post_link` twin's answer for every post (`compat_fn_post_link_elsewhere`).
    pub post_link: RefCell<Option<String>>,
    /// The rewrite slug of each post type registered with one (`quote`'s `quotes` from setup.php).
    pub bases: RefCell<Vec<(String, String)>>,
    /// `get_permalink()`'s answer for every post, where a test sets one (a value no seeded post links to).
    pub permalink_value: RefCell<Option<PhpValue>>,
}

impl FnLinks {
    /// Whether the structure ends with a slash (`$wp_rewrite->use_trailing_slashes`).
    fn slashes(&self) -> bool {
        self.structure.borrow().ends_with('/')
    }

    /// `user_trailingslashit( $text )`.
    fn user_slash(&self, text: &str) -> String {
        if self.slashes() {
            format!("{}/", untrailingslashit(text))
        } else {
            untrailingslashit(text).to_owned()
        }
    }

    /// `get_permalink( $post )` of a post the site holds.
    pub fn permalink(&self, id: i64) -> Option<String> {
        let post = self.posts.row_of(id)?;
        let structure = self.structure.borrow().clone();
        let plain = structure.is_empty();
        Some(match post.post_type.as_str() {
            "attachment" => {
                let parent = (post.parent > 0)
                    .then(|| self.permalink(post.parent))
                    .flatten();
                match parent {
                    Some(parent) if !plain => {
                        self.user_slash(&format!("{}/{}", untrailingslashit(&parent), post.name))
                    }
                    _ if plain => format!("{HOME}/?attachment_id={id}"),
                    _ => format!("{HOME}/{}", self.user_slash(&post.name)),
                }
            }
            "page" => {
                if plain {
                    format!("{HOME}/?page_id={id}")
                } else {
                    let mut uri = vec![post.name.clone()];
                    let mut parent = post.parent;
                    while let Some(p) = (parent > 0).then(|| self.posts.row_of(parent)).flatten() {
                        uri.insert(0, p.name.clone());
                        parent = p.parent;
                    }
                    format!("{HOME}/{}", self.user_slash(&uri.join("/")))
                }
            }
            "post" => {
                if plain {
                    format!("{HOME}/?p={id}")
                } else {
                    let date = post.date.as_bytes();
                    let part = |from: usize, to: usize| {
                        String::from_utf8_lossy(&date[from.min(date.len())..to.min(date.len())])
                            .into_owned()
                    };
                    let link = structure
                        .replace("%year%", &part(0, 4))
                        .replace("%monthnum%", &part(5, 7))
                        .replace("%day%", &part(8, 10))
                        .replace("%hour%", &part(11, 13))
                        .replace("%minute%", &part(14, 16))
                        .replace("%second%", &part(17, 19))
                        .replace("%postname%", &post.name)
                        .replace("%post_id%", &id.to_string())
                        .replace("%category%", category(id));
                    if let Some(link) = self.post_link.borrow().clone() {
                        return Some(link);
                    }
                    let link = link.replace("//", "/");
                    format!("{HOME}/{}", self.user_slash(link.trim_start_matches('/')))
                }
            }
            other => {
                if plain {
                    format!("{HOME}/?{other}={}", post.name)
                } else {
                    let base = self
                        .bases
                        .borrow()
                        .iter()
                        .find(|(t, _)| t == other)
                        .map_or(other.to_owned(), |(_, b)| b.clone());
                    format!(
                        "{HOME}/{}",
                        self.user_slash(&format!("{base}/{}", post.name))
                    )
                }
            }
        })
    }
}

impl Links for FnLinks {
    fn get_permalink(&self, post: &PhpValue) -> Result<PhpValue, QueryError> {
        if let Some(link) = self.permalink_value.borrow().clone() {
            return Ok(link);
        }
        let id = match post {
            PhpValue::Object { properties, .. } => properties
                .iter()
                .find(|(k, _)| *k == php_key("ID"))
                .map_or(0, |(_, v)| to_php_int(v)),
            other => to_php_int(other),
        };
        Ok(self
            .permalink(id)
            .map_or(PhpValue::Bool(false), |link| s(&link)))
    }

    fn user_trailingslashit(
        &self,
        link: &[u8],
        _type_of_url: &[u8],
    ) -> Result<Vec<u8>, QueryError> {
        Ok(self.user_slash(&String::from_utf8_lossy(link)).into_bytes())
    }

    fn trailingslashit(&self, text: &[u8]) -> Vec<u8> {
        let mut out = text.to_vec();
        while matches!(out.last(), Some(b'/' | b'\\')) {
            out.pop();
        }
        out.push(b'/');
        out
    }

    fn redirect(&self, location: &PhpValue, status: i64) -> Result<bool, QueryError> {
        *self.capture.borrow_mut() = Some(super::assoc(vec![
            ("location", location.clone()),
            ("status", PhpValue::Int(status)),
        ]));
        Ok(!self.prevent.get())
    }
}

// ---- the terms ----

/// The terms and taxonomies: the loop's, plus the taxonomies a scenario registers for its post types.
pub struct FnTerms {
    pub inner: LoopTerms,
    pub registered: RefCell<Vec<(String, Vec<String>)>>,
}

impl FnTerms {
    /// The registered taxonomies of `object_type`, added to `base`'s list.
    fn with_registered(&self, base: PhpValue, object_type: &[u8]) -> PhpValue {
        let mut names: Vec<PhpValue> = match base {
            PhpValue::Array(items) => items.into_iter().map(|(_, v)| v).collect(),
            _ => Vec::new(),
        };
        for (taxonomy, types) in self.registered.borrow().iter() {
            if types.iter().any(|t| t.as_bytes() == object_type) {
                names.push(s(taxonomy));
            }
        }
        super::list(names)
    }
}

impl Terms for FnTerms {
    fn get_term(&self, term: &PhpValue, taxonomy: &[u8]) -> Result<PhpValue, QueryError> {
        self.inner.get_term(term, taxonomy)
    }

    fn get_term_by(
        &self,
        field: &PhpValue,
        value: &PhpValue,
        taxonomy: &[u8],
    ) -> Result<PhpValue, QueryError> {
        self.inner.get_term_by(field, value, taxonomy)
    }

    fn sanitize_term_slug(
        &self,
        value: &PhpValue,
        taxonomy: &[u8],
    ) -> Result<PhpValue, QueryError> {
        self.inner.sanitize_term_slug(value, taxonomy)
    }

    fn make_cat_compat(&self, term: &PhpValue) -> Result<PhpValue, QueryError> {
        self.inner.make_cat_compat(term)
    }

    /// `get_taxonomies_for_attachments()`: the loop's, and each registered for `attachment` or `attachment:<mime>`.
    fn taxonomies_for_attachments(&self) -> Result<PhpValue, QueryError> {
        let mut names: Vec<PhpValue> = match self.inner.taxonomies_for_attachments()? {
            PhpValue::Array(items) => items.into_iter().map(|(_, v)| v).collect(),
            _ => Vec::new(),
        };
        for (taxonomy, types) in self.registered.borrow().iter() {
            if types
                .iter()
                .any(|t| t == "attachment" || t.starts_with("attachment:"))
            {
                names.push(s(taxonomy));
            }
        }
        Ok(super::list(names))
    }

    fn object_taxonomies(&self, object_type: &PhpValue) -> Result<PhpValue, QueryError> {
        let base = self.inner.object_taxonomies(object_type)?;
        Ok(match object_type {
            PhpValue::Str(t) => self.with_registered(base, t),
            _ => base,
        })
    }

    fn taxonomy_names(&self) -> Result<Vec<PhpValue>, QueryError> {
        let mut names = self.inner.taxonomy_names()?;
        names.extend(self.registered.borrow().iter().map(|(t, _)| s(t)));
        Ok(names)
    }
}

// ---- the users ----

/// The users: the loop's, plus the ones a scenario adds (`compat_users`), found by login.
pub struct FnUsers {
    pub inner: LoopUsers,
    pub added: RefCell<Vec<(i64, String)>>,
}

impl Users for FnUsers {
    fn is_user_logged_in(&self) -> Result<bool, QueryError> {
        self.inner.is_user_logged_in()
    }

    fn get_current_user_id(&self) -> Result<u64, QueryError> {
        self.inner.get_current_user_id()
    }

    fn current_user_can(
        &self,
        capability: &PhpValue,
        args: &[PhpValue],
    ) -> Result<bool, QueryError> {
        self.inner.current_user_can(capability, args)
    }

    fn get_user_by(&self, field: &[u8], value: &PhpValue) -> Result<PhpValue, QueryError> {
        if field == b"login" {
            let wanted = to_php_string(value);
            if let Some((id, login)) = self
                .added
                .borrow()
                .iter()
                .find(|(_, login)| login.as_bytes() == wanted.as_slice())
            {
                return Ok(PhpValue::Object {
                    class: "WP_User".into(),
                    properties: vec![
                        (php_key("ID"), PhpValue::Int(*id)),
                        (php_key("user_login"), s(login)),
                    ],
                });
            }
        }
        self.inner.get_user_by(field, value)
    }

    fn get_userdata(&self, user_id: &PhpValue) -> Result<PhpValue, QueryError> {
        self.inner.get_userdata(user_id)
    }
}

// ---- the native WP_Query ----

/// posts-contracts' `PostQuery` as the worker binds it: `( new WP_Query() )->query( $args )` on a fresh query through
/// the world's own run side, each call's arguments kept.
#[derive(Default)]
pub struct FnPostQuery {
    pub runner: RefCell<std::rc::Weak<QueryRunnerApi>>,
    /// A fresh `WP_Query`'s state (the recording's baselines), set by the replay.
    pub fresh: RefCell<Option<speedyspec_wp_query_contracts::QueryState>>,
    pub calls: RefCell<Vec<PhpValue>>,
}

impl PostQuery for FnPostQuery {
    fn query(&self, args: PhpValue) -> Result<PhpValue, PostError> {
        self.calls.borrow_mut().push(args.clone());
        let runner = self.runner.borrow().upgrade().expect("the world's runner");
        let mut state = self.fresh.borrow().clone().unwrap_or_default();
        let this = runner.native(HookValue::Str("WP_Query#family".into()));
        runner
            .query_with(&this, &mut state, &args)
            .map_err(|e| PostError::Db(format!("{e:?}")))
    }

    fn get_posts(&self, _args: PhpValue) -> Result<PhpValue, PostError> {
        Err(PostError::Db(
            "the family calls query(), not get_posts()".into(),
        ))
    }
}

// ---- the random numbers ----

/// setup.php's `wp_rand()` (an LCG over `$GLOBALS['compat_rand_state']`) and PHP's `shuffle()` over the MT19937
/// state `mt_srand()` seeds, both restarted at each step's seed as `compat_rand_reset()` restarts them.
pub struct SequenceRandom {
    state: Cell<i64>,
    mt: RefCell<Mt19937>,
    /// The `wp_rand()` draws since the reset.
    pub draws: Cell<usize>,
}

impl Default for SequenceRandom {
    fn default() -> Self {
        SequenceRandom {
            state: Cell::new(20_261_201),
            mt: RefCell::new(Mt19937::new(20_261_201)),
            draws: Cell::new(0),
        }
    }
}

impl SequenceRandom {
    /// `compat_rand_reset( $seed )`: the LCG's state and `mt_srand( $seed )`.
    pub fn reset(&self, seed: i64) {
        self.state.set(seed);
        *self.mt.borrow_mut() = Mt19937::new(seed);
        self.draws.set(0);
    }
}

impl Random for SequenceRandom {
    /// `wp_rand( $min, $max )` as setup.php declares it: the bounds swapped where reversed, the state advanced
    /// (`* 1103515245 + 12345`, mod 2^31), then `$min + $state % ($max - $min + 1)`.
    fn random_between(&self, min: i64, max: i64) -> Result<i64, QueryError> {
        let (min, max) = if max < min { (max, min) } else { (min, max) };
        let state = (self.state.get() * 1_103_515_245 + 12_345) % 2_147_483_648;
        self.state.set(state);
        self.draws.set(self.draws.get() + 1);
        Ok(min + state % (max - min + 1))
    }

    fn shuffle(&self, mut values: Vec<PhpValue>) -> Vec<PhpValue> {
        self.mt.borrow_mut().shuffle(&mut values);
        values
    }
}

// ---- the request ----

/// The request around a step: `is_admin()` (a step's `admin`), `$_SERVER['REQUEST_METHOD']` (`GET` for a request
/// unless it says otherwise; a direct call keeps the last request's), and the main query (`$wp_the_query`) by its
/// marker.
pub struct FnRequest {
    pub hooks: Rc<WpHookApi>,
    pub admin: Cell<bool>,
    pub method: RefCell<Option<Vec<u8>>>,
    pub main: RefCell<HookValue>,
}

impl Request for FnRequest {
    fn is_admin(&self) -> Result<bool, QueryError> {
        Ok(self.admin.get())
    }

    fn is_serving_rest_request(&self) -> Result<bool, QueryError> {
        Ok(false)
    }

    fn get_param_is_empty(&self, _name: &[u8]) -> bool {
        true
    }

    fn is_main_query(&self, query: &HookValue) -> bool {
        *query == *self.main.borrow()
    }

    fn request_method(&self) -> Option<Vec<u8>> {
        self.method.borrow().clone()
    }
}

// ---- the post objects ----

/// The site's posts, and `get_post_type_object()` as the registry holds each type: a `WP_Post_Type` of its
/// properties (`randomable` among them).
pub struct FnPosts {
    pub inner: Rc<LoopPosts>,
    pub registry: Rc<FnRegistry>,
    /// The object cache `_prime_post_parent_id_caches()` fills.
    pub cache: Rc<RecordingCache>,
}

impl PostObjects for FnPosts {
    fn page_by_path(&self, path: &PhpValue, post_type: &[u8]) -> Result<PhpValue, QueryError> {
        self.inner.page_by_path(path, post_type)
    }

    /// `get_post( $post )`: a row object (`$wpdb->get_results()`'s `stdClass`) is the site's post of its ID, as
    /// `sanitize_post( $post, 'raw' )` and `new WP_Post()` leave it; anything else the loop's answer.
    fn get_post(&self, post: &PhpValue) -> Result<PhpValue, QueryError> {
        if let PhpValue::Object { class, properties } = post
            && class == "stdClass"
            && let Some((_, id)) = properties.iter().find(|(k, _)| *k == php_key("ID"))
            && let Some(row) = self.inner.row_of(to_php_int(id))
        {
            return Ok(super::loop_site::wp_post(&row));
        }
        self.inner.get_post(post)
    }

    /// `get_page_children( $page_id, $pages )` (post.php L6608): the pages hashed by parent, then the tree under
    /// `page_id` walked depth first in `$pages`' order.
    fn page_children(&self, page_id: &PhpValue, pages: &PhpValue) -> Result<PhpValue, QueryError> {
        let read = |page: &PhpValue, name: &str| super::loop_site::prop(page, name);
        let pages: Vec<PhpValue> = match pages {
            PhpValue::Array(items) => items.iter().map(|(_, v)| v.clone()).collect(),
            _ => Vec::new(),
        };
        let children = |parent: i64| -> Vec<PhpValue> {
            pages
                .iter()
                .filter(|p| to_php_int(&read(p, "post_parent")) == parent)
                .cloned()
                .collect()
        };
        let mut list = Vec::new();
        let mut to_look: Vec<PhpValue> = children(to_php_int(page_id)).into_iter().rev().collect();
        while let Some(p) = to_look.pop() {
            let id = to_php_int(&read(&p, "ID"));
            list.push(p);
            for child in children(id).into_iter().rev() {
                to_look.push(child);
            }
        }
        Ok(super::list(list))
    }

    fn update_post_author_caches(&self, posts: &PhpValue) -> Result<(), QueryError> {
        self.inner.update_post_author_caches(posts)
    }

    /// `_prime_post_parent_id_caches( $ids )` (post.php L8114): each post's parent at `post_parent:<id>` in the
    /// `posts` group.
    fn prime_parent_id_caches(&self, ids: &[PhpValue]) -> Result<(), QueryError> {
        use speedyspec_wp_object_cache_contracts::ObjectCache;
        for id in ids {
            let id = to_php_int(id);
            if let Some(row) = self.inner.row_of(id) {
                self.cache
                    .add(
                        &HookValue::Str(format!("post_parent:{id}")),
                        HookValue::Int(row.parent),
                        &HookValue::Str("posts".into()),
                        0,
                    )
                    .unwrap();
            }
        }
        Ok(())
    }

    fn post_type_object(&self, post_type: &PhpValue) -> Result<PhpValue, QueryError> {
        let PhpValue::Str(name) = post_type else {
            return Ok(PhpValue::Null);
        };
        Ok(self
            .registry
            .post_type(&String::from_utf8_lossy(name))
            .map_or(PhpValue::Null, |t| PhpValue::Object {
                class: "WP_Post_Type".into(),
                properties: t.properties().to_vec(),
            }))
    }
}

// ---- $wp_rewrite, the headers and the running hook ----

/// `$wp_rewrite` under the scenario's structure: pretty permalinks where there is one, the random base (`random`
/// unless a step sets it), whether post permalinks share it (`/%postname%/` after the root), and each flush counted.
pub struct FnRewrite {
    pub links: Rc<FnLinks>,
    pub random_base: RefCell<String>,
    pub flushes: Cell<usize>,
}

impl RewriteRules for FnRewrite {
    fn using_permalinks(&self) -> Result<bool, QueryError> {
        Ok(!self.links.structure.borrow().is_empty())
    }

    fn random_base(&self) -> Result<Vec<u8>, QueryError> {
        Ok(self.random_base.borrow().clone().into_bytes())
    }

    fn post_permalinks_share_random_base(&self) -> Result<bool, QueryError> {
        let structure = self.links.structure.borrow();
        let rest = structure
            .strip_prefix("/index.php/")
            .or_else(|| structure.strip_prefix('/'));
        Ok(matches!(rest, Some("%postname%" | "%postname%/")))
    }

    fn flush_rewrite_rules(&self, _hard: bool) -> Result<(), QueryError> {
        self.flushes.set(self.flushes.get() + 1);
        Ok(())
    }
}

/// The response's headers as `headers_list()` reports them: `nocache_headers()`' two, and each `header()`.
#[derive(Default)]
pub struct FnResponses {
    pub sent: RefCell<Vec<String>>,
}

impl Responses for FnResponses {
    fn nocache_headers(&self) -> Result<(), QueryError> {
        let mut sent = self.sent.borrow_mut();
        sent.push("Expires: Wed, 11 Jan 1984 05:00:00 GMT".into());
        sent.push("Cache-Control: no-cache, must-revalidate, max-age=0, no-store, private".into());
        Ok(())
    }

    fn headers_sent(&self) -> bool {
        false
    }

    fn header(&self, line: &[u8]) -> Result<(), QueryError> {
        self.sent
            .borrow_mut()
            .push(String::from_utf8_lossy(line).into_owned());
        Ok(())
    }
}

/// `current_action()`: the hook a `do_action` step runs, else none.
#[derive(Default)]
pub struct FnHookRegistry {
    pub current: RefCell<Option<String>>,
}

impl HookRegistry for FnHookRegistry {
    fn remove_all_filters(&self, _hook: &[u8]) -> Result<(), QueryError> {
        Ok(())
    }

    fn query_current_filter(&self) -> PhpValue {
        self.query_current_action()
    }

    fn query_current_action(&self) -> PhpValue {
        self.current
            .borrow()
            .as_ref()
            .map_or(PhpValue::Bool(false), |hook| s(hook))
    }
}

// ---- the world ----

/// One scenario's world.
pub struct FnWorld {
    pub hooks: Rc<WpHookApi>,
    pub options: Rc<TestOptions>,
    pub globals: Rc<MemoryGlobals>,
    pub posts: Rc<LoopPosts>,
    pub notices: Rc<LoopNotices>,
    pub wpdb: Rc<FnWpdb>,
    pub cache: Rc<RecordingCache>,
    pub clock: Rc<FrozenClock>,
    pub registry: Rc<FnRegistry>,
    pub links: Rc<FnLinks>,
    pub capture: Rc<RefCell<Option<PhpValue>>>,
    pub terms: Rc<FnTerms>,
    pub request: Rc<FnRequest>,
    pub random: Rc<SequenceRandom>,
    pub rewrite: Rc<FnRewrite>,
    pub responses: Rc<FnResponses>,
    pub registry_hooks: Rc<FnHookRegistry>,
    pub users: Rc<FnUsers>,
    pub post_query: Rc<FnPostQuery>,
    pub runner: Rc<QueryRunnerApi>,
    pub loop_api: Rc<QueryLoopApi>,
    pub redirect: RedirectApi,
    pub random_content: RandomContentApi,
    pub family: PostFamilyApi,
}

impl FnWorld {
    pub fn new() -> FnWorld {
        let hooks = super::hooks();
        hooks
            .add_filter(
                &HookName::from("sanitize_title"),
                Callback::rust("sanitize_title_with_dashes", sanitize_title_with_dashes),
                &HookValue::Int(10),
                3,
            )
            .unwrap();
        let options = Rc::new(TestOptions::default());
        for (name, value) in [
            ("posts_per_page", "5"),
            ("posts_per_rss", "4"),
            ("comments_per_page", "3"),
            ("show_on_front", "posts"),
            ("page_on_front", "0"),
            ("page_for_posts", "0"),
            ("wp_page_for_privacy_policy", "32"),
            ("permalink_structure", ""),
        ] {
            options.force(name, HookValue::Str(value.into()));
        }
        let globals: Rc<MemoryGlobals> = Rc::default();
        let notices = Rc::new(LoopNotices::default());
        let posts = Rc::new(LoopPosts {
            posts: RefCell::new(fn_posts()),
            globals: globals.clone(),
            notices: notices.clone(),
        });
        let wpdb = Rc::new(FnWpdb::default());
        let registry = Rc::new(FnRegistry::default());
        let request = Rc::new(FnRequest {
            hooks: hooks.clone(),
            admin: Cell::new(false),
            method: RefCell::new(None),
            main: RefCell::new(HookValue::Null),
        });
        let cache = Rc::new(RecordingCache::default());
        let terms = Rc::new(FnTerms {
            inner: LoopTerms {
                run: RunTerms::default(),
            },
            registered: RefCell::new(Vec::new()),
        });
        let users = Rc::new(FnUsers {
            inner: LoopUsers,
            added: RefCell::new(Vec::new()),
        });
        let ports = ParserPorts {
            hooks: hooks.clone(),
            wpdb: wpdb.clone(),
            options: options.clone(),
            tax_query: Rc::new(RunTaxQuery::default()),
            terms: terms.clone(),
            users: users.clone(),
            posts: Rc::new(FnPosts {
                inner: posts.clone(),
                registry: registry.clone(),
                cache: cache.clone(),
            }),
            request: request.clone(),
            formatting: Rc::new(SiteFormatting {
                hooks: hooks.clone(),
            }),
            translator: Rc::new(SiteTranslator {
                hooks: hooks.clone(),
            }),
            objects: Rc::new(PlainObjects),
            strings: Rc::new(SiteStrings),
        };
        let clock = Rc::new(FrozenClock::default());
        let registry_hooks = Rc::new(FnHookRegistry::default());
        let meta = Rc::new(MetaQueryApi::new(
            ports.hooks.clone(),
            ports.wpdb.clone(),
            Rc::new(WpdbMetaTables::new(ports.wpdb.clone(), false)),
        ));
        let date = {
            let (hooks, wpdb, options, notices) = (
                ports.hooks.clone(),
                ports.wpdb.clone(),
                ports.options.clone(),
                notices.clone(),
            );
            Rc::new(move || {
                DateQueryApi::new(
                    hooks.clone(),
                    wpdb.clone(),
                    options.clone(),
                    Rc::new(TestDates::new(Rc::new(Default::default()))),
                    Rc::new(TestEscaper::default()),
                    notices.clone(),
                    false,
                )
            }) as Rc<dyn Fn() -> DateQueryApi>
        };
        let parser = Rc::new(QueryParserApi::new(ports.clone()));
        let runner = Rc::new(QueryRunnerApi::new(
            parser,
            RunnerPorts {
                parser: ports,
                cache: cache.clone(),
                comments: Rc::new(NoComments),
                post_types: registry.clone(),
                post_statuses: registry.clone(),
                clock: clock.clone(),
                stickies: Rc::new(NoStickies),
                l10n: Rc::new(SetupStrings {
                    hooks: hooks.clone(),
                }),
                mime_types: Rc::new(NoMimeTypes),
                sql: Rc::new(RecorderSqlText),
                microtime: clock.clone(),
                menus: Rc::new(NoMenuItems),
                registry_hooks: registry_hooks.clone(),
                notices: notices.clone(),
                meta,
                date,
            },
        ));
        let capture: Rc<RefCell<Option<PhpValue>>> = Rc::default();
        let links = Rc::new(FnLinks {
            structure: RefCell::new(String::new()),
            posts: posts.clone(),
            capture: capture.clone(),
            prevent: Cell::new(false),
            post_link: RefCell::new(None),
            permalink_value: RefCell::new(None),
            bases: RefCell::new(vec![("quote".into(), "quotes".into())]),
        });
        let random = Rc::new(SequenceRandom::default());
        let rewrite = Rc::new(FnRewrite {
            links: links.clone(),
            random_base: RefCell::new("random".into()),
            flushes: Cell::new(0),
        });
        let responses = Rc::new(FnResponses::default());
        let surface = || SurfacePorts {
            globals: globals.clone(),
            links: links.clone(),
            rewrite: rewrite.clone(),
            responses: responses.clone(),
            random: random.clone(),
        };
        let loop_api = Rc::new(QueryLoopApi::new(runner.clone(), surface()));
        let redirect = RedirectApi::new(runner.clone(), surface());
        let random_content = RandomContentApi::new(runner.clone(), surface());
        let post_query = Rc::new(FnPostQuery::default());
        *post_query.runner.borrow_mut() = Rc::downgrade(&runner);
        let family = PostFamilyApi::new(runner.clone(), surface(), post_query.clone());
        FnWorld {
            hooks,
            options,
            globals,
            posts,
            notices,
            wpdb,
            cache,
            clock,
            registry,
            links,
            capture,
            terms,
            request,
            random,
            rewrite,
            responses,
            registry_hooks,
            users,
            post_query,
            runner,
            loop_api,
            redirect,
            random_content,
            family,
        }
    }
}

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
    PostStatusObject, PostStatuses, PostType, PostTypeName, PostTypes,
};
use speedyspec_wp_query::{
    DateQueryApi, MemoryGlobals, MetaQueryApi, NoComments, NoHookRegistry, NoMenuItems,
    NoMimeTypes, NoResponses, NoRewriteRules, NoStickies, ParserPorts, PlainObjects, QueryLoopApi,
    QueryParserApi, QueryRunnerApi, RedirectApi, RunnerPorts, SeededRandom, SurfacePorts,
    WpdbMetaTables,
};
use speedyspec_wp_query_contracts::{Links, QueryError, SqlText};

use super::date::{TestDates, TestEscaper, TestOptions};
use super::loop_site::{
    LoopNotices, LoopPost, LoopPosts, LoopRequest, LoopTerms, LoopUsers, loop_posts,
};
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
    pub statuses: Vec<PostStatusObject>,
}

impl Default for FnRegistry {
    fn default() -> Self {
        FnRegistry {
            post_types: RefCell::new(fn_post_types()),
            statuses: run_post_statuses(),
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
            .iter()
            .find(|s| s.name().as_str() == name)
            .cloned()
    }

    fn statuses(&self) -> Vec<PostStatusObject> {
        self.statuses.clone()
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
#[derive(Default)]
pub struct FnWpdb {
    pub prepared: super::TestWpdb,
    script: RefCell<Vec<Statement>>,
    /// The function's own statements, in the order they ran.
    pub ran: RefCell<Vec<Vec<u8>>>,
    /// The statements that ran with no recorded answer.
    pub missing: RefCell<Vec<Vec<u8>>>,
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
            Answer::Ids(ids) => ids.iter().map(|id| one(id.to_string())).collect(),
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
        let sql = RecorderSqlText
            .remove_placeholder_escape(sql)
            .expect("the escape removed");
        if !port_statement(&sql) {
            self.ran.borrow_mut().push(sql.clone());
        }
        let mut script = self.script.borrow_mut();
        match script.iter().position(|st| st.sql == sql) {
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
                        .replace("%category%", "uncategorized");
                    format!("{HOME}{}", self.user_slash(&link))
                }
            }
            other => {
                if plain {
                    format!("{HOME}/?{other}={}", post.name)
                } else {
                    let base = if other == "quote" { "quotes" } else { other };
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
    pub runner: Rc<QueryRunnerApi>,
    pub loop_api: Rc<QueryLoopApi>,
    pub redirect: RedirectApi,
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
        let ports = ParserPorts {
            hooks: hooks.clone(),
            wpdb: wpdb.clone(),
            options: options.clone(),
            tax_query: Rc::new(RunTaxQuery::default()),
            terms: Rc::new(LoopTerms {
                run: RunTerms::default(),
            }),
            users: Rc::new(LoopUsers),
            posts: posts.clone(),
            request: Rc::new(LoopRequest {
                hooks: hooks.clone(),
            }),
            formatting: Rc::new(SiteFormatting {
                hooks: hooks.clone(),
            }),
            translator: Rc::new(SiteTranslator {
                hooks: hooks.clone(),
            }),
            objects: Rc::new(PlainObjects),
            strings: Rc::new(SiteStrings),
        };
        let cache = Rc::new(RecordingCache::default());
        let clock = Rc::new(FrozenClock::default());
        let registry = Rc::new(FnRegistry::default());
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
                registry_hooks: Rc::new(NoHookRegistry),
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
        });
        let surface = || SurfacePorts {
            globals: globals.clone(),
            links: links.clone(),
            rewrite: Rc::new(NoRewriteRules),
            responses: Rc::new(NoResponses),
            random: Rc::new(SeededRandom::default()),
        };
        let loop_api = Rc::new(QueryLoopApi::new(runner.clone(), surface()));
        let redirect = RedirectApi::new(runner.clone(), surface());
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
            runner,
            loop_api,
            redirect,
        }
    }
}

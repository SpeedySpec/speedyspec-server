//! compat/query-loop's site as the loop replay's doubles answer it: the posts (phase 3's seed, the area's own rows and
//! the posts a scenario inserts), the users, terms, taxonomies, post types and options, the request's default feed
//! through its filter, the notices as setup.php reports them, and the world that holds them with a
//! [`QueryLoopApi`] over them ([`CursorWorld`]).

use std::cell::RefCell;
use std::rc::Rc;

use speedyspec_php_serialize::semantics::to_php_int;
use speedyspec_php_serialize::{PhpKey, PhpValue, to_hook_value};
use speedyspec_wp_hooks::WpHookApi;
use speedyspec_wp_hooks_contracts::{Callback, HookName, HookValue};
use speedyspec_wp_query::{MemoryGlobals, ParserPorts, PlainObjects, QueryLoopApi};
use speedyspec_wp_query_contracts::{
    Globals, Notices, PostObjects, QueryError, Request, Terms, Users,
};

use super::cursor::{neutral_runner_over, surface_over};
use super::date::TestOptions;
use super::run::ReplyWpdb;
use super::run_site::{RunTaxQuery, RunTerms};
use super::site::{
    RUN_BASE, RunPost, SiteFormatting, SiteStrings, SiteTranslator, gmdate, run_posts,
    sanitize_title_with_dashes,
};
use super::{assoc, s};

/// A post of the loop's site: every `wp_posts` column the loop reads.
#[derive(Clone, Debug)]
pub struct LoopPost {
    pub id: i64,
    pub post_type: String,
    pub status: String,
    pub author: i64,
    pub parent: i64,
    pub name: String,
    pub title: String,
    pub content: String,
    pub excerpt: String,
    pub date: String,
    /// `post_modified`: the row's own date (`compat_run_date()` of its minute), which a later `post_date` leaves.
    pub modified: String,
    pub menu_order: i64,
    pub comment_count: i64,
    pub password: String,
}

impl From<RunPost> for LoopPost {
    fn from(post: RunPost) -> Self {
        let modified = row(post.id, "post", "publish", 1).modified;
        LoopPost {
            id: post.id,
            post_type: post.post_type.into(),
            status: post.status.into(),
            author: post.author,
            parent: post.parent,
            name: post.name,
            title: post.title,
            content: post.content,
            excerpt: post.excerpt,
            date: post.date,
            modified,
            menu_order: post.menu_order,
            comment_count: post.comment_count,
            password: post.password.into(),
        }
    }
}

/// `compat_run_post_row()`'s defaults for post `id` (`compat_run_minute()`'s date), as `compat_base_post_row()` and
/// `compat_base_post_fields()` start from them.
pub fn row(id: i64, post_type: &str, status: &str, author: i64) -> LoopPost {
    let minute = if (70..=74).contains(&id) {
        id - 70
    } else {
        id + 10
    };
    LoopPost {
        id,
        post_type: post_type.into(),
        status: status.into(),
        author,
        parent: 0,
        name: format!("post-{id}"),
        title: format!("Title {id}"),
        content: format!("Content {id}"),
        excerpt: String::new(),
        date: gmdate(RUN_BASE + 60 * minute),
        modified: gmdate(RUN_BASE + 60 * minute),
        menu_order: 0,
        comment_count: 0,
        password: String::new(),
    }
}

/// compat/query-loop's posts: phase 3's, then `compat_base_seed()`'s (80-84, 32, 90-95).
pub fn loop_posts() -> Vec<LoopPost> {
    let mut posts: Vec<LoopPost> = run_posts().into_iter().map(LoopPost::from).collect();
    for (id, author, content) in [
        (
            80,
            1,
            "Page 0<!--nextpage-->Page 1<!--nextpage-->Page 2<!--nextpage-->Page 3",
        ),
        (
            81,
            3,
            "<!--nextpage-->Page 1<!--nextpage-->Page 2<!--nextpage-->Page 3",
        ),
        (
            82,
            1,
            "Page 0\n<!--nextpage-->\nPage 1\nhas a line break\n<!--nextpage-->Page 2<!--nextpage-->\n\nPage 3",
        ),
        (
            83,
            3,
            "<!-- wp:paragraph -->\n<p>A</p>\n<!-- /wp:paragraph -->\n\n<!-- wp:nextpage -->\n<!--nextpage-->\n<!-- /wp:nextpage -->\n\n<!-- wp:paragraph -->\n<p>B</p>\n<!-- /wp:paragraph -->",
        ),
        (
            84,
            1,
            "<!-- wp:nextpage --><!--nextpage--><!-- /wp:nextpage -->Lead\n<!--nextpage-->",
        ),
    ] {
        let mut post = row(id, "post", "publish", author);
        post.content = content.into();
        if id == 80 {
            post.date = "1980-09-09 06:30:00".into();
        }
        posts.push(post);
    }
    let mut privacy = row(32, "page", "publish", 1);
    privacy.name = "privacy-policy".into();
    privacy.title = "Privacy Policy".into();
    posts.push(privacy);
    for (id, status) in [
        (90, "publish"),
        (91, "publish"),
        (92, "publish"),
        (93, "publish"),
        (94, "draft"),
        (95, "publish"),
    ] {
        let mut quote = row(id, "quote", status, 1);
        quote.name = format!("quote-{id}");
        quote.title = format!("Quote {id}");
        if id == 95 {
            quote.password = "secret".into();
        }
        posts.push(quote);
    }
    posts.sort_by_key(|p| p.id);
    posts
}

/// A plain object of `class` with `properties` in order.
pub fn object(class: &str, properties: Vec<(&str, PhpValue)>) -> PhpValue {
    PhpValue::Object {
        class: class.into(),
        properties: properties
            .into_iter()
            .map(|(k, v)| (PhpKey::Str(k.as_bytes().to_vec()), v))
            .collect(),
    }
}

/// `WP_Post`'s properties in declaration order, with the defaults `new WP_Post()` holds.
const WP_POST_FIELDS: [&str; 24] = [
    "ID",
    "post_author",
    "post_date",
    "post_date_gmt",
    "post_content",
    "post_title",
    "post_excerpt",
    "post_status",
    "comment_status",
    "ping_status",
    "post_password",
    "post_name",
    "to_ping",
    "pinged",
    "post_modified",
    "post_modified_gmt",
    "post_content_filtered",
    "post_parent",
    "guid",
    "menu_order",
    "post_type",
    "post_mime_type",
    "comment_count",
    "filter",
];

/// `new WP_Post()`'s default for `field`.
fn post_default(field: &str) -> PhpValue {
    match field {
        "ID" | "post_parent" | "menu_order" => PhpValue::Int(0),
        "post_author" | "comment_count" => s("0"),
        "post_date" | "post_date_gmt" | "post_modified" | "post_modified_gmt" => {
            s("0000-00-00 00:00:00")
        }
        "post_status" => s("publish"),
        "comment_status" | "ping_status" => s("open"),
        "post_type" => s("post"),
        _ => s(""),
    }
}

/// A post as `get_post()` gives it: a `WP_Post`, its columns typed as `sanitize_post_field()` leaves them.
pub fn wp_post(post: &LoopPost) -> PhpValue {
    let id = post.id.to_string();
    object(
        "WP_Post",
        vec![
            ("ID", PhpValue::Int(post.id)),
            ("post_author", s(&post.author.to_string())),
            ("post_date", s(&post.date)),
            ("post_date_gmt", s(&post.date)),
            ("post_content", s(&post.content)),
            ("post_title", s(&post.title)),
            ("post_excerpt", s(&post.excerpt)),
            ("post_status", s(&post.status)),
            ("comment_status", s("open")),
            ("ping_status", s("open")),
            ("post_password", s(&post.password)),
            ("post_name", s(&post.name)),
            ("to_ping", s("")),
            ("pinged", s("")),
            ("post_modified", s(&post.modified)),
            ("post_modified_gmt", s(&post.modified)),
            ("post_content_filtered", s("")),
            ("post_parent", PhpValue::Int(post.parent)),
            ("guid", s(&format!("http://example.org/?p={id}"))),
            ("menu_order", PhpValue::Int(post.menu_order)),
            ("post_type", s(&post.post_type)),
            ("post_mime_type", s("")),
            ("comment_count", s(&post.comment_count.to_string())),
            ("filter", s("raw")),
        ],
    )
}

/// `new WP_Post( (object) $fields )`: `WP_Post`'s defaults with each given field over them (the constructor copies
/// them as they are).
pub fn wp_post_from(fields: &[(PhpKey, PhpValue)]) -> PhpValue {
    let mut properties: Vec<(PhpKey, PhpValue)> = WP_POST_FIELDS
        .iter()
        .map(|f| (PhpKey::Str(f.as_bytes().to_vec()), post_default(f)))
        .collect();
    for (k, v) in fields {
        match properties.iter_mut().find(|(n, _)| n == k) {
            Some(slot) => slot.1 = v.clone(),
            None => properties.push((k.clone(), v.clone())),
        }
    }
    PhpValue::Object {
        class: "WP_Post".into(),
        properties,
    }
}

/// A property of a plain object.
pub fn prop(value: &PhpValue, name: &str) -> PhpValue {
    match value {
        PhpValue::Object { properties, .. } => properties
            .iter()
            .find(|(k, _)| *k == PhpKey::Str(name.as_bytes().to_vec()))
            .map_or(PhpValue::Null, |(_, v)| v.clone()),
        _ => PhpValue::Null,
    }
}

/// The site's posts and `$GLOBALS['post']` (for `get_post()` of nothing).
pub struct LoopPosts {
    pub posts: RefCell<Vec<LoopPost>>,
    pub globals: Rc<MemoryGlobals>,
    pub notices: Rc<LoopNotices>,
}

impl LoopPosts {
    /// A post by ID as `get_post()` gives it, or null.
    pub fn post(&self, id: i64) -> PhpValue {
        self.posts
            .borrow()
            .iter()
            .find(|p| p.id == id)
            .map_or(PhpValue::Null, wp_post)
    }

    /// compat_change's `insert_post`: `compat_base_post_fields()`'s row (dated 2016-12-04 by default), replacing a
    /// post with that ID.
    pub fn insert(&self, fields: &[(PhpKey, PhpValue)]) {
        let get = |name: &str| {
            fields
                .iter()
                .find(|(k, _)| *k == PhpKey::Str(name.as_bytes().to_vec()))
                .map(|(_, v)| v.clone())
        };
        let text = |v: PhpValue| {
            String::from_utf8_lossy(&speedyspec_php_serialize::semantics::to_php_string(&v))
                .into_owned()
        };
        let id = to_php_int(&get("ID").expect("an inserted post's ID"));
        let mut post = row(
            id,
            &get("post_type").map_or("post".into(), text),
            &get("post_status").map_or("publish".into(), text),
            get("post_author").map_or(1, |a| to_php_int(&a)),
        );
        post.date = get("post_date").map_or("2016-12-04 00:00:00".into(), text);
        // compat_base_post_fields() dates the row's modification as its creation.
        post.modified = post.date.clone();
        if let Some(v) = get("post_name") {
            post.name = text(v);
        }
        if let Some(v) = get("post_title") {
            post.title = text(v);
        }
        if let Some(v) = get("post_content") {
            post.content = text(v);
        }
        if let Some(v) = get("post_excerpt") {
            post.excerpt = text(v);
        }
        if let Some(v) = get("post_parent") {
            post.parent = to_php_int(&v);
        }
        if let Some(v) = get("menu_order") {
            post.menu_order = to_php_int(&v);
        }
        if let Some(v) = get("post_password") {
            post.password = text(v);
        }
        let mut posts = self.posts.borrow_mut();
        posts.retain(|p| p.id != id);
        posts.push(post);
        posts.sort_by_key(|p| p.id);
    }
}

/// The post types the area registers (create_initial_post_types()'s, `book`, `wptests_pt` and `quote`).
const POST_TYPES: [&str; 18] = [
    "post",
    "page",
    "attachment",
    "revision",
    "nav_menu_item",
    "custom_css",
    "customize_changeset",
    "oembed_cache",
    "user_request",
    "wp_block",
    "wp_template",
    "wp_template_part",
    "wp_global_styles",
    "wp_navigation",
    "wp_font_family",
    "wp_font_face",
    "book",
    "quote",
];

impl PostObjects for LoopPosts {
    /// `get_page_by_path( $path, OBJECT, $post_type )` (post.php L6050): among the posts of that type or
    /// attachments whose slug is the path's last segment and whose parents are its earlier segments up to a
    /// top-level post, the first of `post_type`, else the last.
    fn page_by_path(&self, path: &PhpValue, post_type: &[u8]) -> Result<PhpValue, QueryError> {
        let path = speedyspec_php_serialize::semantics::to_php_string(path);
        let segments: Vec<&[u8]> = path
            .split(|b| *b == b'/')
            .filter(|p| !p.is_empty())
            .collect();
        let Some((last, parents)) = segments.split_last() else {
            return Ok(PhpValue::Null);
        };
        let posts = self.posts.borrow();
        let types = [post_type, b"attachment".as_slice()];
        let chain_matches = |post: &LoopPost| {
            let mut parent = post.parent;
            for segment in parents.iter().rev() {
                let Some(p) = posts.iter().find(|q| q.id == parent) else {
                    return false;
                };
                if p.name.as_bytes() != *segment || !types.contains(&p.post_type.as_bytes()) {
                    return false;
                }
                parent = p.parent;
            }
            parent == 0
        };
        let candidates: Vec<&LoopPost> = posts
            .iter()
            .filter(|p| {
                p.name.as_bytes() == *last
                    && types.contains(&p.post_type.as_bytes())
                    && chain_matches(p)
            })
            .collect();
        let found = candidates
            .iter()
            .find(|p| p.post_type.as_bytes() == post_type)
            .or(candidates.last());
        Ok(found.map_or(PhpValue::Null, |p| wp_post(p)))
    }

    /// `get_post( $post )`: `$GLOBALS['post']` for an empty one; a `WP_Post` as it is; any other object a new
    /// `WP_Post` of its properties (`ID` cast to int); anything else `(int)`-cast to the post (null for none).
    fn get_post(&self, post: &PhpValue) -> Result<PhpValue, QueryError> {
        let mut post = post.clone();
        if speedyspec_php_serialize::semantics::is_empty(&post)
            && let Some(global) = self.globals.read_global("post")?
            && !matches!(global, PhpValue::Null)
        {
            post = global;
        }
        Ok(match &post {
            PhpValue::Object { class, .. } if class == "WP_Post" => post.clone(),
            PhpValue::Object { properties, .. } => {
                let mut fields = properties.clone();
                for (k, v) in &mut fields {
                    if *k == PhpKey::Str(b"ID".to_vec()) {
                        *v = PhpValue::Int(to_php_int(v));
                    }
                }
                wp_post_from(&fields)
            }
            other => self.post(to_php_int(other)),
        })
    }

    /// `update_post_author_caches( $posts )` (post.php L8288): `wp_list_pluck( $posts, 'post_author' )`, whose
    /// `WP_List_Util::pluck()` raises `_doing_it_wrong()` for each entry that is neither an object nor an array; the
    /// cache it primes is the doubles' own.
    fn update_post_author_caches(&self, posts: &PhpValue) -> Result<(), QueryError> {
        if let PhpValue::Array(items) = posts {
            for (_, post) in items {
                if !matches!(post, PhpValue::Object { .. } | PhpValue::Array(_)) {
                    self.notices.doing_it_wrong(
                        "WP_List_Util::pluck",
                        b"Values for the input array must be either objects or arrays.",
                        "6.2.0",
                    );
                }
            }
        }
        Ok(())
    }

    /// `get_post_type_object( $post_type )`: a `WP_Post_Type` with its `name` for a registered type, else null.
    fn post_type_object(&self, post_type: &PhpValue) -> Result<PhpValue, QueryError> {
        Ok(match post_type {
            PhpValue::Str(name) if POST_TYPES.iter().any(|t| t.as_bytes() == name.as_slice()) => {
                object("WP_Post_Type", vec![("name", post_type.clone())])
            }
            _ => PhpValue::Null,
        })
    }
}

/// The seed's users (compat/query-run's): ID, login.
const USERS: [(i64, &str); 5] = [
    (1, "admin"),
    (2, "editor"),
    (3, "author"),
    (4, "subscriber"),
    (5, "contrib"),
];

/// A seeded user as `get_userdata()` gives it: a `WP_User` with `ID`, `user_login`, `user_nicename`, and `nickname`
/// as its `__get()` reads the meta the seed never wrote (`''`).
pub fn wp_user(id: i64) -> PhpValue {
    USERS
        .iter()
        .find(|(i, _)| *i == id)
        .map_or(PhpValue::Bool(false), |(id, login)| {
            object(
                "WP_User",
                vec![
                    ("ID", PhpValue::Int(*id)),
                    ("user_login", s(login)),
                    ("user_nicename", s(login)),
                    ("nickname", s("")),
                ],
            )
        })
}

/// The seed's users: nobody logged in; `get_user_by()` by slug, login or id and `get_userdata()`.
pub struct LoopUsers;

impl Users for LoopUsers {
    fn is_user_logged_in(&self) -> Result<bool, QueryError> {
        Ok(false)
    }

    fn get_current_user_id(&self) -> Result<u64, QueryError> {
        Ok(0)
    }

    fn current_user_can(
        &self,
        _capability: &PhpValue,
        _args: &[PhpValue],
    ) -> Result<bool, QueryError> {
        Ok(false)
    }

    fn get_user_by(&self, field: &[u8], value: &PhpValue) -> Result<PhpValue, QueryError> {
        let wanted = speedyspec_php_serialize::semantics::to_php_string(value);
        Ok(match field {
            b"slug" | b"login" => USERS
                .iter()
                .find(|(_, login)| login.as_bytes() == wanted.as_slice())
                .map_or(PhpValue::Bool(false), |(id, _)| wp_user(*id)),
            b"id" | b"ID" => wp_user(to_php_int(value)),
            _ => PhpValue::Bool(false),
        })
    }

    fn get_userdata(&self, user_id: &PhpValue) -> Result<PhpValue, QueryError> {
        Ok(wp_user(to_php_int(user_id)))
    }
}

/// The term functions: phase 3's, with the taxonomies the area registers.
pub struct LoopTerms {
    pub run: RunTerms,
}

impl Terms for LoopTerms {
    fn get_term(&self, term: &PhpValue, taxonomy: &[u8]) -> Result<PhpValue, QueryError> {
        self.run.get_term(term, taxonomy)
    }

    fn get_term_by(
        &self,
        field: &PhpValue,
        value: &PhpValue,
        taxonomy: &[u8],
    ) -> Result<PhpValue, QueryError> {
        self.run.get_term_by(field, value, taxonomy)
    }

    fn sanitize_term_slug(
        &self,
        value: &PhpValue,
        taxonomy: &[u8],
    ) -> Result<PhpValue, QueryError> {
        self.run.sanitize_term_slug(value, taxonomy)
    }

    fn make_cat_compat(&self, term: &PhpValue) -> Result<PhpValue, QueryError> {
        self.run.make_cat_compat(term)
    }

    fn taxonomies_for_attachments(&self) -> Result<PhpValue, QueryError> {
        self.run.taxonomies_for_attachments()
    }

    fn object_taxonomies(&self, object_type: &PhpValue) -> Result<PhpValue, QueryError> {
        self.run.object_taxonomies(object_type)
    }

    /// `array_keys( $wp_taxonomies )`: create_initial_taxonomies()'s, then `testtax`, `wptests_tax` and `noqv`.
    fn taxonomy_names(&self) -> Result<Vec<PhpValue>, QueryError> {
        Ok([
            "category",
            "post_tag",
            "nav_menu",
            "link_category",
            "post_format",
            "wp_theme",
            "wp_template_part_area",
            "wp_pattern_category",
            "testtax",
            "wptests_tax",
            "noqv",
        ]
        .iter()
        .map(|t| s(t))
        .collect())
    }
}

/// The request: not the admin, not REST, no `$_GET`; `get_default_feed()` through its `default_feed` filter.
pub struct LoopRequest {
    pub hooks: Rc<WpHookApi>,
}

impl Request for LoopRequest {
    fn is_admin(&self) -> Result<bool, QueryError> {
        Ok(false)
    }

    fn is_serving_rest_request(&self) -> Result<bool, QueryError> {
        Ok(false)
    }

    fn get_param_is_empty(&self, _name: &[u8]) -> bool {
        true
    }

    fn is_main_query(&self, _query: &HookValue) -> bool {
        false
    }

    /// `get_default_feed()` (feed.php L80): `default_feed`'s answer, `rss2` for `rss`.
    fn default_feed(&self) -> Result<PhpValue, QueryError> {
        let feed = self
            .hooks
            .apply_filters(
                &HookName::from("default_feed"),
                HookValue::Str("rss2".into()),
                Vec::new(),
            )
            .map_err(|e| QueryError::Hook(e.message))?;
        let feed = super::cursor::php(&feed);
        Ok(if feed == s("rss") { s("rss2") } else { feed })
    }
}

/// The notices as setup.php's recorders report them: `{deprecated, replacement, version}` and `{function, message,
/// version}`, in order.
#[derive(Default)]
pub struct LoopNotices {
    pub kept: RefCell<Vec<PhpValue>>,
}

impl Notices for LoopNotices {
    fn doing_it_wrong(&self, function: &str, message: &[u8], version: &str) {
        self.kept.borrow_mut().push(assoc(vec![
            ("function", s(function)),
            ("message", PhpValue::Str(message.to_vec())),
            ("version", s(version)),
        ]));
    }

    fn query_deprecated_argument(
        &self,
        function: &str,
        version: &str,
        message: &[u8],
    ) -> Result<(), QueryError> {
        self.kept.borrow_mut().push(assoc(vec![
            ("deprecated_argument", s(function)),
            ("message", PhpValue::Str(message.to_vec())),
            ("version", s(version)),
        ]));
        Ok(())
    }

    fn query_deprecated_function(
        &self,
        function: &str,
        version: &str,
        replacement: &[u8],
    ) -> Result<(), QueryError> {
        self.kept.borrow_mut().push(assoc(vec![
            ("deprecated", s(function)),
            ("replacement", PhpValue::Str(replacement.to_vec())),
            ("version", s(version)),
        ]));
        Ok(())
    }
}

/// One scenario's world: the hooks, options, globals and site doubles, and the loop over them.
pub struct CursorWorld {
    pub hooks: Rc<WpHookApi>,
    pub options: Rc<TestOptions>,
    pub globals: Rc<MemoryGlobals>,
    pub posts: Rc<LoopPosts>,
    pub notices: Rc<LoopNotices>,
    pub api: Rc<QueryLoopApi>,
}

impl CursorWorld {
    pub fn new() -> CursorWorld {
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
            posts: RefCell::new(loop_posts()),
            globals: globals.clone(),
            notices: notices.clone(),
        });
        let ports = ParserPorts {
            hooks: hooks.clone(),
            wpdb: Rc::new(ReplyWpdb::new(&[])),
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
        let runner = neutral_runner_over(ports, notices.clone());
        let api = Rc::new(QueryLoopApi::new(runner, surface_over(globals.clone())));
        CursorWorld {
            hooks,
            options,
            globals,
            posts,
            notices,
            api,
        }
    }

    /// `compat_run_options( $options )`: each option set as MySQL holds it (a string, the page ids sanitized), a null
    /// one deleted.
    pub fn set_options(&self, options: &PhpValue) {
        if let PhpValue::Array(items) = options {
            for (k, v) in items {
                let name = String::from_utf8_lossy(&match k {
                    PhpKey::Str(n) => n.clone(),
                    PhpKey::Int(i) => i.to_string().into_bytes(),
                })
                .into_owned();
                // `sanitize_option()` makes the page ids absint() (formatting.php, 7.2-RC2).
                let value = match v {
                    PhpValue::Null => HookValue::Bool(false),
                    other if matches!(name.as_str(), "page_on_front" | "page_for_posts") => {
                        HookValue::Str(to_php_int(other).unsigned_abs().to_string())
                    }
                    other => to_hook_value(&s(&String::from_utf8_lossy(
                        &speedyspec_php_serialize::semantics::to_php_string(other),
                    ))),
                };
                self.options.force(&name, value);
            }
        }
    }
}

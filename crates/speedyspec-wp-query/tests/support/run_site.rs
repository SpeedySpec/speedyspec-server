//! compat/query-run/setup.php's site as `get_posts()`'s ports see it before the `WHERE`: the post objects (the
//! seeded posts, and each registered post type's object with its `query_var`, `hierarchical` and `cap`), the users
//! (five, one per role, with compat_run_roles()'s capabilities), the terms (query-parse's seed, which the run seed
//! shares, with the run's object taxonomies) and a tax query whose SQL is a marker ([`TAX_JOIN`], [`TAX_WHERE`]) a
//! replay matches as a wildcard, since the SQL is `WP_Tax_Query`'s, which the taxonomy port owns.

use std::cell::Cell;
use std::rc::Rc;

use speedyspec_php_serialize::semantics::to_php_int;
use speedyspec_php_serialize::{PhpKey, PhpValue};
use speedyspec_wp_hooks_contracts::{HookValue, Key};
use speedyspec_wp_query_contracts::{
    ParsedTaxQuery, PostObjects, QueryError, QueryVarTaxonomy, TaxQuery, Terms, Users,
};

use super::site::{Lookups, RunPost, SiteTaxQuery, SiteTerms, run_posts};
use super::{assoc, list, php_key, s};

/// The tax query's `join` in a replay: where it stands in `$join`, the recording holds `WP_Tax_Query`'s.
pub const TAX_JOIN: &str = "\u{1}TAX JOIN\u{1}";

/// The tax query's `where` in a replay.
pub const TAX_WHERE: &str = "\u{1}TAX WHERE\u{1}";

/// An object of `class` with `properties` in order.
fn object(class: &str, properties: Vec<(&str, PhpValue)>) -> PhpValue {
    PhpValue::Object {
        class: class.into(),
        properties: properties
            .into_iter()
            .map(|(k, v)| (PhpKey::Str(k.as_bytes().to_vec()), v))
            .collect(),
    }
}

/// A seeded post as `get_post()` gives it: a `WP_Post` with the columns the run reads.
pub fn run_wp_post(post: &RunPost) -> PhpValue {
    object(
        "WP_Post",
        vec![
            ("ID", PhpValue::Int(post.id)),
            ("post_author", s(&post.author.to_string())),
            ("post_date", s(&post.date)),
            ("post_title", s(&post.title)),
            ("post_status", s(post.status)),
            ("post_name", s(&post.name)),
            ("post_parent", PhpValue::Int(post.parent)),
            ("post_type", s(post.post_type)),
            ("post_mime_type", s(post.mime_type)),
        ],
    )
}

/// A registered post type's object (create_initial_post_types() and setup.php's two): `None` for an unregistered
/// name.
fn post_type_named(name: &str) -> Option<PhpValue> {
    // name, hierarchical, query_var (false where the type has none), has_archive, the capability type's plural.
    let (hierarchical, query_var, has_archive, plural): (bool, Option<&str>, bool, &str) =
        match name {
            "post"
            | "attachment"
            | "revision"
            | "nav_menu_item"
            | "custom_css"
            | "customize_changeset"
            | "oembed_cache"
            | "user_request"
            | "wp_block"
            | "wp_template"
            | "wp_template_part"
            | "wp_global_styles"
            | "wp_navigation"
            | "wp_font_family"
            | "wp_font_face" => (false, None, false, "posts"),
            "page" => (true, None, false, "pages"),
            "book" => (false, Some("book"), true, "posts"),
            "wptests_pt" => (false, Some("wptests_pt"), false, "posts"),
            _ => return None,
        };
    Some(object(
        "WP_Post_Type",
        vec![
            ("name", s(name)),
            ("hierarchical", PhpValue::Bool(hierarchical)),
            ("query_var", query_var.map_or(PhpValue::Bool(false), s)),
            ("has_archive", PhpValue::Bool(has_archive)),
            (
                "cap",
                object(
                    "stdClass",
                    vec![
                        ("edit_others_posts", s(&format!("edit_others_{plural}"))),
                        ("read_private_posts", s(&format!("read_private_{plural}"))),
                    ],
                ),
            ),
        ],
    ))
}

/// What `get_posts()` asked of the posts seam after its request, in order: the cache priming, `get_post_status()`
/// and the term meta lazy loader.
#[derive(Clone, Debug, PartialEq)]
pub enum PortCall {
    /// `_prime_post_caches( $ids, $update_term_cache, $update_meta_cache )`.
    Prime(Vec<PhpValue>, bool, bool),
    /// `update_post_caches( $posts, $post_type, $update_term_cache, $update_meta_cache )`.
    Update(PhpValue, PhpValue, bool, bool),
    /// `_prime_post_parent_id_caches( $ids )`.
    PrimeParents(Vec<PhpValue>),
    /// `wp_queue_posts_for_term_meta_lazyload( $posts )`.
    Lazy(PhpValue),
}

/// The hooks the WordPress code behind a port call fires, which the posts seam's double does not run: what a
/// `hooks-*` recording holds inside that call.
///
/// - `_prime_post_caches()` and `update_post_caches()`: `update_meta_cache()` (`sanitize_key`,
///   `update_post_metadata_cache`) and `update_object_term_cache()`'s `wp_get_object_terms()`, whose `WP_Term_Query`
///   fires its own filters, its meta query's `get_meta_sql` (for `term`), its cache salt's
///   `wp_cache_set_last_changed` (for `terms`), and `get_term` and `get_{taxonomy}` for each term it builds;
/// - `wp_queue_posts_for_term_meta_lazyload()`: the lazy loader's `metadata_lazyloader_queued_objects`;
/// - `_prime_post_parent_id_caches()`: none.
pub fn port_hooks(port: &str) -> &'static [&'static str] {
    match port {
        "_prime_post_caches" | "update_post_caches" => &[
            "sanitize_key",
            "update_post_metadata_cache",
            "wp_get_object_terms_args",
            "get_terms_defaults",
            "parse_term_query",
            "pre_get_terms",
            "get_terms_args",
            "get_terms_orderby",
            "list_terms_exclusions",
            "get_meta_sql",
            "get_terms_fields",
            "terms_clauses",
            "terms_pre_query",
            "wp_cache_set_last_changed",
            "get_term",
            "get_category",
            "get_post_tag",
            "get_post_format",
            "get_testtax",
            "get_wptests_tax",
            "get_noqv",
            "get_terms",
            "get_object_terms",
            "wp_get_object_terms",
        ],
        "wp_queue_posts_for_term_meta_lazyload" => &["metadata_lazyloader_queued_objects"],
        _ => &[],
    }
}

/// The posts seam over the run seed: the seed's posts as `get_post()` gives them (with what the scenarios'
/// `compat_mutate` steps changed or deleted), `get_post_status()` as post.php answers it, and the cache priming
/// noted rather than run (its statements are the seam's, which the replay counts but does not run); the post
/// parents' cache is primed into the shared object cache, as `_prime_post_parent_id_caches()` primes it.
#[derive(Default)]
pub struct RunPosts {
    /// The fields `update_post` changed, by post.
    pub changed: std::cell::RefCell<Vec<(i64, String, PhpValue)>>,
    /// The posts `delete_post` deleted.
    pub deleted: std::cell::RefCell<Vec<i64>>,
    /// What `get_posts()` asked, in order, each with the number of statements the step had run before it.
    pub calls: std::cell::RefCell<Vec<(usize, PortCall)>>,
    /// The step's statement count ([`ScriptedWpdb::count`](super::run::ScriptedWpdb::count)).
    pub position: Option<Rc<Cell<usize>>>,
    /// The object cache the post parents are primed into.
    pub cache: Option<Rc<dyn speedyspec_wp_object_cache_contracts::ObjectCache>>,
    /// The replay's hook log, where each call marks that a port ran ([`HookEntry::Port`](super::run::HookEntry)).
    pub log: Option<Rc<std::cell::RefCell<Vec<super::run::HookEntry>>>>,
}

/// `WP_Post`'s properties the run reads, in its declaration order, with their defaults.
const POST_FIELDS: [&str; 9] = [
    "ID",
    "post_author",
    "post_date",
    "post_title",
    "post_status",
    "post_name",
    "post_parent",
    "post_type",
    "post_mime_type",
];

impl RunPosts {
    /// A seeded post as the site holds it now: `None` where it is not seeded or was deleted.
    pub fn post(&self, id: i64) -> Option<PhpValue> {
        if self.deleted.borrow().contains(&id) {
            return None;
        }
        let post = run_posts().into_iter().find(|p| p.id == id)?;
        let mut object = run_wp_post(&post);
        if let PhpValue::Object { properties, .. } = &mut object {
            for (changed, name, value) in self.changed.borrow().iter() {
                if *changed == id
                    && let Some(slot) = properties.iter_mut().find(|(k, _)| *k == php_key(name))
                {
                    slot.1 = value.clone();
                }
            }
        }
        Some(object)
    }

    /// `new WP_Post( sanitize_post( $object, 'raw' ) )` of an object that is not a `WP_Post`: its properties over
    /// `WP_Post`'s defaults, `ID` and `post_parent` cast to int, as `sanitize_post_field()` casts them.
    fn from_object(properties: &[(PhpKey, PhpValue)]) -> PhpValue {
        let default = |name: &str| match name {
            "ID" | "post_parent" => PhpValue::Int(0),
            "post_author" => s("0"),
            "post_date" => s("0000-00-00 00:00:00"),
            "post_status" => s("publish"),
            "post_type" => s("post"),
            _ => s(""),
        };
        let fields = POST_FIELDS
            .iter()
            .map(|name| {
                let value = properties
                    .iter()
                    .find(|(k, _)| *k == php_key(name))
                    .map_or_else(|| default(name), |(_, v)| v.clone());
                let value = match *name {
                    "ID" | "post_parent" => PhpValue::Int(to_php_int(&value)),
                    _ => value,
                };
                (*name, value)
            })
            .collect();
        object("WP_Post", fields)
    }

    fn note(&self, call: PortCall) {
        if let Some(log) = &self.log {
            let name = match &call {
                PortCall::Prime(..) => "_prime_post_caches",
                PortCall::Update(..) => "update_post_caches",
                PortCall::PrimeParents(..) => "_prime_post_parent_id_caches",
                PortCall::Lazy(..) => "wp_queue_posts_for_term_meta_lazyload",
            };
            log.borrow_mut().push(super::run::HookEntry::Port(name));
        }
        let at = self.position.as_ref().map_or(0, |p| p.get());
        self.calls.borrow_mut().push((at, call));
    }
}

impl PostObjects for RunPosts {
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
        let posts = run_posts();
        let types = [post_type, b"attachment".as_slice()];
        let chain_matches = |post: &RunPost| {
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
        let candidates: Vec<&RunPost> = posts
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
        Ok(found.map_or(PhpValue::Null, |p| run_wp_post(p)))
    }

    /// `get_post( $post )`: a `WP_Post` as it is, any other object as a new `WP_Post` of its properties, and
    /// anything else `(int)`-cast to the seeded post (null for 0, an unseeded or a deleted one).
    fn get_post(&self, post: &PhpValue) -> Result<PhpValue, QueryError> {
        Ok(match post {
            PhpValue::Object { class, .. } if class == "WP_Post" => post.clone(),
            PhpValue::Object { properties, .. } => Self::from_object(properties),
            other => self.post(to_php_int(other)).unwrap_or(PhpValue::Null),
        })
    }

    /// `get_post_status( $post )` (post.php L1298): false for no post; an attachment's `inherit` is its parent's
    /// status (`publish` when unattached, the parent missing, or itself), and an attachment's other status but
    /// `private`, `trash` and `auto-draft` is `publish`.
    fn post_status(&self, post: &PhpValue) -> Result<PhpValue, QueryError> {
        let post = self.get_post(post)?;
        let PhpValue::Object { properties, .. } = &post else {
            return Ok(PhpValue::Bool(false));
        };
        let get = |name: &str| {
            properties
                .iter()
                .find(|(k, _)| *k == php_key(name))
                .map_or(PhpValue::Null, |(_, v)| v.clone())
        };
        let status = get("post_status");
        if get("post_type") != s("attachment") {
            return Ok(status);
        }
        if status == s("inherit") {
            let parent = get("post_parent");
            if parent == PhpValue::Int(0)
                || self.get_post(&parent)? == PhpValue::Null
                || get("ID") == parent
            {
                return Ok(s("publish"));
            }
            let parent_status = self.post_status(&parent)?;
            assert!(
                parent_status != s("trash"),
                "a trashed attachment parent reads _wp_trash_meta_status, which the seed lacks"
            );
            return Ok(parent_status);
        }
        if ![s("private"), s("trash"), s("auto-draft")].contains(&status) {
            return Ok(s("publish"));
        }
        Ok(status)
    }

    fn prime_post_caches(
        &self,
        ids: &[PhpValue],
        terms: bool,
        meta: bool,
    ) -> Result<(), QueryError> {
        self.note(PortCall::Prime(ids.to_vec(), terms, meta));
        Ok(())
    }

    /// `_prime_post_parent_id_caches( $ids )` (post.php L8769): the `post_parent:N` keys the cache lacks, for the
    /// posts the site has, added to the `posts` group as ints.
    fn prime_parent_id_caches(&self, ids: &[PhpValue]) -> Result<(), QueryError> {
        self.note(PortCall::PrimeParents(ids.to_vec()));
        let Some(cache) = &self.cache else {
            return Ok(());
        };
        let group = HookValue::Str("posts".into());
        let mut data = Vec::new();
        for id in ids {
            let id = to_php_int(id);
            let key = format!("post_parent:{id}");
            if cache
                .get(&HookValue::Str(key.clone()), &group, false)
                .unwrap()
                .is_some()
            {
                continue;
            }
            if let Some(PhpValue::Object { properties, .. }) = self.post(id) {
                let parent = properties
                    .iter()
                    .find(|(k, _)| *k == php_key("post_parent"))
                    .map_or(0, |(_, v)| to_php_int(v));
                data.push((Key::Str(key), HookValue::Int(parent)));
            }
        }
        if !data.is_empty() {
            cache.add_multiple(data, &group, 0).unwrap();
        }
        Ok(())
    }

    fn update_post_caches(
        &self,
        posts: &PhpValue,
        post_type: &PhpValue,
        terms: bool,
        meta: bool,
    ) -> Result<(), QueryError> {
        self.note(PortCall::Update(
            posts.clone(),
            post_type.clone(),
            terms,
            meta,
        ));
        Ok(())
    }

    fn queue_term_meta_lazyload(&self, posts: &PhpValue) -> Result<(), QueryError> {
        self.note(PortCall::Lazy(posts.clone()));
        Ok(())
    }

    /// `get_post_type_object( $post_type )`: null for anything but a registered type's name.
    fn post_type_object(&self, post_type: &PhpValue) -> Result<PhpValue, QueryError> {
        Ok(match post_type {
            PhpValue::Str(name) => std::str::from_utf8(name)
                .ok()
                .and_then(post_type_named)
                .unwrap_or(PhpValue::Null),
            _ => PhpValue::Null,
        })
    }
}

/// compat_run_roles()'s capabilities.
fn run_role_caps(role: &str) -> Vec<&'static str> {
    let author = vec![
        "upload_files",
        "edit_posts",
        "edit_published_posts",
        "publish_posts",
        "read",
        "delete_posts",
        "delete_published_posts",
    ];
    let mut editor = author.clone();
    editor.extend([
        "moderate_comments",
        "manage_categories",
        "manage_links",
        "unfiltered_html",
        "edit_others_posts",
        "edit_pages",
        "edit_others_pages",
        "edit_published_pages",
        "publish_pages",
        "delete_pages",
        "delete_others_pages",
        "delete_published_pages",
        "delete_others_posts",
        "delete_private_posts",
        "edit_private_posts",
        "read_private_posts",
        "delete_private_pages",
        "edit_private_pages",
        "read_private_pages",
    ]);
    let mut administrator = editor.clone();
    administrator.extend([
        "switch_themes",
        "edit_themes",
        "activate_plugins",
        "edit_plugins",
        "edit_users",
        "edit_files",
        "manage_options",
        "import",
        "list_users",
        "delete_users",
        "create_users",
    ]);
    match role {
        "administrator" => administrator,
        "editor" => editor,
        "author" => author,
        "contributor" => vec!["edit_posts", "read", "delete_posts"],
        "subscriber" => vec!["read"],
        _ => Vec::new(),
    }
}

/// The seeded users: ID, login (also the nicename) and role.
const RUN_USERS: [(i64, &str, &str); 5] = [
    (1, "admin", "administrator"),
    (2, "editor", "editor"),
    (3, "author", "author"),
    (4, "subscriber", "subscriber"),
    (5, "contrib", "contributor"),
];

/// The user functions over the run seed, with the step's current user; `edit_post` and `read_post` (and their page
/// forms) are mapped to primitive capabilities as `map_meta_cap()` maps them (capabilities.php, 7.2-RC2), over the
/// posts seam.
#[derive(Default)]
pub struct RunUsers {
    pub current: Cell<i64>,
    pub posts: Option<Rc<RunPosts>>,
    /// Each `current_user_can( $capability, ...$args )` asked with arguments (a meta capability), in order.
    pub checks: std::cell::RefCell<Vec<(String, Vec<PhpValue>)>>,
}

impl RunUsers {
    /// Whether the current user's role has the primitive `capability`.
    fn has(&self, capability: &str) -> bool {
        RUN_USERS
            .iter()
            .find(|(id, _, _)| *id == self.current.get())
            .is_some_and(|(_, _, role)| run_role_caps(role).contains(&capability))
    }

    /// `map_meta_cap( $cap, $user_id, $post_id )` for `edit_post` and `read_post` (`map_meta_cap` is on for every
    /// post type the seed registers; a page's capabilities are `*_pages`, every other type's `*_posts`).
    fn post_caps(&self, cap: &str, post: &PhpValue) -> Vec<String> {
        let Some(posts) = &self.posts else {
            return vec!["do_not_allow".into()];
        };
        let Ok(PhpValue::Object { properties, .. }) = posts.get_post(post) else {
            return vec!["do_not_allow".into()];
        };
        let get = |name: &str| {
            properties
                .iter()
                .find(|(k, _)| *k == php_key(name))
                .map_or(PhpValue::Null, |(_, v)| v.clone())
        };
        let text = |v: PhpValue| {
            String::from_utf8_lossy(&speedyspec_php_serialize::semantics::to_php_string(&v))
                .into_owned()
        };
        let post_type = text(get("post_type"));
        if post_type_named(&post_type).is_none() {
            return vec!["edit_others_posts".into()];
        }
        let plural = if post_type == "page" {
            "pages"
        } else {
            "posts"
        };
        let status = text(get("post_status"));
        let author = to_php_int(&get("post_author"));
        let own = author != 0 && author == self.current.get();
        if cap == "read" {
            let status_name = text(posts.post_status(post).unwrap_or(PhpValue::Bool(false)));
            let Some(status_obj) = super::site::run_post_statuses()
                .into_iter()
                .find(|s| s.name().as_str() == status_name)
            else {
                return vec!["edit_others_posts".into()];
            };
            let flag = |name: &str| {
                status_obj
                    .get(name)
                    .is_some_and(|v| !speedyspec_php_serialize::semantics::is_empty(v))
            };
            if flag("public") || own {
                return vec!["read".into()];
            }
            if flag("private") {
                return vec![format!("read_private_{plural}")];
            }
            return self.post_caps("edit", post);
        }
        let published = matches!(status.as_str(), "publish" | "future");
        if own {
            assert!(
                status != "trash",
                "a trashed post's edit_post reads _wp_trash_meta_status"
            );
            if published {
                vec![format!("edit_published_{plural}")]
            } else {
                vec![format!("edit_{plural}")]
            }
        } else {
            let mut caps = vec![format!("edit_others_{plural}")];
            if published {
                caps.push(format!("edit_published_{plural}"));
            } else if status == "private" {
                caps.push(format!("edit_private_{plural}"));
            }
            caps
        }
    }
}

impl Users for RunUsers {
    fn is_user_logged_in(&self) -> Result<bool, QueryError> {
        Ok(self.current.get() != 0)
    }

    fn get_current_user_id(&self) -> Result<u64, QueryError> {
        Ok(self.current.get() as u64)
    }

    fn current_user_can(
        &self,
        capability: &PhpValue,
        args: &[PhpValue],
    ) -> Result<bool, QueryError> {
        let capability = String::from_utf8_lossy(
            &speedyspec_php_serialize::semantics::to_php_string(capability),
        )
        .into_owned();
        if !args.is_empty() {
            self.checks
                .borrow_mut()
                .push((capability.clone(), args.to_vec()));
        }
        let caps = match (capability.as_str(), args.first()) {
            ("edit_post" | "edit_page", Some(post)) => self.post_caps("edit", post),
            ("read_post" | "read_page", Some(post)) => self.post_caps("read", post),
            ("edit_post" | "edit_page" | "read_post" | "read_page", None) => {
                vec!["do_not_allow".into()]
            }
            (other, _) => vec![other.to_owned()],
        };
        Ok(caps.iter().all(|c| self.has(c)))
    }

    fn get_user_by(&self, field: &[u8], value: &PhpValue) -> Result<PhpValue, QueryError> {
        let wanted = speedyspec_php_serialize::semantics::to_php_string(value);
        let found = RUN_USERS.iter().find(|(id, login, _)| match field {
            b"slug" | b"login" => login.as_bytes() == wanted.as_slice(),
            b"id" | b"ID" => *id == to_php_int(value),
            _ => false,
        });
        Ok(found.map_or(PhpValue::Bool(false), |(id, login, _)| {
            object(
                "WP_User",
                vec![
                    ("ID", PhpValue::Int(*id)),
                    ("user_login", s(login)),
                    ("user_nicename", s(login)),
                ],
            )
        }))
    }

    fn get_userdata(&self, user_id: &PhpValue) -> Result<PhpValue, QueryError> {
        self.get_user_by(b"id", user_id)
    }
}

/// The term functions: query-parse's (the same terms), with the run's object taxonomies (`testtax` on attachments,
/// `wptests_tax` on books).
pub struct RunTerms {
    pub site: SiteTerms,
}

impl Default for RunTerms {
    fn default() -> Self {
        RunTerms {
            site: SiteTerms {
                lookups: Rc::new(Lookups::default()),
            },
        }
    }
}

impl Terms for RunTerms {
    fn get_term(&self, term: &PhpValue, taxonomy: &[u8]) -> Result<PhpValue, QueryError> {
        self.site.get_term(term, taxonomy)
    }

    fn get_term_by(
        &self,
        field: &PhpValue,
        value: &PhpValue,
        taxonomy: &[u8],
    ) -> Result<PhpValue, QueryError> {
        self.site.get_term_by(field, value, taxonomy)
    }

    fn sanitize_term_slug(
        &self,
        value: &PhpValue,
        taxonomy: &[u8],
    ) -> Result<PhpValue, QueryError> {
        self.site.sanitize_term_slug(value, taxonomy)
    }

    fn make_cat_compat(&self, term: &PhpValue) -> Result<PhpValue, QueryError> {
        self.site.make_cat_compat(term)
    }

    fn taxonomies_for_attachments(&self) -> Result<PhpValue, QueryError> {
        Ok(list(vec![s("testtax")]))
    }

    fn object_taxonomies(&self, object_type: &PhpValue) -> Result<PhpValue, QueryError> {
        let taxonomies: &[&str] = match object_type {
            PhpValue::Str(t) if t == b"post" => &[
                "category",
                "post_tag",
                "post_format",
                "testtax",
                "wptests_tax",
                "noqv",
            ],
            PhpValue::Str(t) if t == b"book" => &["wptests_tax"],
            _ => &[],
        };
        Ok(list(taxonomies.iter().map(|t| s(t)).collect()))
    }
}

/// The taxonomy API: query-parse's `new WP_Tax_Query()` (the same rules), and SQL that is the markers where the
/// query has clauses, `WP_Tax_Query::get_sql()`'s empty pieces where it has none.
#[derive(Default)]
pub struct RunTaxQuery {
    pub site: SiteTaxQuery,
}

impl TaxQuery for RunTaxQuery {
    fn query_var_taxonomies(&self) -> Result<Vec<QueryVarTaxonomy>, QueryError> {
        self.site.query_var_taxonomies()
    }

    fn build(&self, tax_query: &PhpValue) -> Result<Option<ParsedTaxQuery>, QueryError> {
        self.site.build(tax_query)
    }

    fn get_sql(
        &self,
        tax_query: &PhpValue,
        _primary_table: &[u8],
        _primary_id_column: &[u8],
    ) -> Result<PhpValue, QueryError> {
        let queries = match tax_query {
            PhpValue::Object { properties, .. } => properties
                .iter()
                .find(|(k, _)| *k == php_key("queries"))
                .map(|(_, v)| v.clone()),
            _ => None,
        };
        let clauses = queries.is_some_and(|q| match q {
            PhpValue::Array(items) => items.iter().any(|(k, _)| *k != php_key("relation")),
            _ => false,
        });
        Ok(if clauses {
            assoc(vec![("join", s(TAX_JOIN)), ("where", s(TAX_WHERE))])
        } else {
            assoc(vec![("join", s("")), ("where", s(""))])
        })
    }
}

/// `date_create( $text, new DateTimeZone( $tz ) )` for the run's dates: `Y-m-d`, `Y-m-d H:i` and `Y-m-d H:i:s` in
/// UTC (the run's zone, `+00:00` as `wp_timezone_string()` gives it), and `now` the frozen clock. Anything else
/// fails the replay with its text, so a step that needs more says so.
pub struct RunDates;

impl speedyspec_wp_query_contracts::DateParser for RunDates {
    fn parse(&self, text: &[u8], timezone: &[u8]) -> Result<Option<String>, QueryError> {
        assert!(
            matches!(timezone, b"+00:00" | b"UTC"),
            "the run's zone is UTC, not {:?}",
            String::from_utf8_lossy(timezone)
        );
        let text = std::str::from_utf8(text).expect("a UTF-8 date");
        if text == "now" {
            return Ok(Some(super::site::gmdate(super::site::RUN_CLOCK)));
        }
        let digits =
            |part: &str, n: usize| part.len() == n && part.bytes().all(|b| b.is_ascii_digit());
        let (date, time) = text.split_once(' ').unwrap_or((text, "00:00:00"));
        let ymd: Vec<&str> = date.split('-').collect();
        let hms: Vec<&str> = time.split(':').collect();
        let ok = ymd.len() == 3
            && digits(ymd[0], 4)
            && digits(ymd[1], 2)
            && digits(ymd[2], 2)
            && (2..=3).contains(&hms.len())
            && hms.iter().all(|p| digits(p, 2));
        assert!(ok, "no run answer for date_create( {text:?} )");
        Ok(Some(format!(
            "{date} {}:{}:{}",
            hms[0],
            hms[1],
            hms.get(2).copied().unwrap_or("00")
        )))
    }
}

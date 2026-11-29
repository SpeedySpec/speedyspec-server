//! compat/query-parse/setup.php's site as the parser's ports see it: the seed (posts, terms, users, taxonomies and
//! post types, by ID and slug) and a double of each port answering from it, the way WordPress's own functions
//! answer for that seed. The request double is set per step, the tax query double per step from the recording.

use std::cell::{Cell, RefCell};

use speedyspec_php_serialize::semantics::to_php_int;
use std::rc::Rc;

use speedyspec_php_serialize::{PhpKey, PhpValue, from_hook_value, to_hook_value};
use speedyspec_wp_hooks::WpHookApi;
use speedyspec_wp_hooks_contracts::{HookError, HookName, HookValue};
use speedyspec_wp_query_contracts::{
    Formatting, ObjectStrings, ParsedTaxQuery, PostObjects, QueryError, QueryVarTaxonomy, Request,
    TaxQuery, Terms, Translator, Users,
};

use super::parse::{entries, field};
use super::{assoc, list, php_key, s};

/// A seeded post: ID, type, name, parent and title (setup.php's `compat_query_seed()`).
pub struct SeedPost {
    pub id: i64,
    pub post_type: &'static str,
    pub name: &'static str,
    pub parent: i64,
    pub title: &'static str,
}

/// The seeded posts, by ID.
pub const POSTS: [SeedPost; 10] = [
    SeedPost {
        id: 1,
        post_type: "post",
        name: "hello-world",
        parent: 0,
        title: "Hello world",
    },
    SeedPost {
        id: 2,
        post_type: "page",
        name: "about",
        parent: 0,
        title: "About",
    },
    SeedPost {
        id: 3,
        post_type: "page",
        name: "team",
        parent: 2,
        title: "Team",
    },
    SeedPost {
        id: 10,
        post_type: "page",
        name: "front",
        parent: 0,
        title: "Front",
    },
    SeedPost {
        id: 11,
        post_type: "page",
        name: "blog",
        parent: 0,
        title: "Blog",
    },
    SeedPost {
        id: 12,
        post_type: "page",
        name: "privacy-policy",
        parent: 0,
        title: "Privacy Policy",
    },
    SeedPost {
        id: 13,
        post_type: "attachment",
        name: "photo",
        parent: 0,
        title: "photo",
    },
    SeedPost {
        id: 14,
        post_type: "post",
        name: "photo",
        parent: 0,
        title: "photo",
    },
    SeedPost {
        id: 15,
        post_type: "post",
        name: "2-clash",
        parent: 0,
        title: "2 clash",
    },
    SeedPost {
        id: 16,
        post_type: "book",
        name: "about",
        parent: 0,
        title: "About the book",
    },
];

/// A seeded term (a `term_taxonomy_id` equals its `term_id`).
pub struct SeedTerm {
    pub id: i64,
    pub name: &'static str,
    pub slug: &'static str,
    pub taxonomy: &'static str,
    pub parent: i64,
}

/// The seeded terms, by ID.
pub const TERMS: [SeedTerm; 7] = [
    SeedTerm {
        id: 1,
        name: "Uncategorized",
        slug: "uncategorized",
        taxonomy: "category",
        parent: 0,
    },
    SeedTerm {
        id: 5,
        name: "Cat A",
        slug: "cat-a",
        taxonomy: "category",
        parent: 0,
    },
    SeedTerm {
        id: 6,
        name: "Tag A",
        slug: "tag-a",
        taxonomy: "post_tag",
        parent: 0,
    },
    SeedTerm {
        id: 7,
        name: "Tax Slug 2",
        slug: "tax-slug2",
        taxonomy: "testtax",
        parent: 0,
    },
    SeedTerm {
        id: 8,
        name: "Parent",
        slug: "parent",
        taxonomy: "wptests_tax",
        parent: 0,
    },
    SeedTerm {
        id: 9,
        name: "Child",
        slug: "child",
        taxonomy: "wptests_tax",
        parent: 8,
    },
    SeedTerm {
        id: 10,
        name: "No query var",
        slug: "noqv-term",
        taxonomy: "noqv",
        parent: 0,
    },
];

/// A seeded user: ID, login, nicename and role.
pub struct SeedUser {
    pub id: i64,
    pub login: &'static str,
    pub nicename: &'static str,
    pub role: &'static str,
}

/// The seeded users, by ID.
pub const USERS: [SeedUser; 3] = [
    SeedUser {
        id: 1,
        login: "compat",
        nicename: "compat",
        role: "administrator",
    },
    SeedUser {
        id: 2,
        login: "user-a",
        nicename: "user-a",
        role: "author",
    },
    SeedUser {
        id: 3,
        login: "clash",
        nicename: "2-clash",
        role: "author",
    },
];

/// The seeded roles' capabilities (the `wp_user_roles` option), in their order.
pub fn role_caps(role: &str) -> &'static [&'static str] {
    match role {
        "administrator" => &[
            "read",
            "edit_posts",
            "edit_others_posts",
            "publish_posts",
            "read_private_posts",
            "edit_pages",
            "read_private_pages",
            "manage_options",
        ],
        "author" => &[
            "read",
            "edit_posts",
            "edit_published_posts",
            "publish_posts",
        ],
        _ => &[],
    }
}

/// The taxonomies `get_taxonomies( array(), 'objects' )` lists, in registration order: WordPress's own
/// (`create_initial_taxonomies()`), then `testtax`, `wptests_tax` and `noqv`.
pub fn taxonomies() -> Vec<QueryVarTaxonomy> {
    let tax = |name: &str, query_var: Option<&str>, hierarchical_rewrite: bool| QueryVarTaxonomy {
        name: s(name),
        query_var: query_var.map_or(PhpValue::Bool(false), s),
        hierarchical_rewrite,
    };
    vec![
        tax("category", Some("category_name"), true),
        tax("post_tag", Some("tag"), false),
        tax("nav_menu", None, false),
        tax("link_category", None, false),
        tax("post_format", Some("post_format"), false),
        tax("wp_theme", None, false),
        tax("wp_template_part_area", None, false),
        tax("wp_pattern_category", None, false),
        tax("testtax", Some("testtax"), false),
        tax("wptests_tax", Some("wptests_tax"), true),
        tax("noqv", None, false),
    ]
}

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

/// A seeded post as `get_post()` returns it: a `WP_Post` with the row's fields, as WordPress fills them.
pub fn wp_post(post: &SeedPost) -> PhpValue {
    let day = format!("{:02}", post.id);
    let attachment = post.post_type == "attachment";
    object(
        "WP_Post",
        vec![
            ("ID", PhpValue::Int(post.id)),
            ("post_author", s("1")),
            ("post_date", s(&format!("2026-01-{day} 10:00:00"))),
            ("post_date_gmt", s(&format!("2026-01-{day} 08:00:00"))),
            ("post_content", s(&format!("Content {}", post.id))),
            ("post_title", s(post.title)),
            ("post_excerpt", s("")),
            (
                "post_status",
                s(if attachment { "inherit" } else { "publish" }),
            ),
            ("comment_status", s("open")),
            ("ping_status", s("open")),
            ("post_password", s("")),
            ("post_name", s(post.name)),
            ("to_ping", s("")),
            ("pinged", s("")),
            ("post_modified", s(&format!("2026-02-{day} 10:00:00"))),
            ("post_modified_gmt", s(&format!("2026-02-{day} 08:00:00"))),
            ("post_content_filtered", s("")),
            ("post_parent", PhpValue::Int(post.parent)),
            ("guid", s(&format!("http://example.org/?p={}", post.id))),
            ("menu_order", PhpValue::Int(0)),
            ("post_type", s(post.post_type)),
            (
                "post_mime_type",
                s(if attachment { "image/jpeg" } else { "" }),
            ),
            ("comment_count", s("0")),
            ("filter", s("raw")),
        ],
    )
}

/// A seeded term as `get_term()` returns it, with `_make_cat_compat()`'s properties already on a category, as
/// the recording reports the queried term (the double does not re-implement `_make_cat_compat()`).
pub fn wp_term(term: &SeedTerm) -> PhpValue {
    let mut properties = vec![
        ("term_id", PhpValue::Int(term.id)),
        ("name", s(term.name)),
        ("slug", s(term.slug)),
        ("term_group", PhpValue::Int(0)),
        ("term_taxonomy_id", PhpValue::Int(term.id)),
        ("taxonomy", s(term.taxonomy)),
        ("description", s(&format!("About {}", term.slug))),
        ("parent", PhpValue::Int(term.parent)),
        ("count", PhpValue::Int(1)),
        ("filter", s("raw")),
    ];
    if term.taxonomy == "category" {
        properties.extend([
            ("cat_ID", PhpValue::Int(term.id)),
            ("category_count", PhpValue::Int(1)),
            ("category_description", s(&format!("About {}", term.slug))),
            ("cat_name", s(term.name)),
            ("category_nicename", s(term.slug)),
            ("category_parent", PhpValue::Int(term.parent)),
        ]);
    }
    object("WP_Term", properties)
}

/// A seeded user as `get_userdata()` returns it: a `WP_User` with its row, role and capabilities.
pub fn wp_user(user: &SeedUser) -> PhpValue {
    let mut display = user.login.to_owned();
    display[..1].make_ascii_uppercase();
    let data = object(
        "stdClass",
        vec![
            ("ID", s(&user.id.to_string())),
            ("user_login", s(user.login)),
            ("user_pass", s("")),
            ("user_nicename", s(user.nicename)),
            ("user_email", s(&format!("{}@example.org", user.login))),
            ("user_url", s("")),
            ("user_registered", s("2026-01-01 00:00:00")),
            ("user_activation_key", s("")),
            ("user_status", s("0")),
            ("display_name", s(&display)),
        ],
    );
    let mut allcaps: Vec<(&str, PhpValue)> = role_caps(user.role)
        .iter()
        .map(|c| (*c, PhpValue::Bool(true)))
        .collect();
    allcaps.push((user.role, PhpValue::Bool(true)));
    object(
        "WP_User",
        vec![
            ("data", data),
            ("ID", PhpValue::Int(user.id)),
            ("caps", assoc(vec![(user.role, PhpValue::Bool(true))])),
            ("cap_key", s("wp_capabilities")),
            ("roles", list(vec![s(user.role)])),
            ("allcaps", assoc(allcaps)),
            ("filter", PhpValue::Null),
        ],
    )
}

/// A value's text, for matching a slug or ID.
fn text(value: &PhpValue) -> Vec<u8> {
    speedyspec_php_serialize::semantics::to_php_string(value)
}

/// The posts seam over the seed.
pub struct SitePosts;

impl PostObjects for SitePosts {
    /// `get_page_by_path( $path, OBJECT, $post_type )` (post.php L6050): the posts of that type or attachments
    /// whose slug is the path's last segment and whose parents are its earlier segments up to a top-level post;
    /// among them the first of `post_type`, else the last.
    fn page_by_path(&self, path: &PhpValue, post_type: &[u8]) -> Result<PhpValue, QueryError> {
        let path = text(path);
        let segments: Vec<&[u8]> = path
            .split(|b| *b == b'/')
            .filter(|p| !p.is_empty())
            .collect();
        let Some((last, parents)) = segments.split_last() else {
            return Ok(PhpValue::Null);
        };
        let types = [post_type, b"attachment".as_slice()];
        let chain_matches = |post: &SeedPost| {
            let mut parent = post.parent;
            for segment in parents.iter().rev() {
                let Some(p) = POSTS.iter().find(|q| q.id == parent) else {
                    return false;
                };
                if p.name.as_bytes() != *segment || !types.contains(&p.post_type.as_bytes()) {
                    return false;
                }
                parent = p.parent;
            }
            parent == 0
        };
        let candidates: Vec<&SeedPost> = POSTS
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

    fn get_post(&self, post: &PhpValue) -> Result<PhpValue, QueryError> {
        let id = to_php_int(post);
        Ok(POSTS
            .iter()
            .find(|p| p.id == id)
            .map_or(PhpValue::Null, wp_post))
    }

    /// `get_post_type_object( $post_type )`: the registered type's name and the flags the parser reads.
    fn post_type_object(&self, post_type: &PhpValue) -> Result<PhpValue, QueryError> {
        let name = text(post_type);
        let known: &[(&str, bool, bool)] = &[
            ("post", false, false),
            ("page", true, false),
            ("attachment", false, false),
            ("book", false, true),
            ("nobook", false, false),
        ];
        Ok(known
            .iter()
            .find(|(n, _, _)| n.as_bytes() == name.as_slice())
            .map_or(PhpValue::Null, |(n, hierarchical, archive)| {
                object(
                    "WP_Post_Type",
                    vec![
                        ("name", s(n)),
                        ("hierarchical", PhpValue::Bool(*hierarchical)),
                        ("has_archive", PhpValue::Bool(*archive)),
                    ],
                )
            }))
    }
}

/// The term functions over the seed.
pub struct SiteTerms;

impl Terms for SiteTerms {
    fn get_term(&self, term: &PhpValue, taxonomy: &[u8]) -> Result<PhpValue, QueryError> {
        let id = to_php_int(term);
        Ok(TERMS
            .iter()
            .find(|t| t.id == id && (taxonomy.is_empty() || t.taxonomy.as_bytes() == taxonomy))
            .map_or(PhpValue::Null, wp_term))
    }

    fn get_term_by(
        &self,
        field_name: &[u8],
        value: &PhpValue,
        taxonomy: &[u8],
    ) -> Result<PhpValue, QueryError> {
        let wanted = text(value);
        let found = TERMS.iter().find(|t| {
            t.taxonomy.as_bytes() == taxonomy
                && match field_name {
                    b"slug" => t.slug.as_bytes() == wanted.as_slice(),
                    b"name" => t.name.as_bytes() == wanted.as_slice(),
                    b"id" | b"term_id" | b"term_taxonomy_id" => t.id == to_php_int(value),
                    _ => false,
                }
        });
        Ok(found.map_or(PhpValue::Bool(false), wp_term))
    }

    /// `sanitize_term_field( 'slug', … 'db' )`: the seed's slugs are already sanitized, so the value as it is.
    fn sanitize_term_slug(
        &self,
        value: &PhpValue,
        _taxonomy: &[u8],
    ) -> Result<PhpValue, QueryError> {
        Ok(value.clone())
    }

    fn make_cat_compat(&self, term: &PhpValue) -> Result<PhpValue, QueryError> {
        Ok(term.clone())
    }

    fn taxonomies_for_attachments(&self) -> Result<PhpValue, QueryError> {
        Ok(PhpValue::Array(Vec::new()))
    }

    fn object_taxonomies(&self, object_type: &PhpValue) -> Result<PhpValue, QueryError> {
        let post = matches!(object_type, PhpValue::Str(t) if t == b"post");
        Ok(list(if post {
            vec![
                s("category"),
                s("post_tag"),
                s("post_format"),
                s("testtax"),
                s("wptests_tax"),
                s("noqv"),
            ]
        } else {
            Vec::new()
        }))
    }
}

/// The user functions over the seed, with the step's current user.
#[derive(Default)]
pub struct SiteUsers {
    pub current: Cell<i64>,
}

impl SiteUsers {
    fn user(id: i64) -> Option<&'static SeedUser> {
        USERS.iter().find(|u| u.id == id)
    }
}

impl Users for SiteUsers {
    fn is_user_logged_in(&self) -> Result<bool, QueryError> {
        Ok(self.current.get() != 0)
    }

    fn get_current_user_id(&self) -> Result<u64, QueryError> {
        Ok(self.current.get() as u64)
    }

    fn current_user_can(
        &self,
        capability: &PhpValue,
        _args: &[PhpValue],
    ) -> Result<bool, QueryError> {
        let capability = text(capability);
        Ok(Self::user(self.current.get()).is_some_and(|u| {
            role_caps(u.role)
                .iter()
                .any(|c| c.as_bytes() == capability.as_slice())
        }))
    }

    fn get_user_by(&self, field_name: &[u8], value: &PhpValue) -> Result<PhpValue, QueryError> {
        let wanted = text(value);
        let found = USERS.iter().find(|u| match field_name {
            b"slug" => u.nicename.as_bytes() == wanted.as_slice(),
            b"login" => u.login.as_bytes() == wanted.as_slice(),
            b"id" | b"ID" => u.id == to_php_int(value),
            _ => false,
        });
        Ok(found.map_or(PhpValue::Bool(false), wp_user))
    }

    fn get_userdata(&self, user_id: &PhpValue) -> Result<PhpValue, QueryError> {
        Ok(Self::user(to_php_int(user_id)).map_or(PhpValue::Bool(false), wp_user))
    }
}

/// The request around a step: setup.php's `compat_query_environment()` (`$_GET`, the main query, the admin screen).
#[derive(Default)]
pub struct SiteRequest {
    pub main: Cell<bool>,
    pub admin: Cell<bool>,
    pub rest: Cell<bool>,
    pub get: RefCell<Vec<(Vec<u8>, PhpValue)>>,
}

impl Request for SiteRequest {
    fn is_admin(&self) -> Result<bool, QueryError> {
        Ok(self.admin.get())
    }

    fn is_serving_rest_request(&self) -> Result<bool, QueryError> {
        Ok(self.rest.get())
    }

    fn get_param_is_empty(&self, name: &[u8]) -> bool {
        self.get
            .borrow()
            .iter()
            .find(|(n, _)| n == name)
            .is_none_or(|(_, v)| speedyspec_php_serialize::semantics::is_empty(v))
    }

    /// The replay has one query, so `$GLOBALS['wp_the_query'] === $query` is whether the step made it the main one.
    fn is_main_query(&self, _query: &HookValue) -> bool {
        self.main.get()
    }
}

/// The taxonomy API: the seed's taxonomies, and `new WP_Tax_Query()` as RC2's constructor builds it from what the
/// parser gives (`sanitize_relation()`, `sanitize_query()` and `queried_terms`, class-wp-tax-query.php L116-L201).
/// When the step recorded a tax query, every clause is checked against it by position, every key and value in order
/// (`array_merge( $defaults, $query )` with `(array)` terms), and so are `relation` and `queried_terms`. The object
/// answered is the one built here, so the flags parse_query() sets come from what the parser produced.
#[derive(Default)]
pub struct SiteTaxQuery {
    pub recorded: RefCell<Option<PhpValue>>,
}

impl SiteTaxQuery {
    /// The step's recorded `tax_query` (compat_plain()'s form), or none when it recorded none.
    pub fn expect(&self, recorded: Option<PhpValue>) {
        *self.recorded.borrow_mut() = recorded;
    }
}

/// `WP_Tax_Query::sanitize_relation()`: `OR` for a string that upper-cases to it, else `AND`.
fn sanitize_relation(relation: &PhpValue) -> PhpValue {
    match relation {
        PhpValue::Str(r) if r.eq_ignore_ascii_case(b"OR") => s("OR"),
        _ => s("AND"),
    }
}

/// `WP_Tax_Query::is_first_order_clause()`.
fn is_first_order_clause(query: &PhpValue) -> bool {
    match query {
        PhpValue::Array(items) => {
            items.is_empty()
                || ["terms", "taxonomy", "include_children", "field", "operator"]
                    .iter()
                    .any(|n| items.iter().any(|(k, _)| *k == php_key(n)))
        }
        _ => false,
    }
}

/// `WP_Tax_Query::sanitize_query( $queries )`, collecting `queried_terms` as it goes.
fn sanitize_query(queries: &PhpValue, queried_terms: &mut Vec<(PhpKey, PhpValue)>) -> PhpValue {
    use speedyspec_php_serialize::semantics::{array_merge, isset, set, to_array, to_array_key};
    let defaults = || {
        vec![
            (php_key("taxonomy"), s("")),
            (php_key("terms"), PhpValue::Array(Vec::new())),
            (php_key("field"), s("term_id")),
            (php_key("operator"), s("IN")),
            (php_key("include_children"), PhpValue::Bool(true)),
        ]
    };
    let mut cleaned: Vec<(PhpKey, PhpValue)> = Vec::new();
    let mut next = 0;
    let mut push = |cleaned: &mut Vec<(PhpKey, PhpValue)>, value: PhpValue| {
        cleaned.push((PhpKey::Int(next), value));
        next += 1;
    };
    for (key, query) in entries(queries) {
        if *key == php_key("relation") {
            set(&mut cleaned, "relation", sanitize_relation(query));
        } else if is_first_order_clause(query) {
            let mut clause = array_merge(defaults(), entries(query).to_vec());
            let terms = field(&PhpValue::Array(clause.clone()), "terms")
                .cloned()
                .unwrap();
            set(&mut clause, "terms", PhpValue::Array(to_array(terms)));
            let get = |n: &str| field(&PhpValue::Array(clause.clone()), n).cloned().unwrap();
            let taxonomy = get("taxonomy");
            if !speedyspec_php_serialize::semantics::is_empty(&taxonomy)
                && get("operator") != s("NOT IN")
            {
                let tax_key = to_array_key(&taxonomy).expect("a taxonomy key");
                let at = match queried_terms.iter().position(|(k, _)| *k == tax_key) {
                    Some(at) => at,
                    None => {
                        queried_terms.push((tax_key, PhpValue::Array(Vec::new())));
                        queried_terms.len() - 1
                    }
                };
                let PhpValue::Array(entry) = &mut queried_terms[at].1 else {
                    panic!("queried_terms holds arrays")
                };
                let terms = get("terms");
                if !speedyspec_php_serialize::semantics::is_empty(&terms)
                    && isset(entry, "terms").is_none()
                {
                    set(entry, "terms", terms);
                }
                let field_name = get("field");
                if !speedyspec_php_serialize::semantics::is_empty(&field_name)
                    && isset(entry, "field").is_none()
                {
                    set(entry, "field", field_name);
                }
            }
            push(&mut cleaned, PhpValue::Array(clause));
        } else if matches!(query, PhpValue::Array(_)) {
            let PhpValue::Array(mut sub) = sanitize_query(query, queried_terms) else {
                unreachable!()
            };
            if !sub.is_empty() {
                if isset(&sub, "relation").is_none() {
                    set(&mut sub, "relation", s("AND"));
                }
                push(&mut cleaned, PhpValue::Array(sub));
            }
        }
    }
    PhpValue::Array(cleaned)
}

impl TaxQuery for SiteTaxQuery {
    fn query_var_taxonomies(&self) -> Result<Vec<QueryVarTaxonomy>, QueryError> {
        Ok(taxonomies())
    }

    fn build(&self, tax_query: &PhpValue) -> Result<Option<ParsedTaxQuery>, QueryError> {
        let relation = field(tax_query, "relation").map_or(s("AND"), sanitize_relation);
        let mut queried = Vec::new();
        let queries = sanitize_query(tax_query, &mut queried);
        let queried_terms = PhpValue::Array(queried);
        if let Some(recorded) = self.recorded.borrow().as_ref() {
            let prop = |n: &str| field(recorded, n).cloned().unwrap_or(PhpValue::Null);
            let built = super::parse::plain(&queries);
            let want = prop("queries");
            assert_eq!(
                entries(&built).len(),
                entries(&want).len(),
                "new WP_Tax_Query( {tax_query:?} ) has the recorded clauses"
            );
            for (i, ((bk, bv), (wk, wv))) in entries(&built).iter().zip(entries(&want)).enumerate()
            {
                assert_eq!(bk, wk, "clause {i}'s key");
                assert_eq!(bv, wv, "clause {i}: every key and value, in order");
            }
            assert_eq!(relation, prop("relation"), "the relation");
            assert_eq!(
                super::parse::plain(&queried_terms),
                prop("queried_terms"),
                "queried_terms"
            );
        }
        let object = PhpValue::Object {
            class: "WP_Tax_Query".into(),
            properties: vec![
                (PhpKey::Str(b"queries".to_vec()), queries.clone()),
                (PhpKey::Str(b"relation".to_vec()), relation.clone()),
                (
                    PhpKey::Str(b"queried_terms".to_vec()),
                    queried_terms.clone(),
                ),
            ],
        };
        Ok(Some(ParsedTaxQuery {
            object,
            queries,
            relation,
            queried_terms,
        }))
    }

    fn get_sql(
        &self,
        _tax_query: &PhpValue,
        _primary_table: &[u8],
        _primary_id_column: &[u8],
    ) -> Result<PhpValue, QueryError> {
        Ok(assoc(vec![("join", s("")), ("where", s(""))]))
    }
}

/// `(string)` of the scenarios' objects: a `Compat_Stringable` is its text; a `stdClass` has no `__toString()`.
pub struct SiteStrings;

impl ObjectStrings for SiteStrings {
    fn to_string(&self, object: &PhpValue) -> Result<Option<Vec<u8>>, QueryError> {
        Ok(match object {
            PhpValue::Object { class, properties } if class == "Compat_Stringable" => properties
                .iter()
                .find(|(k, _)| *k == PhpKey::Str(b"text".to_vec()))
                .map(|(_, v)| text(v)),
            _ => None,
        })
    }
}

/// The formatting functions over the hooks: `wp_parse_args()` (with `parse_str()` and the `wp_parse_str` filter),
/// `sanitize_title_for_query()` (the `sanitize_title` filter, which [`sanitize_title_with_dashes`] answers at
/// priority 10 as setup.php hooks it), `wp_basename()` and an ASCII lowercase.
pub struct SiteFormatting {
    pub hooks: Rc<WpHookApi>,
}

impl SiteFormatting {
    fn filter(
        &self,
        hook: &str,
        value: PhpValue,
        args: Vec<PhpValue>,
    ) -> Result<PhpValue, QueryError> {
        let hook = HookName::from(hook);
        let filtered = self
            .hooks
            .apply_filters(
                &hook,
                to_hook_value(&value),
                args.iter().map(to_hook_value).collect(),
            )
            .map_err(|e| QueryError::Hook(e.message))?;
        Ok(from_hook_value(&filtered).unwrap_or(PhpValue::Null))
    }
}

impl Formatting for SiteFormatting {
    fn parse_args(&self, args: &PhpValue) -> Result<PhpValue, QueryError> {
        Ok(match args {
            PhpValue::Array(_) => args.clone(),
            PhpValue::Object { properties, .. } => PhpValue::Array(properties.clone()),
            other => {
                let parsed = parse_str(&text(other));
                self.filter("wp_parse_str", parsed, Vec::new())?
            }
        })
    }

    fn sanitize_title_for_query(&self, title: &PhpValue) -> Result<PhpValue, QueryError> {
        let filtered = self.filter(
            "sanitize_title",
            title.clone(),
            vec![title.clone(), s("query")],
        )?;
        Ok(match filtered {
            PhpValue::Str(t) if t.is_empty() => s(""),
            PhpValue::Bool(false) => s(""),
            other => other,
        })
    }

    fn basename(&self, path: &PhpValue) -> Result<PhpValue, QueryError> {
        let path = text(path);
        let trimmed: &[u8] = {
            let end = path
                .iter()
                .rposition(|b| *b != b'/' && *b != b'\\')
                .map_or(0, |e| e + 1);
            &path[..end]
        };
        let start = trimmed
            .iter()
            .rposition(|b| *b == b'/' || *b == b'\\')
            .map_or(0, |i| i + 1);
        Ok(PhpValue::Str(trimmed[start..].to_vec()))
    }

    /// `mb_strtolower( $term )` (PHP 8.5, UTF-8): Unicode's full lower-case mapping (`İ` is `i̇`), each invalid
    /// byte sequence `?`.
    fn search_lowercase(&self, term: &[u8]) -> Result<Vec<u8>, QueryError> {
        let mut out = Vec::with_capacity(term.len());
        for chunk in term.utf8_chunks() {
            out.extend(chunk.valid().to_lowercase().into_bytes());
            if !chunk.invalid().is_empty() {
                out.push(b'?');
            }
        }
        Ok(out)
    }
}

/// setup.php's `_x()`: no translation, but the `gettext_with_context` and `gettext_with_context_default` filters
/// `translate_with_gettext_context()` runs, so a helper can translate (`compat_filter_gettext_stopwords`).
pub struct SiteTranslator {
    pub hooks: Rc<WpHookApi>,
}

impl Translator for SiteTranslator {
    fn translate_with_context(&self, text: &str, context: &str) -> Result<PhpValue, QueryError> {
        let args = |translation: HookValue| {
            vec![
                translation,
                HookValue::Str(text.into()),
                HookValue::Str(context.into()),
                HookValue::Str("default".into()),
            ]
        };
        let mut translation = HookValue::Str(text.into());
        for hook in ["gettext_with_context", "gettext_with_context_default"] {
            let mut given = args(translation);
            let value = given.remove(0);
            translation = self
                .hooks
                .apply_filters(&HookName::from(hook), value, given)
                .map_err(|e| QueryError::Hook(e.message))?;
        }
        Ok(from_hook_value(&translation).unwrap_or(PhpValue::Null))
    }
}

/// `urldecode()`.
fn urldecode(bytes: &[u8]) -> Vec<u8> {
    let hex = |b: u8| (b as char).to_digit(16).map(|d| d as u8);
    let mut out = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'+' => out.push(b' '),
            b'%' if i + 2 < bytes.len() => match (hex(bytes[i + 1]), hex(bytes[i + 2])) {
                (Some(h), Some(l)) => {
                    out.push(h << 4 | l);
                    i += 3;
                    continue;
                }
                _ => out.push(b'%'),
            },
            b => out.push(b),
        }
        i += 1;
    }
    out
}

/// PHP's `parse_str()` for the query strings the scenarios pass: `&`-separated pairs, each side url-decoded, a
/// key's `.` and space made `_`, and `name[]` appending to a list (`name[key]` setting an entry).
pub fn parse_str(query: &[u8]) -> PhpValue {
    let mut out: Vec<(PhpKey, PhpValue)> = Vec::new();
    for pair in query.split(|b| *b == b'&').filter(|p| !p.is_empty()) {
        let (raw_key, raw_value) = match pair.iter().position(|b| *b == b'=') {
            Some(at) => (&pair[..at], &pair[at + 1..]),
            None => (pair, &b""[..]),
        };
        let key = urldecode(raw_key);
        let value = PhpValue::Str(urldecode(raw_value));
        let (base, sub) = match key.iter().position(|b| *b == b'[') {
            Some(at) if key.ends_with(b"]") => (&key[..at], Some(&key[at + 1..key.len() - 1])),
            _ => (&key[..], None),
        };
        let base: Vec<u8> = base
            .iter()
            .map(|b| if matches!(b, b'.' | b' ') { b'_' } else { *b })
            .collect();
        let base = php_key(std::str::from_utf8(&base).unwrap());
        match sub {
            None => match out.iter_mut().find(|(k, _)| *k == base) {
                Some(slot) => slot.1 = value,
                None => out.push((base, value)),
            },
            Some(sub) => {
                let at = match out.iter().position(|(k, _)| *k == base) {
                    Some(at) => at,
                    None => {
                        out.push((base, PhpValue::Array(Vec::new())));
                        out.len() - 1
                    }
                };
                if !matches!(out[at].1, PhpValue::Array(_)) {
                    out[at].1 = PhpValue::Array(Vec::new());
                }
                let PhpValue::Array(items) = &mut out[at].1 else {
                    unreachable!()
                };
                let key = if sub.is_empty() {
                    let next = items
                        .iter()
                        .filter_map(|(k, _)| match k {
                            PhpKey::Int(i) => Some(i + 1),
                            PhpKey::Str(_) => None,
                        })
                        .max()
                        .unwrap_or(0);
                    PhpKey::Int(next)
                } else {
                    php_key(std::str::from_utf8(sub).unwrap())
                };
                items.push((key, value));
            }
        }
    }
    PhpValue::Array(out)
}

/// `sanitize_title_with_dashes( $title, $raw_title, $context )` (formatting.php L2289) for the ASCII titles the
/// scenarios pass, hooked on `sanitize_title` at 10 as setup.php hooks it: lowercased, entities and every byte
/// but `[%a-z0-9 _-]` removed, `.` and white space made `-`, runs of `-` made one, and `-` trimmed.
pub fn sanitize_title_with_dashes(args: &[HookValue]) -> Result<HookValue, HookError> {
    let title = text(&from_hook_value(&args[0]).unwrap_or(PhpValue::Null)).to_ascii_lowercase();
    let mut no_entities = Vec::new();
    let mut i = 0;
    while i < title.len() {
        if title[i] == b'&'
            && let Some(end) = title[i + 1..].iter().position(|b| *b == b';')
            && end > 0
        {
            i += end + 2;
            continue;
        }
        no_entities.push(title[i]);
        i += 1;
    }
    let kept: Vec<u8> = no_entities
        .into_iter()
        .map(|b| if b == b'.' { b'-' } else { b })
        .filter(|b| {
            b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'%' | b' ' | b'_' | b'-')
        })
        .map(|b| if b == b' ' { b'-' } else { b })
        .collect();
    let mut collapsed: Vec<u8> = Vec::new();
    for b in kept {
        if b == b'-' && collapsed.last() == Some(&b'-') {
            continue;
        }
        collapsed.push(b);
    }
    let start = collapsed
        .iter()
        .position(|b| *b != b'-')
        .unwrap_or(collapsed.len());
    let end = collapsed
        .iter()
        .rposition(|b| *b != b'-')
        .map_or(start, |e| e + 1);
    Ok(HookValue::Bytes(collapsed[start..end].to_vec()))
}

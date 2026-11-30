//! compat/query-parse/setup.php's site as the parser's ports see it: the seed (posts, terms, users, taxonomies and
//! post types, by ID and slug) and a double of each port answering from it, the way WordPress's own functions
//! answer for that seed. The request double is set per step, the tax query double per step from the recording.
//! The term, post and user doubles note each lookup `get_queried_object()` makes ([`Lookups`]), so a replay asserts
//! what it was asked; a post type is the object the recording reports for it.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::OnceLock;

use speedyspec_php_serialize::semantics::{is_empty, to_php_int};

use speedyspec_php_serialize::{PhpKey, PhpValue, from_hook_value, to_hook_value};
use speedyspec_wp_hooks::WpHookApi;
use speedyspec_wp_hooks_contracts::{HookError, HookName, HookValue};
use speedyspec_wp_query::PlainObjects;
use speedyspec_wp_query_contracts::{
    Formatting, ObjectStrings, ObjectValues, ParsedTaxQuery, PostObjects, QueryError,
    QueryVarTaxonomy, Request, TaxQuery, Terms, Translator, Users,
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

/// A seeded term as `get_term()` returns it: a `WP_Term` with its row (`_make_cat_compat()` adds a category's
/// compatibility properties after).
pub fn wp_term(term: &SeedTerm) -> PhpValue {
    let properties = vec![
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

/// What a double was asked: each lookup `get_queried_object()` makes, in order, with its arguments as given (a
/// taxonomy or field name as a string).
#[derive(Default)]
pub struct Lookups {
    calls: RefCell<Vec<(String, Vec<PhpValue>)>>,
}

impl Lookups {
    fn note(&self, function: &str, args: Vec<PhpValue>) {
        self.calls.borrow_mut().push((function.to_owned(), args));
    }

    /// The lookups since the last call, forgotten.
    pub fn take(&self) -> Vec<(String, Vec<PhpValue>)> {
        self.calls.take()
    }
}

/// A string of bytes, as a lookup's argument is noted.
fn bytes(text: &[u8]) -> PhpValue {
    PhpValue::Str(text.to_vec())
}

/// The `WP_Post_Type` objects the recording reports (each `get_post_type_object()` answer it holds), by name, with
/// every nested object (`labels`, `cap`) as the object it is.
fn recorded_post_types() -> &'static Vec<(Vec<u8>, PhpValue)> {
    static TYPES: OnceLock<Vec<(Vec<u8>, PhpValue)>> = OnceLock::new();
    TYPES.get_or_init(|| {
        let mut found: Vec<(Vec<u8>, PhpValue)> = Vec::new();
        for scenario in super::parse::parse_scenarios() {
            for step in &scenario.recorded {
                collect_post_types(&super::parse::record(&step["returned"]), &mut found);
            }
        }
        found
    })
}

/// A value `compat_plain()` reported, as the value it was: `{class, props}` the object, nested ones too.
fn unplain(value: &PhpValue) -> PhpValue {
    match value {
        PhpValue::Array(items)
            if items.len() == 2
                && items[0].0 == php_key("class")
                && items[1].0 == php_key("props") =>
        {
            let PhpValue::Str(class) = &items[0].1 else {
                panic!("a class name");
            };
            PhpValue::Object {
                class: String::from_utf8(class.clone()).unwrap(),
                properties: entries(&items[1].1)
                    .iter()
                    .map(|(k, v)| (k.clone(), unplain(v)))
                    .collect(),
            }
        }
        PhpValue::Array(items) => {
            PhpValue::Array(items.iter().map(|(k, v)| (k.clone(), unplain(v))).collect())
        }
        other => other.clone(),
    }
}

/// Every reported `WP_Post_Type` in `value`, added to `found` by name; the same name always reports the same object.
fn collect_post_types(value: &PhpValue, found: &mut Vec<(Vec<u8>, PhpValue)>) {
    let PhpValue::Array(items) = value else {
        return;
    };
    if field(value, "class") == Some(&s("WP_Post_Type")) {
        let object = unplain(value);
        let Some(PhpValue::Str(name)) = field(field(value, "props").unwrap(), "name").cloned()
        else {
            panic!("a post type's name");
        };
        match found.iter().find(|(n, _)| *n == name) {
            Some((_, seen)) => assert_eq!(
                *seen, object,
                "every recorded {name:?} post type is the same"
            ),
            None => found.push((name, object)),
        }
        return;
    }
    for (_, v) in items {
        collect_post_types(v, found);
    }
}

/// The posts seam over the seed. `get_post()` and `get_post_type_object()` note each call in `lookups`.
#[derive(Default)]
pub struct SitePosts {
    pub lookups: Rc<Lookups>,
}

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

    /// `get_post( $post )`: the seeded post of that ID (an int, or a string of one), else null.
    fn get_post(&self, post: &PhpValue) -> Result<PhpValue, QueryError> {
        self.lookups.note("get_post", vec![post.clone()]);
        let id = to_php_int(post);
        Ok(POSTS
            .iter()
            .find(|p| p.id == id)
            .map_or(PhpValue::Null, wp_post))
    }

    /// `get_post_type_object( $post_type )`: null for anything but a registered type's name (`is_scalar()` and
    /// `$wp_post_types[ $post_type ]`); the object the recording reports for a type it reports, else one with the
    /// name and the flags `parse_query()` reads.
    fn post_type_object(&self, post_type: &PhpValue) -> Result<PhpValue, QueryError> {
        self.lookups
            .note("post_type_object", vec![post_type.clone()]);
        if !matches!(
            post_type,
            PhpValue::Str(_) | PhpValue::Int(_) | PhpValue::Float(_) | PhpValue::Bool(_)
        ) {
            return Ok(PhpValue::Null);
        }
        let name = text(post_type);
        let known: &[(&str, bool, bool)] = &[
            ("post", false, false),
            ("page", true, false),
            ("attachment", false, false),
            ("book", false, true),
            ("nobook", false, false),
        ];
        let Some((n, hierarchical, archive)) = known
            .iter()
            .find(|(n, _, _)| n.as_bytes() == name.as_slice())
        else {
            return Ok(PhpValue::Null);
        };
        if let Some((_, recorded)) = recorded_post_types().iter().find(|(r, _)| *r == name) {
            return Ok(recorded.clone());
        }
        Ok(object(
            "WP_Post_Type",
            vec![
                ("name", s(n)),
                ("hierarchical", PhpValue::Bool(*hierarchical)),
                ("has_archive", PhpValue::Bool(*archive)),
            ],
        ))
    }
}

/// The seeded taxonomies' names, as `taxonomy_exists()` knows them.
fn taxonomy_exists(taxonomy: &[u8]) -> bool {
    taxonomies()
        .iter()
        .any(|t| text(&t.name).as_slice() == taxonomy)
}

/// A `WP_Error` with one error, as `new WP_Error( $code, $message )` holds it.
pub fn wp_error(code: &str, message: &str) -> PhpValue {
    object(
        "WP_Error",
        vec![
            ("errors", assoc(vec![(code, list(vec![s(message)]))])),
            ("error_data", PhpValue::Array(Vec::new())),
            ("additional_data", PhpValue::Array(Vec::new())),
        ],
    )
}

/// PHP 8's `$field == $case` for a `switch` case that is a non-numeric string: a string by its bytes, `true`
/// always, null and `false` never (the cases are not empty), a number never (it compares as its own string), a
/// `Compat_Stringable` by its text, and anything else never.
fn loosely_is(field: &PhpValue, case: &str) -> bool {
    match field {
        PhpValue::Str(s) => s.as_slice() == case.as_bytes(),
        PhpValue::Bool(b) => *b,
        PhpValue::Object { .. } => SiteStrings
            .to_string(field)
            .ok()
            .flatten()
            .is_some_and(|text| text == case.as_bytes()),
        _ => false,
    }
}

/// The term functions over the seed, as WordPress 7.2-RC2's answer for it. `get_term()`, `get_term_by()` and
/// `_make_cat_compat()` note each call in `lookups`.
#[derive(Default)]
pub struct SiteTerms {
    pub lookups: Rc<Lookups>,
}

impl SiteTerms {
    /// `get_term( $term, $taxonomy )` (taxonomy.php L998) for an ID: an empty term or an unregistered taxonomy is
    /// a `WP_Error`; else `WP_Term::get_instance( $term, $taxonomy )`, which takes `(int) $term` and finds nothing
    /// for 0 or for a term of another taxonomy, answered as null.
    fn term(term: &PhpValue, taxonomy: &[u8]) -> PhpValue {
        if is_empty(term) {
            return wp_error("invalid_term", "Empty Term.");
        }
        if !taxonomy.is_empty() && !taxonomy_exists(taxonomy) {
            return wp_error("invalid_taxonomy", "Invalid taxonomy.");
        }
        let id = to_php_int(term);
        TERMS
            .iter()
            .find(|t| {
                id != 0 && t.id == id && (taxonomy.is_empty() || t.taxonomy.as_bytes() == taxonomy)
            })
            .map_or(PhpValue::Null, wp_term)
    }
}

impl Terms for SiteTerms {
    fn get_term(&self, term: &PhpValue, taxonomy: &[u8]) -> Result<PhpValue, QueryError> {
        self.lookups
            .note("get_term", vec![term.clone(), bytes(taxonomy)]);
        Ok(Self::term(term, taxonomy))
    }

    /// `get_term_by( $field, $value, $taxonomy )` (taxonomy.php L1127-L1188), `$field` as the caller holds it:
    ///
    /// - unless `$field` is the string `term_taxonomy_id`, `false` for an unregistered taxonomy;
    /// - for the string `slug` or `name`, `false` for an empty `(string) $value`;
    /// - for the string `id`, `ID` or `term_id`, `get_term( (int) $value )` with null and errors made `false`;
    /// - then the loose `switch` ([`loosely_is`]): `slug` and `name` find the term in the taxonomy (`get_terms()`
    ///   ignores an empty one, so the taxonomy's first term as `WP_Term_Query` orders them: `ORDER BY name ASC`, case-insensitively, the lower ID
    ///   first on a tie), `term_taxonomy_id` the term
    ///   by ID in any taxonomy, and any other field `false`.
    fn get_term_by(
        &self,
        field: &PhpValue,
        value: &PhpValue,
        taxonomy: &[u8],
    ) -> Result<PhpValue, QueryError> {
        self.lookups.note(
            "get_term_by",
            vec![field.clone(), value.clone(), bytes(taxonomy)],
        );
        let strictly =
            |name: &str| matches!(field, PhpValue::Str(s) if s.as_slice() == name.as_bytes());
        if !strictly("term_taxonomy_id") && !taxonomy_exists(taxonomy) {
            return Ok(PhpValue::Bool(false));
        }
        let wanted = text(value);
        if (strictly("slug") || strictly("name")) && wanted.is_empty() {
            return Ok(PhpValue::Bool(false));
        }
        if strictly("id") || strictly("ID") || strictly("term_id") {
            let term = Self::term(&PhpValue::Int(to_php_int(value)), taxonomy);
            return Ok(match term {
                PhpValue::Object { ref class, .. } if class == "WP_Term" => term,
                _ => PhpValue::Bool(false),
            });
        }
        let in_taxonomy = |t: &&SeedTerm| t.taxonomy.as_bytes() == taxonomy;
        // `get_terms()` orders by `name ASC` (class-wp-term-query.php L200-L201) under a case-insensitive collation.
        let first_by_name = || {
            TERMS
                .iter()
                .filter(in_taxonomy)
                .min_by_key(|t| (t.name.to_lowercase(), t.id))
        };
        let found = if loosely_is(field, "slug") {
            if wanted.is_empty() {
                first_by_name()
            } else {
                TERMS
                    .iter()
                    .filter(in_taxonomy)
                    .find(|t| t.slug.as_bytes() == wanted.as_slice())
            }
        } else if loosely_is(field, "name") {
            if wanted.is_empty() {
                first_by_name()
            } else {
                TERMS
                    .iter()
                    .filter(in_taxonomy)
                    .find(|t| t.name.as_bytes() == wanted.as_slice())
            }
        } else if loosely_is(field, "term_taxonomy_id") {
            TERMS.iter().find(|t| t.id == to_php_int(value))
        } else {
            return Ok(PhpValue::Bool(false));
        };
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

    /// `_make_cat_compat( &$category )` (category.php L433): an object that is not a `WP_Error` gains `cat_ID`,
    /// `category_count`, `category_description`, `cat_name`, `category_nicename` and `category_parent`, read
    /// from its own `term_id`, `count`, `description`, `name`, `slug` and `parent`.
    fn make_cat_compat(&self, term: &PhpValue) -> Result<PhpValue, QueryError> {
        self.lookups.note("make_cat_compat", vec![term.clone()]);
        let PhpValue::Object { class, properties } = term else {
            return Ok(term.clone());
        };
        if class == "WP_Error" {
            return Ok(term.clone());
        }
        let own = |name: &str| {
            properties
                .iter()
                .find(|(k, _)| *k == php_key(name))
                .map_or(PhpValue::Null, |(_, v)| v.clone())
        };
        let mut properties = properties.clone();
        for (compat, from) in [
            ("cat_ID", "term_id"),
            ("category_count", "count"),
            ("category_description", "description"),
            ("cat_name", "name"),
            ("category_nicename", "slug"),
            ("category_parent", "parent"),
        ] {
            let value = own(from);
            match properties.iter_mut().find(|(k, _)| *k == php_key(compat)) {
                Some((_, slot)) => *slot = value,
                None => properties.push((php_key(compat), value)),
            }
        }
        Ok(PhpValue::Object {
            class: class.clone(),
            properties,
        })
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

/// The user functions over the seed, with the step's current user. `get_user_by()` and `get_userdata()` note each
/// call in `lookups`.
#[derive(Default)]
pub struct SiteUsers {
    pub current: Cell<i64>,
    pub lookups: Rc<Lookups>,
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
        self.lookups
            .note("get_user_by", vec![bytes(field_name), value.clone()]);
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
        self.lookups.note("get_userdata", vec![user_id.clone()]);
        Ok(Self::user(to_php_int(user_id)).map_or(PhpValue::Bool(false), wp_user))
    }
}

/// The request around a step: setup.php's `compat_query_environment()` (`$_GET`, the main query, the admin screen).
#[derive(Default)]
pub struct SiteRequest {
    pub main: Cell<bool>,
    pub admin: Cell<bool>,
    pub rest: Cell<bool>,
    /// `wp_using_ext_object_cache()`.
    pub ext_object_cache: Cell<bool>,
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

    /// The replay's query is the step's, so `$GLOBALS['wp_the_query'] === $query` is whether the step made it the
    /// main one; the stickies' nested query never is.
    fn is_main_query(&self, query: &HookValue) -> bool {
        self.main.get() && *query != HookValue::Str("WP_Query#other".into())
    }

    fn using_ext_object_cache(&self) -> Result<bool, QueryError> {
        Ok(self.ext_object_cache.get())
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

/// The objects port: plain values as [`PlainObjects`] reads them, and live objects (the PHP binding's markers) as
/// PHP walks them. [`SiteObjects::live`] holds an object as PHP would and hands out its marker, a
/// [`PhpValue::Custom`] whose data starts with a NUL byte; its properties are named as `serialize()` names them
/// (`"\0A\0p"` private, `"\0*\0q"` protected).
#[derive(Default)]
pub struct SiteObjects {
    live: RefCell<Vec<PhpValue>>,
}

impl SiteObjects {
    /// Holds `object` (a [`PhpValue::Object`]) as a live object, and answers its marker.
    pub fn live(&self, object: PhpValue) -> PhpValue {
        let PhpValue::Object { class, .. } = &object else {
            panic!("a live object is an object: {object:?}");
        };
        let class = class.clone();
        let mut live = self.live.borrow_mut();
        live.push(object);
        PhpValue::Custom {
            class,
            data: format!("\0live:{}", live.len() - 1).into_bytes(),
        }
    }

    /// The properties of the live object behind `marker`, `None` for any other value.
    fn held(&self, marker: &PhpValue) -> Option<Vec<(PhpKey, PhpValue)>> {
        let PhpValue::Custom { data, .. } = marker else {
            return None;
        };
        let index: usize = std::str::from_utf8(data.strip_prefix(b"\0live:")?)
            .ok()?
            .parse()
            .ok()?;
        match self.live.borrow().get(index)? {
            PhpValue::Object { properties, .. } => Some(properties.clone()),
            _ => None,
        }
    }
}

impl ObjectValues for SiteObjects {
    fn property(&self, object: &PhpValue, name: &[u8]) -> Result<Option<PhpValue>, QueryError> {
        PlainObjects.property(object, name)
    }

    fn instance_of(&self, value: &PhpValue, class: &str) -> bool {
        PlainObjects.instance_of(value, class)
    }

    fn serialize(&self, value: &PhpValue) -> Result<Vec<u8>, QueryError> {
        PlainObjects.serialize(value)
    }

    /// `foreach` from outside the class: the public properties (no NUL byte in the name), keyed by name; `foreach`
    /// gives a numeric name as the string (`"5"`), not an int.
    fn public_properties(&self, value: &PhpValue) -> Result<Vec<(PhpValue, PhpValue)>, QueryError> {
        Ok(self
            .held(value)
            .unwrap_or_default()
            .into_iter()
            .filter_map(|(k, v)| match k {
                PhpKey::Str(name) if name.first() == Some(&0) => None,
                PhpKey::Str(name) => Some((PhpValue::Str(name), v)),
                PhpKey::Int(i) => Some((PhpValue::Str(i.to_string().into_bytes()), v)),
            })
            .collect())
    }

    /// `reset()`: the first property whatever its visibility, `false` for none.
    fn first_property(&self, value: &PhpValue) -> Result<PhpValue, QueryError> {
        Ok(self
            .held(value)
            .and_then(|props| props.into_iter().next())
            .map_or(PhpValue::Bool(false), |(_, v)| v))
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

/// `utf8_uri_encode( $utf8_string, 200 )` (formatting.php L907): each multibyte character's bytes as lowercase
/// `%xx`, ASCII kept, cut before the character that would take the encoded length past 200.
fn utf8_uri_encode(text: &str) -> Vec<u8> {
    let mut out = Vec::new();
    let mut length = 0;
    for c in text.chars() {
        let mut buf = [0u8; 4];
        let bytes = c.encode_utf8(&mut buf).as_bytes();
        let this_length = if bytes.len() == 1 { 1 } else { bytes.len() * 3 };
        if length + this_length > 200 {
            break;
        }
        if bytes.len() == 1 {
            out.push(bytes[0]);
        } else {
            for b in bytes {
                out.extend(format!("%{b:02x}").into_bytes());
            }
        }
        length += this_length;
    }
    out
}

/// `strip_tags( $text )` for the titles the scenarios pass: each `<…>` removed, and an unclosed `<` with the rest.
fn strip_tags(text: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(text.len());
    let mut i = 0;
    while i < text.len() {
        if text[i] == b'<' {
            match text[i..].iter().position(|b| *b == b'>') {
                Some(end) => i += end + 1,
                None => break,
            }
            continue;
        }
        out.push(text[i]);
        i += 1;
    }
    out
}

/// `preg_replace( '|<open>([a-fA-F0-9][a-fA-F0-9])<close>|', '<to>$1<after>', $text )`, left to right.
fn replace_octets(text: &[u8], open: &[u8], close: &[u8], to: &[u8], after: &[u8]) -> Vec<u8> {
    let hex = |b: u8| b.is_ascii_hexdigit();
    let width = open.len() + 2 + close.len();
    let mut out = Vec::with_capacity(text.len());
    let mut i = 0;
    while i < text.len() {
        if text[i..].starts_with(open)
            && i + width <= text.len()
            && hex(text[i + open.len()])
            && hex(text[i + open.len() + 1])
            && text[i + open.len() + 2..].starts_with(close)
        {
            out.extend_from_slice(to);
            out.extend_from_slice(&text[i + open.len()..i + open.len() + 2]);
            out.extend_from_slice(after);
            i += width;
            continue;
        }
        out.push(text[i]);
        i += 1;
    }
    out
}

/// `sanitize_title_with_dashes( $title, $raw_title, $context )` (formatting.php L2289) for the titles the scenarios
/// pass, hooked on `sanitize_title` at 10 as setup.php hooks it, step by step: `strip_tags()` (tags only: PHP's
/// comment and NUL handling is not ported); the escaped octets kept through `---XX---` (so a literal `---ab---` also
/// becomes `%ab`, as in RC2) and every other `%` removed; UTF-8 text `mb_strtolower()`ed (Rust's Unicode lowercase)
/// and `utf8_uri_encode()`d at 200; lowercased; entities removed by `/&.+?;/` (at least one byte before the `;`,
/// none of them a newline); `.` made `-`; every byte but `[%a-z0-9 _-]` removed; white space made `-`, runs of `-`
/// made one, and `-` trimmed. The `save` context's extra replacements are not ported: no scenario reaches them.
pub fn sanitize_title_with_dashes(args: &[HookValue]) -> Result<HookValue, HookError> {
    let raw = strip_tags(&text(&from_hook_value(&args[0]).unwrap_or(PhpValue::Null)));
    let marked = replace_octets(&raw, b"%", b"", b"---", b"---");
    let unpercented: Vec<u8> = marked.into_iter().filter(|b| *b != b'%').collect();
    let octets = replace_octets(&unpercented, b"---", b"---", b"%", b"");
    let title = match std::str::from_utf8(&octets) {
        Ok(text) => utf8_uri_encode(&text.to_lowercase()),
        Err(_) => octets,
    }
    .to_ascii_lowercase();
    let mut no_entities = Vec::new();
    let mut i = 0;
    while i < title.len() {
        if title[i] == b'&' {
            // `.+?;`: the first `;` after at least one byte, no newline on the way.
            let rest = &title[i + 1..];
            let semicolon = rest
                .iter()
                .enumerate()
                .skip(1)
                .find(|(_, b)| **b == b';')
                .map(|(at, _)| at);
            if let Some(at) = semicolon
                && !rest[..at].contains(&b'\n')
            {
                i += at + 2;
                continue;
            }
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

// ---- compat/query-run's seed (setup.php's compat_run_seed() and its registrations) ----

/// A post of compat/query-run's seed: the columns `get_posts()` and its doubles read (setup.php's
/// `compat_run_post_row()` and `compat_run_post_rows()`).
#[derive(Clone, Debug)]
pub struct RunPost {
    pub id: i64,
    pub post_type: &'static str,
    pub status: &'static str,
    pub author: i64,
    pub parent: i64,
    pub name: String,
    pub title: String,
    pub content: String,
    pub excerpt: String,
    pub date: String,
    pub menu_order: i64,
    pub comment_count: i64,
    pub password: &'static str,
    pub mime_type: &'static str,
}

/// compat/query-run's base time, `2026-01-01 00:00:00` UTC (`compat_run_base()`).
pub const RUN_BASE: i64 = 1_767_225_600;

/// compat/query-run's frozen clock, the base plus one day (`compat_run_clock()`).
pub const RUN_CLOCK: i64 = 1_767_312_000;

/// `gmdate( 'Y-m-d H:i:s', $timestamp )`.
pub fn gmdate(timestamp: i64) -> String {
    let days = timestamp.div_euclid(86_400);
    let secs = timestamp.rem_euclid(86_400);
    // Howard Hinnant's civil_from_days.
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!(
        "{y:04}-{m:02}-{d:02} {:02}:{:02}:{:02}",
        secs / 3600,
        secs / 60 % 60,
        secs % 60
    )
}

/// `compat_run_minute( $id )`: the posts 70-74 first, then every other one ten minutes on.
fn run_minute(id: i64) -> i64 {
    if (70..=74).contains(&id) {
        id - 70
    } else {
        id + 10
    }
}

/// `compat_run_post_row( $id, $type, $status, $author, $parent )` before its `$more`.
fn run_post(
    id: i64,
    post_type: &'static str,
    status: &'static str,
    author: i64,
    parent: i64,
) -> RunPost {
    RunPost {
        id,
        post_type,
        status,
        author,
        parent,
        name: format!("post-{id}"),
        title: format!("Title {id}"),
        content: format!("Content {id}"),
        excerpt: String::new(),
        date: gmdate(RUN_BASE + 60 * run_minute(id)),
        menu_order: 0,
        comment_count: 0,
        password: "",
        mime_type: "",
    }
}

/// compat/query-run's posts, in ID order (`compat_run_post_rows()`).
pub fn run_posts() -> Vec<RunPost> {
    let mut posts = Vec::new();
    for id in 1..=12 {
        let mut post = run_post(id, "post", "publish", if id % 2 == 1 { 1 } else { 3 }, 0);
        post.menu_order = id % 3;
        post.comment_count = match id {
            1 => 8,
            2 => 2,
            3 => 3,
            4 => 4,
            5 => 5,
            6 => 1,
            _ => 0,
        };
        post.password = match id {
            7 => "secret",
            8 => "burrito",
            _ => "",
        };
        posts.push(post);
    }
    for (id, status, author) in [
        (20, "draft", 3),
        (21, "pending", 1),
        (22, "private", 3),
        (23, "future", 1),
        (24, "trash", 3),
        (25, "auto-draft", 3),
        (26, "compat_protected", 3),
        (27, "compat_private", 1),
        (28, "unregistered", 3),
    ] {
        let mut post = run_post(id, "post", status, author, 0);
        if id == 23 {
            post.date = "2026-06-01 00:00:00".into();
        }
        posts.push(post);
    }
    let mut about = run_post(30, "page", "publish", 1, 0);
    about.name = "about".into();
    about.title = "About".into();
    about.comment_count = 3;
    posts.push(about);
    let mut team = run_post(31, "page", "publish", 1, 30);
    team.name = "team".into();
    team.title = "Team".into();
    posts.push(team);
    for (id, parent, name, mime_type) in [
        (40, 0, "photo", "image/jpeg"),
        (41, 1, "doc", "application/pdf"),
    ] {
        let mut attachment = run_post(id, "attachment", "inherit", 1, parent);
        attachment.name = name.into();
        attachment.title = "bar foo".into();
        attachment.content = "foo bar".into();
        attachment.mime_type = mime_type;
        posts.push(attachment);
    }
    for id in [50, 51, 52] {
        let mut book = run_post(id, "book", "publish", 1, 0);
        book.name = format!("book-{id}");
        book.title = format!("Book {id}");
        posts.push(book);
    }
    let mut pt = run_post(53, "wptests_pt", "publish", 1, 0);
    pt.name = "pt-53".into();
    posts.push(pt);
    let mut menu = run_post(60, "nav_menu_item", "publish", 1, 0);
    menu.name = "menu-60".into();
    menu.title = String::new();
    posts.push(menu);
    for (id, title, content, excerpt) in [
        (
            70,
            "This post has foo",
            "This post has foo but also bar",
            "",
        ),
        (
            71,
            "About",
            "This post has only bar",
            "This post has bar and baz",
        ),
        (
            72,
            "0",
            "This post has only foo-bar -HYPHENATION_TEST",
            "this post contains zeroes",
        ),
        (
            73,
            "Beta 1",
            "This post has only foo - bar #OCTOTHORPE_TEST",
            "This post has only foo",
        ),
        (74, "1", "1 about", "this post contains no zeroes"),
    ] {
        let mut post = run_post(id, "post", "publish", 3, 0);
        post.name = format!("name-{id}");
        post.title = title.into();
        post.content = content.into();
        post.excerpt = excerpt.into();
        posts.push(post);
    }
    posts
}

/// A seeded post's `wp_posts` row, as MySQL's text gives each column (`SELECT wp_posts.*`).
pub fn run_post_row(post: &RunPost) -> speedyspec_wp_db_contracts::WpRow {
    let id = post.id.to_string();
    let columns: Vec<(&str, String)> = vec![
        ("ID", id.clone()),
        ("post_author", post.author.to_string()),
        ("post_date", post.date.clone()),
        ("post_date_gmt", post.date.clone()),
        ("post_content", post.content.clone()),
        ("post_title", post.title.clone()),
        ("post_excerpt", post.excerpt.clone()),
        ("post_status", post.status.into()),
        ("comment_status", "open".into()),
        ("ping_status", "open".into()),
        ("post_password", post.password.into()),
        ("post_name", post.name.clone()),
        ("to_ping", String::new()),
        ("pinged", String::new()),
        ("post_modified", post.date.clone()),
        ("post_modified_gmt", post.date.clone()),
        ("post_content_filtered", String::new()),
        ("post_parent", post.parent.to_string()),
        ("guid", format!("http://example.org/?p={id}")),
        ("menu_order", post.menu_order.to_string()),
        ("post_type", post.post_type.into()),
        ("post_mime_type", post.mime_type.into()),
        ("comment_count", post.comment_count.to_string()),
    ];
    speedyspec_wp_db_contracts::WpRow {
        fields: columns
            .into_iter()
            .map(|(name, value)| (name.to_owned(), Some(value.into_bytes())))
            .collect(),
    }
}

/// A seeded post by ID.
pub fn run_post_by_id(id: i64) -> RunPost {
    run_posts()
        .into_iter()
        .find(|p| p.id == id)
        .unwrap_or_else(|| panic!("no seeded post {id}"))
}

/// A `bool` property.
fn flag(name: &str, value: bool) -> (PhpKey, PhpValue) {
    (php_key(name), PhpValue::Bool(value))
}

/// The post types compat/query-run registers, in registration order: `create_initial_post_types()`'s (post.php,
/// 7.2-RC2), then `book` and `wptests_pt`. Each carries the properties `get_post_types()`'s callers filter on,
/// `exclude_from_search` resolved as `WP_Post_Type::set_props()` resolves it (`! $public` when not given).
pub fn run_post_types() -> Vec<speedyspec_wp_posts_contracts::PostType> {
    use speedyspec_wp_posts_contracts::{PostType, PostTypeName};
    let builtin: [(&str, bool); 16] = [
        ("post", true),
        ("page", true),
        ("attachment", true),
        ("revision", false),
        ("nav_menu_item", false),
        ("custom_css", false),
        ("customize_changeset", false),
        ("oembed_cache", false),
        ("user_request", false),
        ("wp_block", false),
        ("wp_template", false),
        ("wp_template_part", false),
        ("wp_global_styles", false),
        ("wp_navigation", false),
        ("wp_font_family", false),
        ("wp_font_face", false),
    ];
    let mut types: Vec<PostType> = builtin
        .iter()
        .map(|(name, public)| {
            PostType::new(
                PostTypeName::new(*name),
                vec![
                    (php_key("name"), s(name)),
                    flag("public", *public),
                    flag("exclude_from_search", !public),
                    flag("_builtin", true),
                ],
            )
        })
        .collect();
    for (name, exclude) in [("book", false), ("wptests_pt", true)] {
        types.push(PostType::new(
            PostTypeName::new(name),
            vec![
                (php_key("name"), s(name)),
                flag("public", true),
                flag("exclude_from_search", exclude),
                flag("_builtin", false),
            ],
        ));
    }
    types
}

/// The post statuses compat/query-run registers, in registration order: `create_initial_post_types()`'s, then
/// `compat_protected` and `compat_private`, each with the flags `register_post_status()` resolves (`internal` when
/// none of `public`, `internal`, `protected` and `private` is given; `exclude_from_search` `internal` and
/// `show_in_admin_all_list` `! internal` when not given).
pub fn run_post_statuses() -> Vec<speedyspec_wp_posts_contracts::PostStatusObject> {
    use speedyspec_wp_posts_contracts::{PostStatusName, PostStatusObject};
    // name, public, protected, private, internal, exclude_from_search (None: resolved), builtin.
    type Status = (&'static str, bool, bool, bool, bool, Option<bool>, bool);
    let statuses: [Status; 14] = [
        ("publish", true, false, false, false, None, true),
        ("future", false, true, false, false, None, true),
        ("draft", false, true, false, false, None, true),
        ("pending", false, true, false, false, None, true),
        ("private", false, false, true, false, None, true),
        ("trash", false, false, false, true, None, true),
        ("auto-draft", false, false, false, true, None, true),
        ("inherit", false, false, false, true, Some(false), true),
        (
            "request-pending",
            false,
            false,
            false,
            true,
            Some(false),
            true,
        ),
        (
            "request-confirmed",
            false,
            false,
            false,
            true,
            Some(false),
            true,
        ),
        (
            "request-failed",
            false,
            false,
            false,
            true,
            Some(false),
            true,
        ),
        (
            "request-completed",
            false,
            false,
            false,
            true,
            Some(false),
            true,
        ),
        ("compat_protected", false, true, false, false, None, false),
        ("compat_private", false, false, true, false, None, false),
    ];
    statuses
        .iter()
        .map(
            |&(name, public, protected, private, internal, exclude, builtin)| {
                PostStatusObject::new(
                    PostStatusName::new(name),
                    vec![
                        (php_key("label"), s(name)),
                        flag("exclude_from_search", exclude.unwrap_or(internal)),
                        flag("_builtin", builtin),
                        flag("public", public),
                        flag("internal", internal),
                        flag("protected", protected),
                        flag("private", private),
                        flag("publicly_queryable", public),
                        flag("show_in_admin_status_list", !internal || name == "trash"),
                        flag("show_in_admin_all_list", !internal),
                        flag("date_floating", false),
                        (php_key("name"), s(name)),
                    ],
                )
            },
        )
        .collect()
}

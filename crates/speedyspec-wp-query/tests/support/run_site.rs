//! compat/query-run/setup.php's site as `get_posts()`'s ports see it before the `WHERE`: the post objects (the
//! seeded posts, and each registered post type's object with its `query_var`, `hierarchical` and `cap`), the users
//! (five, one per role, with compat_run_roles()'s capabilities), the terms (query-parse's seed, which the run seed
//! shares, with the run's object taxonomies) and a tax query whose SQL is a marker ([`TAX_JOIN`], [`TAX_WHERE`]) a
//! replay matches as a wildcard, since the SQL is `WP_Tax_Query`'s, which the taxonomy port owns.

use std::cell::Cell;
use std::rc::Rc;

use speedyspec_php_serialize::semantics::to_php_int;
use speedyspec_php_serialize::{PhpKey, PhpValue};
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

/// The posts seam over the run seed.
#[derive(Default)]
pub struct RunPosts;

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

    fn get_post(&self, post: &PhpValue) -> Result<PhpValue, QueryError> {
        let id = to_php_int(post);
        Ok(run_posts()
            .iter()
            .find(|p| p.id == id)
            .map_or(PhpValue::Null, run_wp_post))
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

/// The user functions over the run seed, with the step's current user.
#[derive(Default)]
pub struct RunUsers {
    pub current: Cell<i64>,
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
        _args: &[PhpValue],
    ) -> Result<bool, QueryError> {
        let capability = speedyspec_php_serialize::semantics::to_php_string(capability);
        Ok(RUN_USERS
            .iter()
            .find(|(id, _, _)| *id == self.current.get())
            .is_some_and(|(_, _, role)| {
                run_role_caps(role)
                    .iter()
                    .any(|c| c.as_bytes() == capability.as_slice())
            }))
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

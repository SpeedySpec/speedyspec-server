//! In-memory implementations of the ports, for tests and Rust-only use.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;

use speedyspec_router::wordpress::php_parse_str;
use speedyspec_routing::{QueryVars, Rule};
use speedyspec_wp_hooks_contracts::HookValue;

use crate::{
    Multisite, Permalinks, PostLookup, PostQuery, PostRef, PostStatusFlags, PostTypes,
    PublicQueryVars, QueryableTaxonomy, RandomablePostType, RewriteError, RewriteOptions,
    RewriteState, RewriteStateSource, SiteTranslations, SiteUrls, Taxonomies, UrlParsing, UrlParts,
    ViewablePosts, WpLoaded,
};

/// Options in a map; `rewrite_rules` kept as rules.
#[derive(Default)]
pub struct MemoryRewriteOptions {
    values: RefCell<HashMap<String, String>>,
    rules: RefCell<Option<Vec<Rule>>>,
}

impl MemoryRewriteOptions {
    pub fn new() -> MemoryRewriteOptions {
        MemoryRewriteOptions::default()
    }

    pub fn set(&self, name: &str, value: &str) {
        self.values.borrow_mut().insert(name.into(), value.into());
    }

    pub fn get(&self, name: &str) -> Option<String> {
        self.values.borrow().get(name).cloned()
    }

    pub fn stored_rules(&self) -> Option<Vec<Rule>> {
        self.rules.borrow().clone()
    }
}

impl RewriteOptions for MemoryRewriteOptions {
    fn get(&self, name: &str) -> Result<Option<String>, RewriteError> {
        Ok(MemoryRewriteOptions::get(self, name))
    }

    /// Every value held here is a string.
    fn get_string(&self, name: &str) -> Result<Option<String>, RewriteError> {
        Ok(MemoryRewriteOptions::get(self, name))
    }

    fn rules(&self) -> Result<Option<Vec<Rule>>, RewriteError> {
        Ok(self
            .rules
            .borrow()
            .clone()
            .filter(|rules| !rules.is_empty()))
    }

    fn set_rules(&self, rules: &[Rule]) -> Result<(), RewriteError> {
        *self.rules.borrow_mut() = Some(rules.to_vec());
        Ok(())
    }

    fn delete_rules(&self) -> Result<(), RewriteError> {
        *self.rules.borrow_mut() = None;
        Ok(())
    }

    fn update(&self, name: &str, value: &str) -> Result<(), RewriteError> {
        if name == "rewrite_rules" {
            *self.rules.borrow_mut() = None;
        }
        self.set(name, value);
        Ok(())
    }
}

/// State held in a cell; hooks see it as an opaque value.
pub struct MemoryRewriteStateSource {
    state: Rc<RefCell<RewriteState>>,
}

impl MemoryRewriteStateSource {
    pub fn new(state: RewriteState) -> MemoryRewriteStateSource {
        MemoryRewriteStateSource {
            state: Rc::new(RefCell::new(state)),
        }
    }

    /// The shared cell, for a Rust hook callback that changes the state as a plugin would change `$wp_rewrite`.
    pub fn cell(&self) -> Rc<RefCell<RewriteState>> {
        self.state.clone()
    }
}

impl RewriteStateSource for MemoryRewriteStateSource {
    fn load(&self) -> Result<RewriteState, RewriteError> {
        Ok(self.state.borrow().clone())
    }

    fn store(&self, state: &RewriteState) {
        *self.state.borrow_mut() = state.clone();
    }

    fn hook_value(&self) -> HookValue {
        HookValue::Opaque(self.state.clone())
    }
}

/// `site_url()` as a fixed URL, without filters.
pub struct FixedUrls {
    pub site: String,
}

impl SiteUrls for FixedUrls {
    fn site_url(&self) -> Result<String, RewriteError> {
        Ok(self.site.clone())
    }
}

/// A single-site install.
pub struct SingleSite;

impl Multisite for SingleSite {
    fn is_multisite_main_site(&self) -> bool {
        false
    }
}

pub struct FlagWpLoaded(Cell<bool>);

impl FlagWpLoaded {
    pub fn new(loaded: bool) -> FlagWpLoaded {
        FlagWpLoaded(Cell::new(loaded))
    }

    pub fn set(&self, loaded: bool) {
        self.0.set(loaded);
    }
}

impl WpLoaded for FlagWpLoaded {
    fn did_wp_loaded(&self) -> bool {
        self.0.get()
    }
}

/// Registered post types: the custom ones with whether each is hierarchical, the randomable ones, and the
/// `(query_var, post type)` pairs.
#[derive(Default)]
pub struct MemoryPostTypes {
    pub custom: RefCell<Vec<(String, bool)>>,
    pub randomable: RefCell<Vec<RandomablePostType>>,
    pub query_vars: RefCell<Vec<(String, String)>>,
}

impl PostTypes for MemoryPostTypes {
    fn custom_post_types(&self) -> Vec<(String, bool)> {
        self.custom.borrow().clone()
    }

    fn randomable_post_types(&self) -> Result<Vec<RandomablePostType>, RewriteError> {
        Ok(self.randomable.borrow().clone())
    }

    fn query_vars(&self) -> Result<Vec<(String, String)>, RewriteError> {
        Ok(self.query_vars.borrow().clone())
    }
}

/// Publicly queryable taxonomies, in registration order.
#[derive(Default)]
pub struct MemoryTaxonomies(pub RefCell<Vec<QueryableTaxonomy>>);

impl Taxonomies for MemoryTaxonomies {
    fn publicly_queryable(&self) -> Result<Vec<QueryableTaxonomy>, RewriteError> {
        Ok(self.0.borrow().clone())
    }
}

/// Published, publicly viewable posts, each as its path and post type.
#[derive(Default)]
pub struct MemoryViewablePosts(pub RefCell<Vec<(String, String)>>);

impl ViewablePosts for MemoryViewablePosts {
    fn viewable_at(&self, path: &str, post_type: &str) -> Result<bool, RewriteError> {
        Ok(self
            .0
            .borrow()
            .iter()
            .any(|(p, t)| p == path && t == post_type))
    }
}

/// A site with no translations loaded: `_x()` answers its English text.
pub struct UntranslatedSite;

impl SiteTranslations for UntranslatedSite {
    fn random_base(&self) -> Result<String, RewriteError> {
        Ok("random".into())
    }
}

#[derive(Default)]
pub struct MemoryQueryVars(RefCell<Vec<String>>);

impl MemoryQueryVars {
    pub fn added(&self) -> Vec<String> {
        self.0.borrow().clone()
    }
}

/// `WP::$public_query_vars` as WordPress declares it.
pub const DEFAULT_PUBLIC_QUERY_VARS: &[&str] = &[
    "m",
    "p",
    "posts",
    "w",
    "cat",
    "withcomments",
    "withoutcomments",
    "s",
    "search",
    "exact",
    "sentence",
    "calendar",
    "page",
    "paged",
    "more",
    "tb",
    "pb",
    "author",
    "order",
    "orderby",
    "year",
    "monthnum",
    "day",
    "hour",
    "minute",
    "second",
    "name",
    "category_name",
    "tag",
    "feed",
    "author_name",
    "pagename",
    "page_id",
    "error",
    "attachment",
    "attachment_id",
    "subpost",
    "subpost_id",
    "preview",
    "robots",
    "favicon",
    "taxonomy",
    "term",
    "cpage",
    "post_type",
    "embed",
    "random",
];

impl PublicQueryVars for MemoryQueryVars {
    fn add_query_var(&self, name: &str) -> Result<(), RewriteError> {
        self.0.borrow_mut().push(name.into());
        Ok(())
    }

    /// WordPress's defaults, then each added variable.
    fn public_query_vars(&self) -> Result<Vec<String>, RewriteError> {
        Ok(DEFAULT_PUBLIC_QUERY_VARS
            .iter()
            .map(|v| v.to_string())
            .chain(self.0.borrow().iter().cloned())
            .collect())
    }
}

/// Posts in a table, post statuses by name, and the answers `WP_Query` gives particular query variables. Every
/// lookup and query is recorded.
#[derive(Default)]
pub struct MemoryPostLookup {
    pub posts: RefCell<Vec<PostRef>>,
    pub statuses: RefCell<HashMap<String, PostStatusFlags>>,
    /// `(query variables, post ID)`: what `first_post_id` answers for exactly those variables; 0 otherwise.
    pub answers: RefCell<Vec<(QueryVars, u64)>>,
    /// `page_by_path` calls, as `(path, post type)`.
    pub lookups: RefCell<Vec<(String, String)>>,
    pub queries: RefCell<Vec<PostQuery>>,
}

impl PostLookup for MemoryPostLookup {
    /// The post named like the path's last segment, of `post_type` or an attachment (the type first).
    fn page_by_path(&self, path: &str, post_type: &str) -> Result<Option<PostRef>, RewriteError> {
        self.lookups
            .borrow_mut()
            .push((path.into(), post_type.into()));
        let name = path
            .trim_matches('/')
            .rsplit('/')
            .next()
            .unwrap_or_default();
        let posts = self.posts.borrow();
        let named = |t: &str| {
            posts
                .iter()
                .find(|p| p.post_name == name && p.post_type == t)
                .cloned()
        };
        Ok(named(post_type).or_else(|| named("attachment")))
    }

    /// [`MemoryPostLookup::page_by_path`]'s page, recorded the same way.
    fn verbose_page_status(&self, path: &str) -> Result<Option<String>, RewriteError> {
        Ok(self
            .page_by_path(path, "page")?
            .map(|page| page.post_status))
    }

    fn post_status_object(&self, status: &str) -> Result<Option<PostStatusFlags>, RewriteError> {
        Ok(self.statuses.borrow().get(status).copied())
    }

    fn post_exists(&self, id: u64) -> Result<bool, RewriteError> {
        Ok(self.posts.borrow().iter().any(|p| p.id == id))
    }

    fn first_post_id(&self, query: &PostQuery) -> Result<u64, RewriteError> {
        self.queries.borrow_mut().push(query.clone());
        Ok(self
            .answers
            .borrow()
            .iter()
            .find(|(vars, _)| *vars == query.vars)
            .map_or(0, |(_, id)| *id))
    }
}

/// `home_url()` and `set_url_scheme()` over a fixed home URL, without filters.
pub struct FixedPermalinks {
    pub home: String,
}

impl Permalinks for FixedPermalinks {
    fn home_url(&self, path: &str) -> Result<String, RewriteError> {
        Ok(if path.is_empty() {
            self.home.clone()
        } else {
            format!("{}/{}", self.home, path.trim_start_matches('/'))
        })
    }

    /// The scheme given, else `http`, replacing the URL's own (`//host` URLs gain one).
    fn set_url_scheme(&self, url: &str, scheme: Option<&str>) -> Result<String, RewriteError> {
        let scheme = scheme
            .filter(|s| matches!(*s, "http" | "https"))
            .unwrap_or("http");
        let url = url.trim();
        let url = match url.strip_prefix("//") {
            Some(rest) => format!("http://{rest}"),
            None => url.to_string(),
        };
        Ok(match url.find("://") {
            Some(i)
                if i > 0
                    && url[..i]
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b == b'_') =>
            {
                format!("{scheme}{}", &url[i..])
            }
            _ => url,
        })
    }
}

/// `parse_url()` and `parse_str()` in Rust: `parse_str()` is the router's port of PHP's; `parse_url()` covers the
/// URLs WordPress builds (scheme, `//authority` with user info and port, path), not every malformed one PHP takes.
pub struct RustUrlParsing;

impl UrlParsing for RustUrlParsing {
    fn parse_url(&self, url: &str) -> Result<Option<UrlParts>, RewriteError> {
        let mut rest = url;
        let mut parts = UrlParts::default();
        if let Some(colon) = url.find(':') {
            let scheme = &url[..colon];
            let valid = scheme
                .bytes()
                .next()
                .is_some_and(|b| b.is_ascii_alphabetic())
                && scheme
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'-' | b'.'));
            if valid {
                parts.scheme = Some(scheme.to_string());
                rest = &url[colon + 1..];
            }
        }
        if let Some(authority) = rest.strip_prefix("//") {
            let end = authority.find(['/', '?', '#']).unwrap_or(authority.len());
            let host = &authority[..end];
            let host = host.rsplit_once('@').map_or(host, |(_, h)| h);
            let host = if host.starts_with('[') {
                host.find(']').map_or(host, |i| &host[..=i])
            } else {
                host.rsplit_once(':').map_or(host, |(h, _)| h)
            };
            if host.is_empty() {
                return Ok(None);
            }
            parts.host = Some(host.to_string());
            rest = &authority[end..];
        }
        let path = &rest[..rest.find(['?', '#']).unwrap_or(rest.len())];
        parts.path = (!path.is_empty()).then(|| path.to_string());
        Ok(Some(parts))
    }

    fn parse_str(&self, query: &[u8]) -> Result<QueryVars, RewriteError> {
        Ok(php_parse_str(&String::from_utf8_lossy(query)))
    }
}

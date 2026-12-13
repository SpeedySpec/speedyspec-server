//! The rewrite port's outbound ports, answered by WordPress's PHP functions (Gateway) until those areas are ported.

use std::any::Any;
use std::rc::Rc;

use speedyspec_php_ext::{Key, Value};
use speedyspec_routing::{GuardAnswer, QueryValue, QueryVars, Rule, RuleGuard};
use speedyspec_wp_hooks::WpHookApi;
use speedyspec_wp_hooks_contracts::HookName;
use speedyspec_wp_rewrite::{
    Multisite, PageHierarchy, PageRow, Permalinks, PostLookup, PostQuery, PostRef, PostStatusFlags,
    PostTypes, PregMatch, PublicQueryVars, QueryableTaxonomy, RandomContentRedirects,
    RandomablePostType, RewriteError, RewriteObject, RuleMatcher, SiteTranslations, SiteUrls, Taxonomies,
    UrlParsing, UrlParts, ViewablePosts, WpLoaded, verbose_page_index,
};

use crate::values::{int, items, key_text, list, text, truthy};

fn call(function: &str, args: &[Value]) -> Value {
    match speedyspec_php::call(&Value::Str(function.into()), args) {
        Ok(value) => value,
        Err(err) => {
            eprintln!("speedyspec_wordpress: {function}() failed: {err}");
            Value::Null
        }
    }
}

/// `home_url()` and `site_url()`.
pub struct PhpSiteUrls;

impl SiteUrls for PhpSiteUrls {
    fn home_url(&self) -> String {
        text(&call("home_url", &[]))
    }

    fn site_url(&self) -> String {
        text(&call("site_url", &[]))
    }
}

/// `is_multisite() && is_main_site()`.
pub struct PhpMultisite;

impl Multisite for PhpMultisite {
    fn is_multisite_main_site(&self) -> bool {
        truthy(&call("is_multisite", &[])) && truthy(&call("is_main_site", &[]))
    }
}

/// `did_action( 'wp_loaded' )`, answered by the Rust Hook API both languages share.
pub struct HookWpLoaded {
    hooks: Rc<WpHookApi>,
}

impl HookWpLoaded {
    pub fn new(hooks: Rc<WpHookApi>) -> HookWpLoaded {
        HookWpLoaded { hooks }
    }
}

impl WpLoaded for HookWpLoaded {
    fn did_wp_loaded(&self) -> bool {
        self.hooks
            .did_action(&HookName::from("wp_loaded"))
            .unwrap_or(0)
            > 0
    }
}

/// Reading pages through `$wpdb` and WordPress's page functions, which stay PHP until posts are ported. The queries
/// are WordPress's own, run through `$wpdb->get_results()`, so its `query` filter and query counting still fire.
pub struct PhpPageHierarchy;

/// `(id, post_name, post_parent)` rows from `$wpdb->get_results()`'s objects.
fn page_rows(value: &Value) -> Vec<PageRow> {
    list(value)
        .iter()
        .map(|row| {
            let fields = list(row);
            let at = |i: usize| fields.get(i).cloned().unwrap_or(Value::Null);
            PageRow {
                id: int(&at(0)).max(0) as u64,
                name: text(&at(1)),
                parent: int(&at(2)).max(0) as u64,
            }
        })
        .collect()
}

impl PageHierarchy for PhpPageHierarchy {
    fn pages(&self) -> Result<Vec<PageRow>, RewriteError> {
        let code = r#"return static function () {
            global $wpdb;
            $rows = array();
            foreach ($wpdb->get_results("SELECT ID, post_name, post_parent FROM $wpdb->posts WHERE post_type = 'page' AND post_status != 'auto-draft'") as $page) {
                $rows[] = array($page->ID, $page->post_name, $page->post_parent);
            }
            return $rows;
        };"#;
        Ok(page_rows(&run("speedyspec://wp-rewrite-pages", code, &[])?))
    }

    fn attachments_of(&self, parent: u64) -> Result<Vec<PageRow>, RewriteError> {
        let code = r#"return static function ($id) {
            global $wpdb;
            $rows = array();
            foreach ($wpdb->get_results($wpdb->prepare("SELECT ID, post_name, post_parent FROM $wpdb->posts WHERE post_type = 'attachment' AND post_parent = %d", $id)) as $attachment) {
                $rows[] = array($attachment->ID, $attachment->post_name, $attachment->post_parent);
            }
            return $rows;
        };"#;
        Ok(page_rows(&run(
            "speedyspec://wp-rewrite-attachments",
            code,
            &[Value::Int(parent as i64)],
        )?))
    }

    fn hierarchy(&self, pages: &[PageRow]) -> Result<Vec<u64>, RewriteError> {
        let rows = Value::Array(
            pages
                .iter()
                .enumerate()
                .map(|(i, page)| {
                    (
                        Key::Int(i as i64),
                        Value::Array(vec![
                            (Key::Int(0), Value::Str(page.id.to_string())),
                            (Key::Int(1), Value::Str(page.name.clone())),
                            (Key::Int(2), Value::Str(page.parent.to_string())),
                        ]),
                    )
                })
                .collect(),
        );
        let code = r#"return static function ($rows) {
            $pages = array();
            foreach ($rows as $row) {
                $pages[] = (object) array('ID' => $row[0], 'post_name' => $row[1], 'post_parent' => $row[2]);
            }
            $hierarchy = get_page_hierarchy($pages);
            return is_array($hierarchy) ? array_keys($hierarchy) : array();
        };"#;
        Ok(
            list(&run("speedyspec://wp-rewrite-hierarchy", code, &[rows])?)
                .iter()
                .map(|id| int(id).max(0) as u64)
                .collect(),
        )
    }

    fn page_uri(&self, id: u64) -> Result<String, RewriteError> {
        let code = "return static function ($id) { return get_page_uri($id); };";
        Ok(text(&run(
            "speedyspec://wp-rewrite-page-uri",
            code,
            &[Value::Int(id as i64)],
        )?))
    }
}

/// A failed PHP call as a [`RewriteError`]: the exception it threw is the error's cause, so the native functions
/// rethrow it unchanged, as they do a hook callback's.
fn caught(what: &str, failure: speedyspec_php::CallFailure) -> RewriteError {
    RewriteError {
        message: format!("{what} failed: {}", failure.error),
        cause: failure
            .exception
            .map(|exception| Rc::new(exception) as Rc<dyn Any>),
    }
}

/// Runs `code`, which returns a static closure, with `args`. What it throws (WordPress's filters and functions it
/// calls) propagates as the error's cause, as it does out of WordPress's `rewrite_rules()`.
fn run(name: &str, code: &str, args: &[Value]) -> Result<Value, RewriteError> {
    let callback = speedyspec_php::eval(name, code)
        .map_err(|err| RewriteError::new(format!("{name} failed: {err}")))?;
    speedyspec_php::call_catching(&callback, args).map_err(|failure| caught(name, failure))
}

/// A PHP string, or `null`, as an option.
fn optional_text(value: &Value) -> Option<String> {
    match value {
        Value::Null => None,
        other => Some(text(other)),
    }
}

/// Post types through `get_post_types()`, which stays PHP until post types are wired to Rust.
pub struct PhpPostTypes;

impl PostTypes for PhpPostTypes {
    fn custom_post_types(&self) -> Vec<(String, bool)> {
        let args = Value::Array(vec![(Key::Str("_builtin".into()), Value::Bool(false))]);
        items(&call("get_post_types", &[args]))
            .into_iter()
            .map(|(_, name)| {
                let name = text(&name);
                let hierarchical = truthy(&call(
                    "is_post_type_hierarchical",
                    &[Value::Str(name.clone())],
                ));
                (name, hierarchical)
            })
            .collect()
    }

    fn randomable_post_types(&self) -> Result<Vec<RandomablePostType>, RewriteError> {
        let code = r#"return static function () {
            $types = array();
            foreach (get_post_types(array('randomable' => true), 'objects') as $type) {
                $rewrite = $type->rewrite;
                $types[] = array(
                    (string) $type->name,
                    is_string($type->has_archive) ? $type->has_archive : null,
                    is_array($rewrite),
                    is_array($rewrite) && isset($rewrite['slug']) && is_string($rewrite['slug']) ? $rewrite['slug'] : null,
                );
            }
            return $types;
        };"#;
        Ok(list(&run("speedyspec://wp-rewrite-randomable", code, &[])?)
            .iter()
            .map(|entry| {
                let fields = list(entry);
                let at = |i: usize| fields.get(i).cloned().unwrap_or(Value::Null);
                RandomablePostType {
                    name: text(&at(0)),
                    archive_slug: optional_text(&at(1)),
                    rewrites: truthy(&at(2)),
                    rewrite_slug: optional_text(&at(3)),
                }
            })
            .collect())
    }

    fn query_vars(&self) -> Result<Vec<(String, String)>, RewriteError> {
        let code = r#"return static function () {
            $vars = array();
            foreach (get_post_types(array(), 'objects') as $post_type => $t) {
                if (! empty($t->query_var)) {
                    $vars[] = array((string) $t->query_var, (string) $post_type);
                }
            }
            return $vars;
        };"#;
        Ok(list(&run("speedyspec://wp-rewrite-post-type-query-vars", code, &[])?)
            .iter()
            .map(|pair| {
                let fields = list(pair);
                let at = |i: usize| fields.get(i).map(text).unwrap_or_default();
                (at(0), at(1))
            })
            .collect())
    }
}

/// `get_taxonomies( array( 'publicly_queryable' => true ), 'objects' )`, which stays PHP until taxonomies are ported.
pub struct PhpTaxonomies;

impl Taxonomies for PhpTaxonomies {
    fn publicly_queryable(&self) -> Result<Vec<QueryableTaxonomy>, RewriteError> {
        let code = r#"return static function () {
            $taxonomies = array();
            foreach (get_taxonomies(array('publicly_queryable' => true), 'objects') as $taxonomy) {
                $rewrite = $taxonomy->rewrite;
                $taxonomies[] = array(
                    (string) $taxonomy->name,
                    is_array($rewrite) && isset($rewrite['slug']) && is_string($rewrite['slug']) ? $rewrite['slug'] : null,
                    array_values(array_map('strval', (array) $taxonomy->object_type)),
                );
            }
            return $taxonomies;
        };"#;
        Ok(list(&run("speedyspec://wp-rewrite-taxonomies", code, &[])?)
            .iter()
            .map(|entry| {
                let fields = list(entry);
                let at = |i: usize| fields.get(i).cloned().unwrap_or(Value::Null);
                QueryableTaxonomy {
                    name: text(&at(0)),
                    rewrite_slug: optional_text(&at(1)),
                    object_types: list(&at(2)).iter().map(text).collect(),
                }
            })
            .collect())
    }
}

/// `get_page_by_path( $path, OBJECT, $post_type )` and `is_post_publicly_viewable()`, which stay PHP until posts are
/// ported.
pub struct PhpViewablePosts;

impl ViewablePosts for PhpViewablePosts {
    fn viewable_at(&self, path: &str, post_type: &str) -> Result<bool, RewriteError> {
        let code = r#"return static function ($path, $post_type) {
            $post = get_page_by_path($path, OBJECT, $post_type);
            return $post instanceof WP_Post && is_post_publicly_viewable($post);
        };"#;
        Ok(truthy(&run(
            "speedyspec://wp-rewrite-viewable-post",
            code,
            &[Value::Str(path.into()), Value::Str(post_type.into())],
        )?))
    }
}

/// `wp_is_random_content_redirect_enabled()`, from query.php, which stays PHP until queries are ported. An exception
/// it throws is the error's cause, so the native functions rethrow it unchanged, as they do a hook callback's.
pub struct PhpRandomContentRedirects;

impl RandomContentRedirects for PhpRandomContentRedirects {
    fn enabled(&self) -> Result<bool, RewriteError> {
        speedyspec_php::call_catching(
            &Value::Str("wp_is_random_content_redirect_enabled".into()),
            &[],
        )
        .map(|enabled| truthy(&enabled))
        .map_err(|failure| caught("wp_is_random_content_redirect_enabled()", failure))
    }
}

/// The default random base in the site language, through WordPress's i18n functions, which stay PHP until i18n is
/// ported.
pub struct PhpSiteTranslations;

impl SiteTranslations for PhpSiteTranslations {
    fn random_base(&self) -> Result<String, RewriteError> {
        let code = r#"return static function () {
            $switched_locale = switch_to_locale(get_locale());
            $random_base = _x('random', 'random content permalink base');
            if ($switched_locale) {
                restore_previous_locale();
            }
            return $random_base;
        };"#;
        Ok(text(&run(
            "speedyspec://wp-rewrite-random-base",
            code,
            &[],
        )?))
    }
}

/// `$wp->add_query_var()`, when `$wp` exists.
pub struct PhpQueryVars;

impl PublicQueryVars for PhpQueryVars {
    fn add_query_var(&self, name: &str) {
        let code = "return static function ($qv) { if (isset($GLOBALS['wp'])) { $GLOBALS['wp']->add_query_var($qv); } };";
        if let Ok(callback) = speedyspec_php::eval("speedyspec://wp-rewrite-query-var", code)
            && let Err(err) = speedyspec_php::call(&callback, &[Value::Str(name.into())])
        {
            eprintln!("speedyspec_wordpress: \\$wp->add_query_var() failed: {err}");
        }
    }

    /// `$wp->public_query_vars`'s strings. Reading it from a missing `$wp` (or a non-array) fails as `in_array()`
    /// does in WordPress, with PHP's own `TypeError` as the cause.
    fn public_query_vars(&self) -> Result<Vec<String>, RewriteError> {
        let code = r#"return static function () {
            $vars = $GLOBALS['wp']->public_query_vars;
            if (! is_array($vars)) {
                in_array('', $vars, true);
            }
            return array_values(array_filter($vars, 'is_string'));
        };"#;
        Ok(list(&run("speedyspec://wp-rewrite-public-query-vars", code, &[])?)
            .iter()
            .map(text)
            .collect())
    }
}

/// WordPress's verbose page check, in PHP: a rule whose query sets `pagename=$matches[N]` matches only when that
/// page exists with a status that is public, protected or private, or not excluded from search.
///
/// A PHP exception from `get_page_by_path()` or `get_post_status_object()` (or a filter they run) is not an answer:
/// the guard answers `Unavailable`, which ends matching with an error, and keeps the failure, whose cause the native
/// function rethrows unchanged, as the exception leaves WordPress's loop.
#[derive(Default)]
pub struct PhpPageByPath {
    failure: std::cell::RefCell<Option<RewriteError>>,
}

impl PhpPageByPath {
    pub fn new() -> PhpPageByPath {
        PhpPageByPath::default()
    }

    /// The failure that made the guard answer `Unavailable`, if any.
    pub fn take_failure(&self) -> Option<RewriteError> {
        self.failure.borrow_mut().take()
    }
}

impl RuleGuard for PhpPageByPath {
    fn check(&self, rule: &Rule, captures: &[Option<String>]) -> GuardAnswer {
        let Some(index) = verbose_page_index(&rule.query) else {
            return GuardAnswer::Accept;
        };
        let path = captures.get(index).cloned().flatten().unwrap_or_default();
        let code = r#"return static function ($path) {
            if (empty($GLOBALS['wp_rewrite']->use_verbose_page_rules)) { return true; }
            $page = get_page_by_path($path);
            if (!$page) { return false; }
            $status = get_post_status_object($page->post_status);
            return !(!$status->public && !$status->protected && !$status->private && $status->exclude_from_search);
        };"#;
        match run(
            "speedyspec://wp-rewrite-page-guard",
            code,
            &[Value::Str(path)],
        ) {
            Ok(value) if truthy(&value) => GuardAnswer::Accept,
            Ok(_) => GuardAnswer::Reject,
            Err(err) => {
                *self.failure.borrow_mut() = Some(err);
                GuardAnswer::Unavailable
            }
        }
    }
}

/// PCRE itself: `preg_match( "#^$pattern#", $subject, $matches )` run by PHP, so the semantics, the warnings and the
/// capture array are PHP's own. An exception (an error handler that throws on the warning) is the error's cause, so
/// the native functions rethrow it unchanged, as WordPress's loop lets it out.
pub struct PhpPcre;

/// A string as PHP holds it: `Value::Str` when it is UTF-8, else `Value::Bytes`.
pub(crate) fn php_string(bytes: Vec<u8>) -> Value {
    match String::from_utf8(bytes) {
        Ok(text) => Value::Str(text),
        Err(err) => Value::Bytes(err.into_bytes()),
    }
}

/// PHP's string conversion, as bytes.
pub(crate) fn php_bytes(value: &Value) -> Vec<u8> {
    match value {
        Value::Bytes(bytes) => bytes.clone(),
        other => text(other).into_bytes(),
    }
}

impl RuleMatcher for PhpPcre {
    fn captures(&self, pattern: &[u8], subject: &[u8]) -> Result<PregMatch, RewriteError> {
        let code = r#"return static function ($pattern, $subject) {
            $found = preg_match($pattern, $subject, $matches);
            return 1 === $found ? $matches : $found;
        };"#;
        let mut delimited = Vec::with_capacity(pattern.len() + 3);
        delimited.extend_from_slice(b"#^");
        delimited.extend_from_slice(pattern);
        delimited.push(b'#');
        let found = run(
            "speedyspec://wp-rewrite-preg-match",
            code,
            &[php_string(delimited), php_string(subject.to_vec())],
        )?;
        Ok(match found {
            // Numbered groups only (a named group is also listed under its name), at their own index.
            Value::Array(entries) => {
                let mut captures: Vec<Option<Vec<u8>>> = Vec::new();
                for (key, value) in entries {
                    if let Key::Int(i) = key
                        && let Ok(i) = usize::try_from(i)
                    {
                        if captures.len() <= i {
                            captures.resize(i + 1, None);
                        }
                        captures[i] = Some(php_bytes(&value));
                    }
                }
                PregMatch::Matched(captures)
            }
            Value::Int(0) => PregMatch::NoMatch,
            _ => PregMatch::Failed,
        })
    }
}

/// Query variables as the PHP array `WP_Query` takes: an integer-like key becomes an integer key, as PHP makes it.
pub(crate) fn query_vars_value(vars: &QueryVars) -> Value {
    Value::Array(
        vars.iter()
            .map(|(key, value)| {
                let value = match value {
                    QueryValue::Text(text) => Value::Str(text.clone()),
                    QueryValue::Map(entries) => query_vars_value(entries),
                };
                (php_key(key), value)
            })
            .collect(),
    )
}

/// The array `new WP_Query()` receives: the variables, `page` as an integer when
/// `wp_resolve_numeric_slug_conflicts()` set it.
fn query_args(query: &PostQuery) -> Value {
    let mut args = query_vars_value(&query.vars);
    if query.page_is_int
        && let Value::Array(entries) = &mut args
        && let Some(entry) = entries.iter_mut().find(|(key, _)| matches!(key, Key::Str(k) if k == "page"))
    {
        entry.1 = Value::Int(int(&entry.1));
    }
    args
}

/// PHP turns a decimal-integer string key into an integer key.
pub(crate) fn php_key(key: &str) -> Key {
    match key.parse::<i64>() {
        Ok(i) if i.to_string() == key => Key::Int(i),
        _ => Key::Str(key.to_string()),
    }
}

/// A PHP array as query variables: `null` entries left out (`isset()` is false for them), every other scalar as its
/// string, nested arrays kept.
pub(crate) fn query_vars_of(value: &Value) -> QueryVars {
    items(value)
        .into_iter()
        .filter_map(|(key, value)| {
            let value = match &value {
                Value::Null => return None,
                Value::Array(_) => QueryValue::Map(query_vars_of(&value)),
                Value::Bool(false) => QueryValue::Text(String::new()),
                other => QueryValue::Text(String::from_utf8_lossy(&php_bytes(other)).into_owned()),
            };
            Some((key_text(&key), value))
        })
        .collect()
}

/// Posts through WordPress's post functions and `WP_Query`, which stay PHP until posts and queries are ported. A PHP
/// exception (from a filter, `$wpdb` or a plugin) is the error's cause, so the natives rethrow it unchanged.
pub struct PhpPostLookup;

impl PostLookup for PhpPostLookup {
    fn page_by_path(&self, path: &str, post_type: &str) -> Result<Option<PostRef>, RewriteError> {
        let code = r#"return static function ($path, $post_type) {
            $post = get_page_by_path($path, OBJECT, $post_type);
            if (! ($post instanceof WP_Post)) { return null; }
            return array((int) $post->ID, (string) $post->post_status, (string) $post->post_type,
                (string) $post->post_name, (string) $post->post_date, (string) $post->post_content);
        };"#;
        let found = run(
            "speedyspec://wp-rewrite-page-by-path",
            code,
            &[Value::Str(path.into()), Value::Str(post_type.into())],
        )?;
        Ok(match found {
            Value::Null => None,
            row => {
                let fields = list(&row);
                let at = |i: usize| fields.get(i).cloned().unwrap_or(Value::Null);
                Some(PostRef {
                    id: int(&at(0)).max(0) as u64,
                    status: text(&at(1)),
                    post_type: text(&at(2)),
                    name: text(&at(3)),
                    date: text(&at(4)),
                    content: text(&at(5)),
                })
            }
        })
    }

    fn post_status_object(&self, status: &str) -> Result<Option<PostStatusFlags>, RewriteError> {
        let code = r#"return static function ($status) {
            $object = get_post_status_object($status);
            if (! $object) { return null; }
            return array((bool) $object->public, (bool) $object->protected, (bool) $object->private,
                (bool) $object->exclude_from_search);
        };"#;
        let found = run(
            "speedyspec://wp-rewrite-post-status",
            code,
            &[Value::Str(status.into())],
        )?;
        Ok(match found {
            Value::Null => None,
            flags => {
                let fields = list(&flags);
                let at = |i: usize| fields.get(i).is_some_and(truthy);
                Some(PostStatusFlags {
                    public: at(0),
                    protected: at(1),
                    private: at(2),
                    exclude_from_search: at(3),
                })
            }
        })
    }

    fn post_exists(&self, id: u64) -> Result<bool, RewriteError> {
        let code = "return static function ($id) { return get_post($id) instanceof WP_Post; };";
        Ok(truthy(&run(
            "speedyspec://wp-rewrite-get-post",
            code,
            &[Value::Int(id as i64)],
        )?))
    }

    /// `new WP_Query( $query )`: the post's ID when it found posts and is singular, else 0.
    fn first_post_id(&self, query: &PostQuery) -> Result<u64, RewriteError> {
        let code = r#"return static function ($query) {
            $query = new WP_Query($query);
            return (! empty($query->posts) && $query->is_singular) ? $query->post->ID : 0;
        };"#;
        Ok(int(&run(
            "speedyspec://wp-rewrite-wp-query",
            code,
            &[query_args(query)],
        )?)
        .max(0) as u64)
    }
}

/// `home_url()` and `set_url_scheme()`, WordPress's own (their filters run). A filter's exception is the error's cause.
pub struct PhpPermalinks;

impl Permalinks for PhpPermalinks {
    fn home_url(&self, path: &str) -> Result<String, RewriteError> {
        speedyspec_php::call_catching(&Value::Str("home_url".into()), &[Value::Str(path.into())])
            .map(|url| text(&url))
            .map_err(|failure| caught("home_url()", failure))
    }

    fn set_url_scheme(&self, url: &str, scheme: Option<&str>) -> Result<String, RewriteError> {
        let scheme = scheme.map_or(Value::Null, |s| Value::Str(s.into()));
        speedyspec_php::call_catching(
            &Value::Str("set_url_scheme".into()),
            &[Value::Str(url.into()), scheme],
        )
        .map(|url| text(&url))
        .map_err(|failure| caught("set_url_scheme()", failure))
    }
}

/// `url_to_postid()`'s reads of `$wp_rewrite` (Adapter): each runs WordPress's own expression on the live global at
/// the moment WordPress evaluates it, so a subclass's overrides run, a property a callback wrote is the one read,
/// nothing is written back, and a missing `$wp_rewrite` fails with PHP's own `Error`.
pub struct PhpRewriteObject;

impl PhpRewriteObject {
    fn read(name: &str, expression: &str) -> Result<Value, RewriteError> {
        run(
            name,
            &format!("return static function () {{ global $wp_rewrite; return {expression}; }};"),
            &[],
        )
    }
}

impl RewriteObject for PhpRewriteObject {
    /// `$rewrite = $wp_rewrite->wp_rewrite_rules()`; `empty( $rewrite )` is no rules, and the loop walks
    /// `(array) $rewrite`.
    fn wp_rewrite_rules(&self) -> Result<Vec<Rule>, RewriteError> {
        let rules = Self::read(
            "speedyspec://url-to-postid/wp-rewrite-rules",
            "( static function ( $rewrite ) { return empty( $rewrite ) ? array() : (array) $rewrite; } )( $wp_rewrite->wp_rewrite_rules() )",
        )?;
        Ok(crate::values::rules(&rules))
    }

    fn using_index_permalinks(&self) -> Result<bool, RewriteError> {
        Self::read(
            "speedyspec://url-to-postid/using-index-permalinks",
            "(bool) $wp_rewrite->using_index_permalinks()",
        )
        .map(|value| truthy(&value))
    }

    /// `$wp_rewrite->index . '/'` without the slash: PHP's string conversion.
    fn index(&self) -> Result<String, RewriteError> {
        Self::read("speedyspec://url-to-postid/index", "(string) $wp_rewrite->index").map(|value| text(&value))
    }

    fn use_verbose_page_rules(&self) -> Result<bool, RewriteError> {
        Self::read(
            "speedyspec://url-to-postid/use-verbose-page-rules",
            "(bool) $wp_rewrite->use_verbose_page_rules",
        )
        .map(|value| truthy(&value))
    }
}

/// PHP's own `parse_url()` and `parse_str()`.
pub struct PhpUrlParsing;

impl UrlParsing for PhpUrlParsing {
    fn parse_url(&self, url: &str) -> Result<Option<UrlParts>, RewriteError> {
        let code = r#"return static function ($url) {
            $parts = parse_url($url);
            if (false === $parts) { return false; }
            return array($parts['scheme'] ?? null, $parts['host'] ?? null, $parts['path'] ?? null);
        };"#;
        let parts = run(
            "speedyspec://wp-rewrite-parse-url",
            code,
            &[Value::Str(url.into())],
        )?;
        if matches!(parts, Value::Bool(false)) {
            return Ok(None);
        }
        let fields = list(&parts);
        let at = |i: usize| fields.get(i).and_then(optional_text);
        Ok(Some(UrlParts {
            scheme: at(0),
            host: at(1),
            path: at(2),
        }))
    }

    fn parse_str(&self, query: &[u8]) -> Result<QueryVars, RewriteError> {
        let code = r#"return static function ($query) {
            parse_str($query, $vars);
            return $vars;
        };"#;
        Ok(query_vars_of(&run(
            "speedyspec://wp-rewrite-parse-str",
            code,
            &[php_string(query.to_vec())],
        )?))
    }
}

/// The rewrite options through WordPress's PHP option functions (`get_option()` and the rest), for a worker whose
/// options are not wired to Rust yet: whatever answers those functions (the options port's native functions, or
/// WordPress's own) answers the rewrite API too.
pub struct PhpRewriteOptions;

fn option_error(
    function: &str,
    err: impl std::fmt::Display,
) -> speedyspec_wp_rewrite::RewriteError {
    speedyspec_wp_rewrite::RewriteError::new(format!("{function}() failed: {err}"))
}

fn php(function: &str, args: &[Value]) -> Result<Value, speedyspec_wp_rewrite::RewriteError> {
    speedyspec_php::call(&Value::Str(function.into()), args)
        .map_err(|err| option_error(function, err))
}

impl speedyspec_wp_rewrite::RewriteOptions for PhpRewriteOptions {
    fn get(&self, name: &str) -> Result<Option<String>, speedyspec_wp_rewrite::RewriteError> {
        Ok(match php("get_option", &[Value::Str(name.into())])? {
            Value::Str(s) => Some(s),
            Value::Int(i) => Some(i.to_string()),
            _ => None,
        })
    }

    fn get_string(
        &self,
        name: &str,
    ) -> Result<Option<String>, speedyspec_wp_rewrite::RewriteError> {
        Ok(match php("get_option", &[Value::Str(name.into())])? {
            Value::Str(s) => Some(s),
            Value::Bytes(b) => Some(String::from_utf8_lossy(&b).into_owned()),
            _ => None,
        })
    }

    fn rules(
        &self,
    ) -> Result<Option<Vec<speedyspec_routing::Rule>>, speedyspec_wp_rewrite::RewriteError> {
        let value = php("get_option", &[Value::Str("rewrite_rules".into())])?;
        Ok(match &value {
            Value::Array(entries) if !entries.is_empty() => Some(crate::values::rules(&value)),
            _ => None,
        })
    }

    fn set_rules(
        &self,
        rules: &[speedyspec_routing::Rule],
    ) -> Result<(), speedyspec_wp_rewrite::RewriteError> {
        php(
            "update_option",
            &[
                Value::Str("rewrite_rules".into()),
                crate::values::rules_value(rules),
            ],
        )?;
        Ok(())
    }

    fn delete_rules(&self) -> Result<(), speedyspec_wp_rewrite::RewriteError> {
        php("delete_option", &[Value::Str("rewrite_rules".into())])?;
        Ok(())
    }

    fn update(&self, name: &str, value: &str) -> Result<(), speedyspec_wp_rewrite::RewriteError> {
        php(
            "update_option",
            &[Value::Str(name.into()), Value::Str(value.into())],
        )?;
        Ok(())
    }
}

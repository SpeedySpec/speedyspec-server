//! `WP_User_Query`'s rules (class-wp-user-query.php and user.php, WordPress 7.2-RC2) over memory hooks, a recording
//! fake `wpdb` whose `prepare()` follows wpdb's rules, and fakes of the query's ports.

use std::cell::RefCell;
use std::rc::Rc;

use speedyspec_data::Statement;
use speedyspec_php_serialize::{PhpKey, PhpValue, from_hook_value};
use speedyspec_wp_db_contracts::{Field, QueryOutcome, WpDbError, WpRow, WpValue, Wpdb};
use speedyspec_wp_hooks::{IgnoreDeprecations, WpHookApi};
use speedyspec_wp_hooks_contracts::{Callback, HookName, HookValue, Key};
use speedyspec_wp_hooks_memory::MemoryHookStore;
use speedyspec_wp_object_cache_contracts::{ObjectCache, ObjectCacheError};
use speedyspec_wp_options_contracts::{NetworkOptions, OptionsError};
use speedyspec_wp_users::{
    NativeUserCounts, NativeUserQueries, RustSteps, UserQueryPorts, UserQueryRoles, UserQuerySteps,
    default_search_columns, esc_like, fill_query_vars, parse_id_list, parse_order, prepare_query,
    query, sanitize_key, search_wild,
};
use speedyspec_wp_users_contracts::{
    ActionCounts, CountSchedule, Formatting, Microtime, Notices, Sites, SqlText, Translator,
    UserCacheWarmer, UserCounts, UserError, UserQueries, UserQueryClauses, UserQueryPosts,
    UserQueryState,
};

// ---------------------------------------------------------------------------------------------------------------
// Values.

fn s(text: &str) -> PhpValue {
    PhpValue::Str(text.as_bytes().to_vec())
}

fn k(text: &str) -> PhpKey {
    PhpKey::Str(text.as_bytes().to_vec())
}

fn arr(pairs: Vec<(&str, PhpValue)>) -> PhpValue {
    PhpValue::Array(pairs.into_iter().map(|(n, v)| (k(n), v)).collect())
}

fn list(values: Vec<PhpValue>) -> PhpValue {
    PhpValue::Array(
        values
            .into_iter()
            .enumerate()
            .map(|(i, v)| (PhpKey::Int(i as i64), v))
            .collect(),
    )
}

fn get<'a>(array: &'a PhpValue, name: &str) -> &'a PhpValue {
    match array {
        PhpValue::Array(items) => items
            .iter()
            .find(|(key, _)| *key == k(name))
            .map(|(_, v)| v)
            .unwrap_or(&PhpValue::Null),
        _ => &PhpValue::Null,
    }
}

/// A value as readable text: strings quoted, arrays as `{key: value, …}`.
fn show(value: &PhpValue) -> String {
    match value {
        PhpValue::Str(b) => format!("{:?}", String::from_utf8_lossy(b)),
        PhpValue::Array(items) => format!(
            "{{{}}}",
            items
                .iter()
                .map(|(key, v)| match key {
                    PhpKey::Int(i) => format!("{i}: {}", show(v)),
                    PhpKey::Str(b) => format!("{:?}: {}", String::from_utf8_lossy(b), show(v)),
                })
                .collect::<Vec<_>>()
                .join(", ")
        ),
        other => format!("{other:?}"),
    }
}

fn text(value: &PhpValue) -> String {
    match value {
        PhpValue::Str(b) => String::from_utf8_lossy(b).into_owned(),
        PhpValue::Null => String::new(),
        other => format!("{other:?}"),
    }
}

// ---------------------------------------------------------------------------------------------------------------
// Fakes.

/// wpdb: `prepare()` quotes `%s` with `addslashes()` and writes `{ph}` for a `%` inside an argument (wpdb's
/// placeholder escape), `%d` as an int; reads answer the scripted rows; every statement is recorded.
#[derive(Default)]
struct FakeWpdb {
    sent: RefCell<Vec<String>>,
    answers: RefCell<Vec<(String, Vec<WpRow>)>>,
}

fn row(cols: &[(&str, &str)]) -> WpRow {
    WpRow {
        fields: cols
            .iter()
            .map(|(n, v)| ((*n).to_owned(), Some(v.as_bytes().to_vec())))
            .collect(),
    }
}

impl FakeWpdb {
    fn answer(&self, starts: &str, rows: Vec<WpRow>) {
        self.answers.borrow_mut().push((starts.to_owned(), rows));
    }
}

fn wp_text(value: &WpValue) -> String {
    match value {
        WpValue::Str(s) => s.clone(),
        WpValue::Bytes(b) => String::from_utf8_lossy(b).into_owned(),
        WpValue::Int(i) => i.to_string(),
        WpValue::Float(f) => f.to_string(),
        WpValue::Bool(true) => "1".into(),
        _ => String::new(),
    }
}

fn wp_int(value: &WpValue) -> i64 {
    match value {
        WpValue::Int(i) => *i,
        WpValue::Float(f) => *f as i64,
        WpValue::Bool(b) => i64::from(*b),
        other => wp_text(other)
            .trim()
            .chars()
            .take_while(|c| c.is_ascii_digit() || *c == '-')
            .collect::<String>()
            .parse()
            .unwrap_or(0),
    }
}

impl Wpdb for FakeWpdb {
    fn table_name(&self, logical: &str) -> String {
        format!("wp_{logical}")
    }
    fn query_statement(&self, _: Statement) -> Result<QueryOutcome, WpDbError> {
        unreachable!("the user query sends text")
    }
    fn query_bytes(&self, sql: &[u8]) -> Result<QueryOutcome, WpDbError> {
        let sql = String::from_utf8_lossy(sql).into_owned();
        self.sent.borrow_mut().push(sql.clone());
        let rows = self
            .answers
            .borrow()
            .iter()
            .find(|(starts, _)| sql.contains(starts.as_str()))
            .map(|(_, rows)| rows.clone())
            .unwrap_or_default();
        Ok(QueryOutcome::Rows(Rc::new(rows)))
    }
    fn prepare(&self, query: Option<&[u8]>, args: &[WpValue]) -> Option<Vec<u8>> {
        let query = String::from_utf8_lossy(query?).into_owned();
        let mut out = String::new();
        let mut args = args.iter();
        let mut chars = query.chars().peekable();
        while let Some(c) = chars.next() {
            if c != '%' {
                out.push(c);
                continue;
            }
            match chars.next() {
                Some('s') => {
                    let arg = wp_text(args.next().unwrap_or(&WpValue::Null));
                    let escaped = arg
                        .replace('\\', "\\\\")
                        .replace('\'', "\\'")
                        .replace('"', "\\\"")
                        .replace('%', "{ph}");
                    out.push_str(&format!("'{escaped}'"));
                }
                Some('d') => {
                    out.push_str(&wp_int(args.next().unwrap_or(&WpValue::Null)).to_string())
                }
                Some('%') => out.push('%'),
                Some(other) => {
                    out.push('%');
                    out.push(other);
                }
                None => out.push('%'),
            }
        }
        Some(out.into_bytes())
    }
    fn process_fields(
        &self,
        _: &str,
        _: &[(String, WpValue)],
        _: Option<&[String]>,
    ) -> Result<Vec<Field>, WpDbError> {
        Ok(Vec::new())
    }
    fn insert(
        &self,
        _: &str,
        _: &[(String, WpValue)],
        _: Option<&[String]>,
    ) -> Result<u64, WpDbError> {
        Ok(0)
    }
    fn update(
        &self,
        _: &str,
        _: &[(String, WpValue)],
        _: &[(String, WpValue)],
        _: Option<&[String]>,
        _: Option<&[String]>,
    ) -> Result<u64, WpDbError> {
        Ok(0)
    }
    fn delete(
        &self,
        _: &str,
        _: &[(String, WpValue)],
        _: Option<&[String]>,
    ) -> Result<u64, WpDbError> {
        Ok(0)
    }
    fn insert_id(&self) -> u64 {
        0
    }
    fn suppress_errors(&self, _: bool) -> bool {
        false
    }
    fn charset(&self) -> String {
        "utf8mb4".into()
    }
}

/// A map cache keyed by group and key.
#[derive(Default)]
struct MapCache(
    RefCell<Vec<((String, String), HookValue)>>,
    RefCell<Vec<i64>>,
);

fn hkey(value: &HookValue) -> String {
    format!("{value:?}")
}

impl ObjectCache for MapCache {
    fn get(
        &self,
        key: &HookValue,
        group: &HookValue,
        _: bool,
    ) -> Result<Option<HookValue>, ObjectCacheError> {
        let id = (hkey(group), hkey(key));
        Ok(self
            .0
            .borrow()
            .iter()
            .find(|(k, _)| *k == id)
            .map(|(_, v)| v.clone()))
    }
    fn read_with(
        &self,
        key: &HookValue,
        group: &HookValue,
        force: bool,
        reader: &mut dyn FnMut(Option<&HookValue>),
    ) -> Result<(), ObjectCacheError> {
        let value = self.get(key, group, force)?;
        reader(value.as_ref());
        Ok(())
    }
    fn get_multiple(
        &self,
        _: &[HookValue],
        _: &HookValue,
        _: bool,
    ) -> Result<Vec<(Key, HookValue)>, ObjectCacheError> {
        unimplemented!("the user query reads one key")
    }
    fn peek(&self, key: &HookValue, group: &HookValue) -> Option<HookValue> {
        self.get(key, group, false).ok().flatten()
    }
    fn add_multiple(
        &self,
        _: Vec<(Key, HookValue)>,
        _: &HookValue,
        _: i64,
    ) -> Result<Vec<(Key, bool)>, ObjectCacheError> {
        unimplemented!("the user query writes one key")
    }
    fn set_multiple(
        &self,
        _: Vec<(Key, HookValue)>,
        _: &HookValue,
        _: i64,
    ) -> Result<Vec<(Key, bool)>, ObjectCacheError> {
        unimplemented!("the user query writes one key")
    }
    fn delete_multiple(
        &self,
        _: &[HookValue],
        _: &HookValue,
    ) -> Result<Vec<(Key, bool)>, ObjectCacheError> {
        unimplemented!("the user query deletes nothing")
    }
    fn add_global_groups(&self, _: &[HookValue]) {}
    fn is_persistent(&self) -> bool {
        false
    }
    fn add(
        &self,
        key: &HookValue,
        data: HookValue,
        group: &HookValue,
        expire: i64,
    ) -> Result<bool, ObjectCacheError> {
        if self.get(key, group, false)?.is_some() {
            return Ok(false);
        }
        self.set(key, data, group, expire)
    }
    fn set(
        &self,
        key: &HookValue,
        data: HookValue,
        group: &HookValue,
        expire: i64,
    ) -> Result<bool, ObjectCacheError> {
        self.1.borrow_mut().push(expire);
        let id = (hkey(group), hkey(key));
        let mut map = self.0.borrow_mut();
        map.retain(|(k, _)| *k != id);
        map.push((id, data));
        Ok(true)
    }
    fn delete(&self, key: &HookValue, group: &HookValue) -> Result<bool, ObjectCacheError> {
        let id = (hkey(group), hkey(key));
        self.0.borrow_mut().retain(|(k, _)| *k != id);
        Ok(true)
    }
}

/// The site: single site 1 unless `multisite`, with `wp_` and `wp_2_` prefixes; every switch recorded.
#[derive(Default)]
struct FakeSites {
    multisite: bool,
    large: bool,
    current: RefCell<u64>,
    switches: RefCell<Vec<String>>,
}

impl Sites for FakeSites {
    fn is_multisite(&self) -> Result<bool, UserError> {
        Ok(self.multisite)
    }
    fn current_blog_id(&self) -> Result<u64, UserError> {
        Ok((*self.current.borrow()).max(1))
    }
    fn blog_prefix(&self, site: u64) -> Result<Vec<u8>, UserError> {
        Ok(if site <= 1 || !self.multisite {
            b"wp_".to_vec()
        } else {
            format!("wp_{site}_").into_bytes()
        })
    }
    fn blog_option(&self, _: u64, _: &[u8], default: &PhpValue) -> Result<PhpValue, UserError> {
        Ok(default.clone())
    }
    fn update_blog_option(&self, _: u64, _: &[u8], _: &PhpValue) -> Result<bool, UserError> {
        Ok(true)
    }
    fn switch_to_blog(&self, site: &PhpValue) -> Result<bool, UserError> {
        self.switches.borrow_mut().push(format!("switch {site:?}"));
        Ok(true)
    }
    fn restore_current_blog(&self) -> Result<bool, UserError> {
        self.switches.borrow_mut().push("restore".into());
        Ok(true)
    }
    fn is_large_network_users(&self) -> Result<bool, UserError> {
        Ok(self.large)
    }
}

/// Every notice, in order.
#[derive(Default)]
struct Raised(RefCell<Vec<String>>);

impl Notices for Raised {
    fn doing_it_wrong(
        &self,
        function: &str,
        message: &str,
        version: &str,
    ) -> Result<(), UserError> {
        self.0
            .borrow_mut()
            .push(format!("doing_it_wrong {function} {message} {version}"));
        Ok(())
    }
    fn deprecated_function(&self, f: &str, v: &str, r: &str) -> Result<(), UserError> {
        self.0
            .borrow_mut()
            .push(format!("deprecated_function {f} {v} {r}"));
        Ok(())
    }
    fn deprecated_hook(&self, h: &str, v: &str, r: &str) -> Result<(), UserError> {
        self.0
            .borrow_mut()
            .push(format!("deprecated_hook {h} {v} {r}"));
        Ok(())
    }
    fn deprecated_argument(&self, f: &str, v: &str, m: &str) -> Result<(), UserError> {
        self.0
            .borrow_mut()
            .push(format!("deprecated_argument {f} {v} {m}"));
        Ok(())
    }
    fn trigger_error(&self, f: &str, m: &str, level: i64) -> Result<(), UserError> {
        self.0
            .borrow_mut()
            .push(format!("trigger_error {f} {m} {level}"));
        Ok(())
    }
}

struct Untranslated;
impl Translator for Untranslated {
    fn translate(&self, text: &str, _: Option<&str>) -> Result<String, UserError> {
        Ok(text.to_owned())
    }
}

/// `wp_parse_args()` of a query string: `a=b&c=d` only.
struct Parse;
impl Formatting for Parse {
    fn sanitize_title(&self, t: &PhpValue) -> Result<PhpValue, UserError> {
        Ok(t.clone())
    }
    fn is_email(&self, t: &PhpValue) -> Result<PhpValue, UserError> {
        Ok(t.clone())
    }
    fn specialchars_decode(&self, t: &PhpValue) -> Result<PhpValue, UserError> {
        Ok(t.clone())
    }
    fn sanitize_text_field(&self, t: &PhpValue) -> Result<PhpValue, UserError> {
        Ok(t.clone())
    }
    fn sanitize_user(&self, name: &PhpValue, _: bool) -> Result<PhpValue, UserError> {
        Ok(name.clone())
    }
    fn esc_html(&self, t: &PhpValue) -> Result<PhpValue, UserError> {
        Ok(t.clone())
    }
    fn esc_attr(&self, t: &PhpValue) -> Result<PhpValue, UserError> {
        Ok(t.clone())
    }
    fn esc_url(&self, t: &PhpValue) -> Result<PhpValue, UserError> {
        Ok(t.clone())
    }
    fn esc_js(&self, t: &PhpValue) -> Result<PhpValue, UserError> {
        Ok(t.clone())
    }
    fn parse_args(&self, args: &PhpValue) -> Result<PhpValue, UserError> {
        if let PhpValue::Str(b) = args {
            let text = String::from_utf8_lossy(b).into_owned();
            return Ok(PhpValue::Array(
                text.split('&')
                    .filter(|p| !p.is_empty())
                    .map(|p| {
                        let (n, v) = p.split_once('=').unwrap_or((p, ""));
                        (k(n), s(v))
                    })
                    .collect(),
            ));
        }
        Ok(match args {
            PhpValue::Array(_) => args.clone(),
            PhpValue::Object { properties, .. } => PhpValue::Array(properties.clone()),
            _ => PhpValue::Array(Vec::new()),
        })
    }
}

/// The meta query: an opaque marker; `queries` kept, every call recorded; its SQL a fixed join and where.
struct FakeClauses {
    queries: RefCell<PhpValue>,
    calls: RefCell<Vec<String>>,
    or_relation: bool,
}

impl Default for FakeClauses {
    fn default() -> Self {
        Self {
            queries: RefCell::new(PhpValue::Array(Vec::new())),
            calls: RefCell::new(Vec::new()),
            or_relation: false,
        }
    }
}

impl UserQueryClauses for FakeClauses {
    fn new_meta_query(&self) -> Result<HookValue, UserError> {
        self.calls.borrow_mut().push("new".into());
        *self.queries.borrow_mut() = PhpValue::Array(Vec::new());
        Ok(HookValue::Str("meta".into()))
    }
    fn meta_parse_query_vars(&self, _: &HookValue, qv: &PhpValue) -> Result<(), UserError> {
        self.calls
            .borrow_mut()
            .push(format!("parse {}", text(get(qv, "meta_key"))));
        if let PhpValue::Str(key) = get(qv, "meta_key")
            && !key.is_empty()
        {
            *self.queries.borrow_mut() = list(vec![arr(vec![("key", PhpValue::Str(key.clone()))])]);
        } else if !matches!(get(qv, "meta_key"), PhpValue::Null) {
            *self.queries.borrow_mut() = PhpValue::Array(Vec::new());
        } else {
            // A queries array handed back, as RC2 reparses.
            *self.queries.borrow_mut() = qv.clone();
        }
        Ok(())
    }
    fn meta_queries(&self, _: &HookValue) -> Result<PhpValue, UserError> {
        Ok(self.queries.borrow().clone())
    }
    fn set_meta_queries(&self, _: &HookValue, queries: &PhpValue) -> Result<(), UserError> {
        self.calls
            .borrow_mut()
            .push(format!("set {}", show(queries)));
        *self.queries.borrow_mut() = queries.clone();
        Ok(())
    }
    fn meta_get_sql(
        &self,
        _: &HookValue,
        table: &[u8],
        _: &HookValue,
    ) -> Result<PhpValue, UserError> {
        self.calls
            .borrow_mut()
            .push(format!("get_sql {}", String::from_utf8_lossy(table)));
        Ok(arr(vec![
            ("join", s(" JOIN_META")),
            ("where", s(" AND META")),
        ]))
    }
    fn meta_has_or_relation(&self, _: &HookValue) -> Result<bool, UserError> {
        Ok(self.or_relation)
    }
    fn meta_clauses(&self, _: &HookValue) -> Result<PhpValue, UserError> {
        Ok(arr(vec![(
            "rank_clause",
            arr(vec![("alias", s("wp_usermeta")), ("cast", s("SIGNED"))]),
        )]))
    }
    fn date_query_sql(&self, _: &PhpValue) -> Result<PhpValue, UserError> {
        Ok(s(" AND DATE"))
    }
}

struct FakePosts;
impl UserQueryPosts for FakePosts {
    fn posts_by_author_sql(
        &self,
        post_type: &PhpValue,
        full: bool,
        author: &PhpValue,
        public_only: &PhpValue,
    ) -> Result<Vec<u8>, UserError> {
        Ok(format!(
            "WHERE BY_AUTHOR({},{full},{},{})",
            show(post_type),
            show(author),
            show(public_only)
        )
        .into_bytes())
    }
    fn public_post_types(&self) -> Result<PhpValue, UserError> {
        Ok(arr(vec![("post", s("post")), ("page", s("page"))]))
    }
}

struct FakeSql;
impl SqlText for FakeSql {
    fn placeholder_escape(&self) -> Vec<u8> {
        b"{ph}".to_vec()
    }
    fn remove_placeholder_escape(&self, text: &[u8]) -> Result<Vec<u8>, UserError> {
        Ok(String::from_utf8_lossy(text)
            .replace("{ph}", "%")
            .into_bytes())
    }
    fn esc_sql(&self, data: &PhpValue) -> Result<PhpValue, UserError> {
        Ok(match data {
            PhpValue::Str(b) => s(&String::from_utf8_lossy(b).replace('\'', "\\'")),
            other => other.clone(),
        })
    }
}

struct Fired(i64);
impl ActionCounts for Fired {
    fn did_action(&self, _: &str) -> Result<i64, UserError> {
        Ok(self.0)
    }
}

#[derive(Default)]
struct FakeSchedule {
    next: RefCell<Option<i64>>,
    installing: bool,
    scheduled: RefCell<Vec<(i64, String, String)>>,
}

impl CountSchedule for FakeSchedule {
    fn next_scheduled(&self, _: &str) -> Result<HookValue, UserError> {
        Ok(self
            .next
            .borrow()
            .map_or(HookValue::Bool(false), HookValue::Int))
    }
    fn schedule_event(
        &self,
        at: i64,
        recurrence: &str,
        hook: &str,
    ) -> Result<HookValue, UserError> {
        self.scheduled
            .borrow_mut()
            .push((at, recurrence.into(), hook.into()));
        *self.next.borrow_mut() = Some(at);
        Ok(HookValue::Bool(true))
    }
    fn installing(&self) -> Result<bool, UserError> {
        Ok(self.installing)
    }
    fn time(&self) -> i64 {
        1_767_225_600
    }
}

#[derive(Default)]
struct Warmed(RefCell<Vec<HookValue>>);
impl UserCacheWarmer for Warmed {
    fn cache_users(&self, ids: &HookValue) -> Result<(), UserError> {
        self.0.borrow_mut().push(ids.clone());
        Ok(())
    }
}

struct Clock;
impl Microtime for Clock {
    fn microtime(&self) -> Result<Vec<u8>, UserError> {
        Ok(b"0.00000000 1767225600".to_vec())
    }
}

/// `$wp_roles`: administrator, editor, author and subscriber with their usual capabilities.
struct Roles;
impl UserQueryRoles for Roles {
    fn names(&self, _: &PhpValue) -> Result<PhpValue, UserError> {
        Ok(arr(vec![
            ("administrator", s("Administrator")),
            ("editor", s("Editor")),
            ("author", s("Author")),
            ("subscriber", s("Subscriber")),
        ]))
    }
    fn roles_for_site(&self, _: u64) -> Result<PhpValue, UserError> {
        let caps = |names: &[&str]| {
            arr(vec![(
                "capabilities",
                PhpValue::Array(names.iter().map(|n| (k(n), PhpValue::Bool(true))).collect()),
            )])
        };
        Ok(arr(vec![
            (
                "administrator",
                caps(&["manage_options", "edit_posts", "publish_posts"]),
            ),
            (
                "editor",
                caps(&["edit_posts", "publish_posts", "moderate_comments"]),
            ),
            ("author", caps(&["edit_posts", "publish_posts"])),
            ("subscriber", caps(&["read"])),
        ]))
    }
}

#[derive(Default)]
struct NoNetwork(RefCell<Vec<(Option<u64>, String)>>);
impl NetworkOptions for NoNetwork {
    fn get_network_option(
        &self,
        _: Option<u64>,
        _: &str,
        default: Option<HookValue>,
    ) -> Result<HookValue, OptionsError> {
        Ok(default.unwrap_or(HookValue::Bool(false)))
    }
    fn add_network_option(
        &self,
        _: Option<u64>,
        _: &str,
        _: HookValue,
    ) -> Result<bool, OptionsError> {
        Ok(true)
    }
    fn update_network_option(
        &self,
        id: Option<u64>,
        name: &str,
        value: HookValue,
    ) -> Result<bool, OptionsError> {
        self.0.borrow_mut().push((id, format!("{name}={value:?}")));
        Ok(true)
    }
    fn delete_network_option(&self, _: Option<u64>, _: &str) -> Result<bool, OptionsError> {
        Ok(true)
    }
}

struct Rig {
    hooks: WpHookApi,
    wpdb: FakeWpdb,
    cache: MapCache,
    network: NoNetwork,
    sites: FakeSites,
    notices: Raised,
    clauses: FakeClauses,
    schedule: FakeSchedule,
    warmer: Warmed,
    fired: Fired,
    log: Rc<RefCell<Vec<String>>>,
}

impl Rig {
    fn new(multisite: bool) -> Rig {
        Rig {
            hooks: WpHookApi::new(Rc::new(MemoryHookStore::new()), Rc::new(IgnoreDeprecations)),
            wpdb: FakeWpdb::default(),
            cache: MapCache::default(),
            network: NoNetwork::default(),
            sites: FakeSites {
                multisite,
                ..FakeSites::default()
            },
            notices: Raised::default(),
            clauses: FakeClauses::default(),
            schedule: FakeSchedule::default(),
            warmer: Warmed::default(),
            fired: Fired(1),
            log: Rc::new(RefCell::new(Vec::new())),
        }
    }

    fn ports(&self) -> UserQueryPorts<'_> {
        UserQueryPorts {
            hooks: &self.hooks,
            wpdb: &self.wpdb,
            cache: &self.cache,
            network: &self.network,
            sites: &self.sites,
            notices: &self.notices,
            translator: &Untranslated,
            formatting: &Parse,
            clauses: &self.clauses,
            posts: &FakePosts,
            sql: &FakeSql,
            actions: &self.fired,
            schedule: &self.schedule,
            warmer: &self.warmer,
            clock: &Clock,
            roles: &Roles,
        }
    }

    /// Logs every run of `hook` with its arguments, answering the first unchanged.
    fn watch(&self, hook: &str) {
        let log = Rc::clone(&self.log);
        let name = hook.to_owned();
        self.hooks
            .add_filter(
                &HookName::from(hook),
                Callback::rust(&format!("watch_{hook}"), move |args: &[HookValue]| {
                    let shown: Vec<String> = args
                        .iter()
                        .map(|a| from_hook_value(a).map_or("<object>".into(), |v| show(&v)))
                        .collect();
                    log.borrow_mut()
                        .push(format!("{name}({})", shown.join(", ")));
                    Ok(args.first().cloned().unwrap_or(HookValue::Null))
                }),
                &HookValue::Int(i64::MIN),
                99,
            )
            .expect("add_filter");
    }

    fn answer(&self, hook: &str, value: HookValue) {
        self.hooks
            .add_filter(
                &HookName::from(hook),
                Callback::rust(&format!("answer_{hook}"), move |_: &[HookValue]| {
                    Ok(value.clone())
                }),
                &HookValue::Int(10),
                99,
            )
            .expect("add_filter");
    }

    fn prepare(&self, query: PhpValue) -> UserQueryState {
        let mut state = UserQueryState::default();
        let ports = self.ports();
        let steps = RustSteps::new(&ports, HookValue::Null);
        prepare_query(&mut state, &query, &steps, &ports).expect("prepare_query");
        state
    }
}

// ---------------------------------------------------------------------------------------------------------------
// Task 3: the clause builder.

#[test]
fn fill_defaults() {
    let names = [
        "blog_id",
        "role",
        "role__in",
        "role__not_in",
        "capability",
        "capability__in",
        "capability__not_in",
        "meta_key",
        "meta_value",
        "meta_compare",
        "include",
        "exclude",
        "search",
        "search_columns",
        "orderby",
        "order",
        "offset",
        "number",
        "paged",
        "count_total",
        "fields",
        "who",
        "has_published_posts",
        "nicename",
        "nicename__in",
        "nicename__not_in",
        "login",
        "login__in",
        "login__not_in",
        "cache_results",
    ];
    let filled = fill_query_vars(PhpValue::Array(Vec::new()), 3);
    let PhpValue::Array(items) = &filled else {
        panic!("an array")
    };
    assert_eq!(
        items.iter().map(|(key, _)| key.clone()).collect::<Vec<_>>(),
        names.map(k).to_vec()
    );
    assert_eq!(get(&filled, "blog_id"), &PhpValue::Int(3));
    assert_eq!(get(&filled, "orderby"), &s("login"));
    assert_eq!(get(&filled, "paged"), &PhpValue::Int(1));
    assert_eq!(get(&filled, "has_published_posts"), &PhpValue::Null);
    // The caller's values replace the defaults in place; a new key goes last.
    let mine = fill_query_vars(
        arr(vec![("fields", s("ID")), ("date_query", PhpValue::Int(1))]),
        1,
    );
    assert_eq!(get(&mine, "fields"), &s("ID"));
    let PhpValue::Array(items) = &mine else {
        panic!("an array")
    };
    assert_eq!(
        items.last().map(|(key, _)| key.clone()),
        Some(k("date_query"))
    );
    // Through the surface: a string goes through wp_parse_args(), an object gives its properties.
    let rig = Rig::new(false);
    let ports = rig.ports();
    let steps = RustSteps::new(&ports, HookValue::Null);
    let parsed = steps.fill_query_vars(&s("role=editor&number=2")).unwrap();
    assert_eq!(get(&parsed, "role"), &s("editor"));
    assert_eq!(get(&parsed, "number"), &s("2"));
    let object = PhpValue::Object {
        class: "stdClass".into(),
        properties: vec![(k("login"), s("sub"))],
    };
    assert_eq!(
        get(&steps.fill_query_vars(&object).unwrap(), "login"),
        &s("sub")
    );
}

#[test]
fn fields_shapes() {
    let rig = Rig::new(false);
    for (fields, expected) in [
        (s("all"), "SQL_CALC_FOUND_ROWS wp_users.ID"),
        (s("all_with_meta"), "SQL_CALC_FOUND_ROWS wp_users.ID"),
        (s("ID"), "SQL_CALC_FOUND_ROWS wp_users.ID"),
        (s("id"), "SQL_CALC_FOUND_ROWS wp_users.ID"),
        (
            s("display_name"),
            "SQL_CALC_FOUND_ROWS wp_users.display_name",
        ),
        (s("unknown_field"), "SQL_CALC_FOUND_ROWS wp_users.ID"),
        (list(vec![s("ID")]), "SQL_CALC_FOUND_ROWS wp_users.ID"),
        (
            list(vec![s("ID"), s("user_login"), s("display_name")]),
            "SQL_CALC_FOUND_ROWS wp_users.ID,wp_users.user_login,wp_users.display_name",
        ),
        (
            list(vec![s("Display_Name"), s("spam"), s("user_status")]),
            "SQL_CALC_FOUND_ROWS wp_users.display_name,wp_users.user_status",
        ),
        (list(vec![s("nope")]), "SQL_CALC_FOUND_ROWS wp_users.ID"),
    ] {
        let state = rig.prepare(arr(vec![("fields", fields.clone())]));
        assert_eq!(text(&state.query_fields), expected, "fields {fields:?}");
    }
    let state = rig.prepare(arr(vec![
        ("fields", s("ID")),
        ("count_total", PhpValue::Bool(false)),
    ]));
    assert_eq!(text(&state.query_fields), "wp_users.ID");
    // An unknown array leaves `fields` as `array( 'id' )`, keys kept.
    let state = rig.prepare(arr(vec![("fields", list(vec![s("nope")]))]));
    assert_eq!(get(&state.query_vars, "fields"), &list(vec![s("id")]));
    // spam and deleted only on multisite.
    let multi = Rig::new(true);
    let state = multi.prepare(arr(vec![("fields", list(vec![s("spam"), s("ID")]))]));
    assert!(text(&state.query_fields).ends_with("wp_users.spam,wp_users.ID"));
    assert_eq!(text(&state.query_from), "FROM wp_users JOIN_META");
}

#[test]
fn orderby_forms() {
    let rig = Rig::new(false);
    let order = |args: Vec<(&str, PhpValue)>| {
        let state = rig.prepare(arr(args));
        (text(&state.query_orderby), text(&state.query_from))
    };
    assert_eq!(order(vec![]).0, "ORDER BY user_login ASC");
    assert_eq!(
        order(vec![("orderby", s("email,registered"))]).0,
        "ORDER BY user_email ASC, user_registered ASC"
    );
    assert_eq!(
        order(vec![("orderby", s("name")), ("order", s("desc"))]).0,
        "ORDER BY display_name DESC"
    );
    assert_eq!(
        order(vec![("orderby", s("login")), ("order", PhpValue::Int(5))]).0,
        "ORDER BY user_login DESC"
    );
    assert_eq!(
        order(vec![("orderby", s("login")), ("order", s(""))]).0,
        "ORDER BY user_login DESC"
    );
    assert_eq!(
        order(vec![("orderby", s("bogus"))]).0,
        "ORDER BY user_login ASC"
    );
    assert_eq!(order(vec![("orderby", s(""))]).0, "ORDER BY user_login ASC");
    assert_eq!(
        order(vec![(
            "orderby",
            arr(vec![("display_name", s("DESC")), ("login", s("asc"))])
        )])
        .0,
        "ORDER BY display_name DESC, user_login ASC"
    );
    assert_eq!(
        order(vec![
            ("orderby", s("include")),
            ("include", list(vec![PhpValue::Int(3), PhpValue::Int(1)]))
        ])
        .0,
        "ORDER BY FIELD( wp_users.ID, 3,1 ) ASC"
    );
    assert_eq!(
        order(vec![
            ("orderby", s("login__in")),
            ("login__in", list(vec![s("sub"), s("o'brien")]))
        ])
        .0,
        "ORDER BY FIELD( user_login, 'sub','o\\'brien' )"
    );
    assert_eq!(
        order(vec![
            ("orderby", s("meta_value_num")),
            ("meta_key", s("rank"))
        ])
        .0,
        "ORDER BY wp_usermeta.meta_value+0 ASC"
    );
    assert_eq!(
        order(vec![("orderby", s("rank")), ("meta_key", s("rank"))]).0,
        "ORDER BY wp_usermeta.meta_value ASC"
    );
    assert_eq!(
        order(vec![("orderby", s("rank_clause"))]).0,
        "ORDER BY CAST(wp_usermeta.meta_value AS SIGNED) ASC"
    );
    let (by, from) = order(vec![("orderby", s("post_count"))]);
    assert_eq!(by, "ORDER BY post_count ASC");
    assert_eq!(
        from,
        "FROM wp_users LEFT OUTER JOIN (\n\t\t\t\tSELECT post_author, COUNT(*) as post_count\n\t\t\t\tFROM wp_posts\n\t\t\t\tWHERE BY_AUTHOR(\"post\",true,Null,Bool(false))\n\t\t\t\tGROUP BY post_author\n\t\t\t) p ON (wp_users.ID = p.post_author)"
    );
    assert_eq!(parse_order(&s("asc")), "ASC");
    assert_eq!(parse_order(&PhpValue::Int(5)), "DESC");
    assert_eq!(parse_order(&s("")), "DESC");
}

#[test]
fn search_columns() {
    assert_eq!(search_wild(b"*ed*"), (b"ed".to_vec(), Some("both")));
    assert_eq!(search_wild(b"*ed"), (b"ed".to_vec(), Some("leading")));
    assert_eq!(search_wild(b"ed*"), (b"ed".to_vec(), Some("trailing")));
    assert_eq!(search_wild(b"ed"), (b"ed".to_vec(), None));
    assert_eq!(
        default_search_columns(b"a@b", false, false),
        vec!["user_email"]
    );
    assert_eq!(
        default_search_columns(b"12", false, false),
        vec!["user_login", "ID"]
    );
    assert_eq!(
        default_search_columns(b"http://x", false, false),
        vec!["user_url"]
    );
    assert_eq!(
        default_search_columns(b"http://x", true, true),
        vec![
            "user_login",
            "user_url",
            "user_email",
            "user_nicename",
            "display_name"
        ]
    );
    assert_eq!(esc_like(b"50%_off\\"), b"50\\%\\_off\\\\".to_vec());
    let rig = Rig::new(false);
    let state = rig.prepare(arr(vec![("search", s("*50%_off*"))]));
    assert_eq!(
        text(&state.query_where),
        "WHERE 1=1 AND (user_login LIKE '{ph}50\\\\{ph}\\\\_off{ph}' OR user_url LIKE '{ph}50\\\\{ph}\\\\_off{ph}' OR user_email LIKE '{ph}50\\\\{ph}\\\\_off{ph}' OR user_nicename LIKE '{ph}50\\\\{ph}\\\\_off{ph}' OR display_name LIKE '{ph}50\\\\{ph}\\\\_off{ph}')"
    );
    let state = rig.prepare(arr(vec![
        ("search", s("2")),
        ("search_columns", list(vec![s("ID"), s("bogus")])),
    ]));
    assert_eq!(text(&state.query_where), "WHERE 1=1 AND (ID = '2')");
    rig.answer(
        "user_search_columns",
        HookValue::Array(vec![(Key::Int(0), HookValue::Str("display_name".into()))]),
    );
    let state = rig.prepare(arr(vec![("search", s("ed*"))]));
    assert_eq!(
        text(&state.query_where),
        "WHERE 1=1 AND (display_name LIKE 'ed{ph}')"
    );
}

#[test]
fn roles_and_caps() {
    let rig = Rig::new(false);
    rig.prepare(arr(vec![("role", s(" editor , author "))]));
    let calls = rig.clauses.calls.borrow().clone();
    let set = calls
        .iter()
        .find(|c| c.starts_with("set "))
        .expect("roles set the queries");
    assert!(set.contains("\"\\\"editor\\\"\""), "{set}");
    assert!(set.contains("\"\\\"author\\\"\""), "{set}");
    assert!(set.contains("\"relation\""));
    assert!(calls.iter().any(|c| c == "get_sql wp_users"));
    rig.clauses.calls.borrow_mut().clear();
    // A capability adds the roles holding it, OR-ed, and capability__in becomes role__in.
    rig.prepare(arr(vec![
        ("capability", s("moderate_comments")),
        ("capability__in", list(vec![s("manage_options")])),
    ]));
    let calls = rig.clauses.calls.borrow().clone();
    let all = calls.join("\n");
    assert!(all.contains("\"\\\"moderate_comments\\\"\""), "{all}");
    assert!(all.contains("\"\\\"editor\\\"\""), "{all}");
    assert!(all.contains("\"\\\"administrator\\\"\""), "{all}");
    assert!(all.contains("\"\\\"manage_options\\\"\""), "{all}");
    // who => authors raises the deprecation and queries user_level.
    rig.clauses.calls.borrow_mut().clear();
    let state = rig.prepare(arr(vec![("who", s("authors"))]));
    assert_eq!(get(&state.query_vars, "blog_id"), &PhpValue::Int(0));
    assert!(rig.notices.0.borrow().iter().any(|n| {
        n.starts_with("deprecated_argument WP_User_Query 5.9.0 <code>who</code> is deprecated")
    }));
    assert!(
        rig.clauses
            .calls
            .borrow()
            .join("\n")
            .contains("wp_user_level")
    );
    // blog 0 with nothing named and single site: no role query.
    rig.clauses.calls.borrow_mut().clear();
    rig.prepare(arr(vec![
        ("blog_id", PhpValue::Int(0)),
        ("role", s("editor")),
    ]));
    assert!(
        !rig.clauses
            .calls
            .borrow()
            .iter()
            .any(|c| c.starts_with("set "))
    );
}

/// A `UserQuerySteps` recording each call, delegating to `RustSteps`.
struct Recording<'a> {
    inner: RustSteps<'a>,
    seen: RefCell<Vec<String>>,
}

impl UserQuerySteps for Recording<'_> {
    fn owner(&self) -> &HookValue {
        self.inner.owner()
    }
    fn fill_query_vars(&self, args: &PhpValue) -> Result<PhpValue, UserError> {
        self.seen.borrow_mut().push("fill_query_vars".into());
        self.inner.fill_query_vars(args)
    }
    fn parse_order(&self, order: &PhpValue) -> Result<PhpValue, UserError> {
        self.seen
            .borrow_mut()
            .push(format!("parse_order {}", text(order)));
        self.inner.parse_order(order)
    }
    fn parse_orderby(
        &self,
        state: &mut UserQueryState,
        orderby: &PhpValue,
    ) -> Result<PhpValue, UserError> {
        self.seen
            .borrow_mut()
            .push(format!("parse_orderby {}", text(orderby)));
        self.inner.parse_orderby_for(self, state, orderby)
    }
    fn get_search_sql(
        &self,
        search: &PhpValue,
        columns: &PhpValue,
        wild: &PhpValue,
    ) -> Result<PhpValue, UserError> {
        self.seen.borrow_mut().push("get_search_sql".into());
        self.inner.get_search_sql(search, columns, wild)
    }
    fn get(&self, state: &UserQueryState, var: &PhpValue) -> Result<PhpValue, UserError> {
        self.seen.borrow_mut().push(format!("get {}", text(var)));
        self.inner.get(state, var)
    }
    fn generate_cache_key(&self, qv: &PhpValue, sql: &[u8]) -> Result<PhpValue, UserError> {
        self.seen.borrow_mut().push("generate_cache_key".into());
        self.inner.generate_cache_key(qv, sql)
    }
    fn get_cache_last_changed(&self, qv: &PhpValue) -> Result<PhpValue, UserError> {
        self.seen.borrow_mut().push("get_cache_last_changed".into());
        self.inner.get_cache_last_changed(qv)
    }
    fn new_user(&self, id: &HookValue, blog_id: &PhpValue) -> Result<HookValue, UserError> {
        self.seen.borrow_mut().push("new_user".into());
        self.inner.new_user(id, blog_id)
    }
    fn copy_ids(&self, results: &HookValue) -> Result<Option<HookValue>, UserError> {
        self.inner.copy_ids(results)
    }
    fn set_meta_query(
        &self,
        state: &mut UserQueryState,
        meta: &HookValue,
    ) -> Result<(), UserError> {
        self.seen.borrow_mut().push("set_meta_query".into());
        self.inner.set_meta_query(state, meta)
    }
    fn users_pre_query(&self, state: &mut UserQueryState) -> Result<HookValue, UserError> {
        self.inner.users_pre_query(state)
    }
    fn before_hook(&self, state: &UserQueryState) -> Result<(), UserError> {
        self.inner.before_hook(state)
    }
    fn after_hook(&self, state: &mut UserQueryState) -> Result<(), UserError> {
        self.inner.after_hook(state)
    }
    fn set_results(&self, state: &mut UserQueryState, results: HookValue) -> Result<(), UserError> {
        self.inner.set_results(state, results)
    }
    fn pre_get_users(&self, state: &mut UserQueryState) -> Result<(), UserError> {
        self.seen.borrow_mut().push("pre_get_users".into());
        self.inner.pre_get_users(state)
    }
    fn pre_user_query(&self, state: &mut UserQueryState) -> Result<(), UserError> {
        self.seen.borrow_mut().push("pre_user_query".into());
        self.inner.pre_user_query(state)
    }
}

#[test]
fn steps_are_called() {
    let rig = Rig::new(false);
    let ports = rig.ports();
    let steps = Recording {
        inner: RustSteps::new(&ports, HookValue::Null),
        seen: RefCell::new(Vec::new()),
    };
    let mut state = UserQueryState::default();
    let query = arr(vec![
        ("orderby", s("login rank")),
        ("meta_key", s("rank")),
        ("search", s("ed")),
    ]);
    prepare_query(&mut state, &query, &steps, &ports).unwrap();
    assert_eq!(
        steps.seen.borrow().clone(),
        vec![
            "fill_query_vars",
            "pre_get_users",
            "fill_query_vars",
            "set_meta_query",
            "parse_order ASC",
            "parse_orderby login",
            "parse_order ASC",
            "parse_orderby rank",
            "get meta_key",
            "parse_order ASC",
            "get_search_sql",
            "pre_user_query",
        ]
    );
    // sanitize_key's filter runs with the raw key for a named field.
    rig.watch("sanitize_key");
    rig.prepare(arr(vec![("fields", s("display_name"))]));
    assert_eq!(
        rig.log.borrow().clone(),
        vec!["sanitize_key(\"display_name\", \"display_name\")"]
    );
    assert_eq!(
        sanitize_key(&s("Ab-C d_9!"), &rig.hooks).unwrap(),
        b"ab-cd_9".to_vec()
    );
    assert_eq!(parse_id_list(&s("1, 3,abc,3")), vec![1, 3, 0]);
}

// ---------------------------------------------------------------------------------------------------------------
// Task 4: the run, the cache and the counts.

impl Rig {
    fn run(&self, args: PhpValue) -> UserQueryState {
        let mut state = UserQueryState::default();
        let ports = self.ports();
        let steps = RustSteps::new(&ports, HookValue::Null);
        prepare_query(&mut state, &args, &steps, &ports).expect("prepare_query");
        query(&mut state, &steps, &ports).expect("query");
        state
    }

    fn sent(&self) -> Vec<String> {
        std::mem::take(&mut *self.wpdb.sent.borrow_mut())
    }

    fn cached(&self, group: &str) -> Vec<(String, HookValue)> {
        self.cache
            .0
            .borrow()
            .iter()
            .filter(|((g, _), _)| g.contains(&format!("\"{group}\"")))
            .map(|((_, k), v)| (k.clone(), v.clone()))
            .collect()
    }
}

#[test]
fn request_whitespace() {
    let rig = Rig::new(false);
    rig.wpdb
        .answer("SELECT SQL_CALC_FOUND_ROWS", vec![row(&[("ID", "2")])]);
    let state = rig.run(arr(vec![("fields", s("ID")), ("number", PhpValue::Int(2))]));
    assert_eq!(
        text(&state.request),
        "SELECT SQL_CALC_FOUND_ROWS wp_users.ID\n\t\t\t\t FROM wp_users\n\t\t\t\t WHERE 1=1\n\t\t\t\t ORDER BY user_login ASC\n\t\t\t\t LIMIT 0, 2"
    );
    assert!(text(&state.request).starts_with('S'));
    assert_eq!(
        rig.sent(),
        vec![text(&state.request), "SELECT FOUND_ROWS()".to_owned()]
    );
}

#[test]
fn cache_salt_and_shape() {
    let rig = Rig::new(false);
    rig.wpdb.answer(
        "SELECT SQL_CALC_FOUND_ROWS",
        vec![row(&[("ID", "2")]), row(&[("ID", "3")])],
    );
    rig.wpdb
        .answer("FOUND_ROWS", vec![row(&[("FOUND_ROWS()", "2")])]);
    let state = rig.run(arr(vec![("fields", s("ID")), ("search", s("*a%b*"))]));
    assert!(text(&state.query_where).contains("{ph}"));
    // md5 of the request with the escape removed: "…LIKE '%a\\\\%b%'…", as PHP's md5() gives it.
    assert!(
        text(&state.request)
            .replace("{ph}", "%")
            .contains("user_login LIKE '%a\\\\%b%'")
    );
    let key = "get_users:830e54cc7167f0a1a15b29c89e0edb6c".to_owned();
    let entries = rig.cached("user-queries");
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].0, format!("{:?}", HookValue::Str(key)));
    let entry = from_hook_value(&entries[0].1).unwrap();
    assert_eq!(get(&entry, "salt"), &s("0.00000000 1767225600"));
    assert_eq!(
        get(get(&entry, "data"), "user_data"),
        &list(vec![s("2"), s("3")])
    );
    assert_eq!(get(get(&entry, "data"), "total_users"), &PhpValue::Int(2));
    // A hit sends nothing, fires no found_users_query, and answers the stored total.
    rig.sent();
    rig.watch("found_users_query");
    let again = rig.run(arr(vec![("fields", s("ID")), ("search", s("*a%b*"))]));
    assert!(rig.sent().is_empty());
    assert!(rig.log.borrow().is_empty());
    assert_eq!(again.total_users, PhpValue::Int(2));
    assert_eq!(again.results, list(vec![s("2"), s("3")]));
    // has_published_posts salts with the posts value too.
    rig.run(arr(vec![
        ("fields", s("ID")),
        ("has_published_posts", PhpValue::Bool(true)),
    ]));
    let salted = rig
        .cached("user-queries")
        .into_iter()
        .map(|(_, v)| from_hook_value(&v).unwrap())
        .find(|e| text(get(e, "salt")).contains(':'))
        .expect("an entry salted by users and posts");
    assert_eq!(
        text(get(&salted, "salt")),
        "0.00000000 1767225600:0.00000000 1767225600"
    );
    // More than three fields: nothing cached, and cache_results false on the object.
    let before = rig.cached("user-queries").len();
    let seven = list(
        [
            "ID",
            "user_login",
            "user_email",
            "user_url",
            "user_registered",
            "display_name",
            "user_nicename",
        ]
        .map(s)
        .to_vec(),
    );
    let state = rig.run(arr(vec![("fields", seven)]));
    assert_eq!(
        get(&state.query_vars, "cache_results"),
        &PhpValue::Bool(false)
    );
    assert_eq!(rig.cached("user-queries").len(), before);
}

#[test]
fn fields_results() {
    let rig = Rig::new(false);
    rig.wpdb.answer(
        "SELECT SQL_CALC_FOUND_ROWS wp_users.ID,wp_users.user_login",
        vec![row(&[("ID", "2"), ("user_login", "ed")])],
    );
    rig.wpdb.answer(
        "SELECT SQL_CALC_FOUND_ROWS wp_users.ID\n",
        vec![row(&[("ID", "2")]), row(&[("ID", "5")])],
    );
    let state = rig.run(arr(vec![("fields", list(vec![s("ID"), s("user_login")]))]));
    let PhpValue::Array(rows) = &state.results else {
        panic!("rows")
    };
    let PhpValue::Object { class, properties } = &rows[0].1 else {
        panic!("a stdClass row")
    };
    assert_eq!(class, "stdClass");
    assert_eq!(
        properties
            .iter()
            .map(|(k, _)| k.clone())
            .collect::<Vec<_>>(),
        vec![k("ID"), k("user_login"), k("id")]
    );
    let state = rig.run(arr(vec![("fields", s("all_with_meta"))]));
    assert_eq!(
        state.results,
        PhpValue::Array(vec![(PhpKey::Int(2), s("2")), (PhpKey::Int(5), s("5"))])
    );
    assert_eq!(rig.warmer.0.borrow().len(), 1);
    let state = rig.run(arr(vec![("fields", s("all"))]));
    assert_eq!(state.results, list(vec![s("2"), s("5")]));
    let state = rig.run(arr(vec![("fields", s("ID"))]));
    assert_eq!(state.results, list(vec![s("2"), s("5")]));
    // users_pre_query's answer skips the statements.
    rig.sent();
    rig.answer(
        "users_pre_query",
        HookValue::Array(vec![(Key::Int(0), HookValue::Int(555))]),
    );
    let state = rig.run(arr(vec![("fields", s("ID"))]));
    assert_eq!(state.results, list(vec![PhpValue::Int(555)]));
    assert!(rig.sent().is_empty());
}

#[test]
fn query_before_plugins_loaded() {
    let mut rig = Rig::new(false);
    rig.fired = Fired(0);
    rig.run(arr(vec![("fields", s("ID"))]));
    assert_eq!(
        rig.notices.0.borrow().clone(),
        vec![
            "doing_it_wrong WP_User_Query::query User queries should not be run before the <code>plugins_loaded</code> hook. 6.1.1"
        ]
    );
}

#[test]
fn count_strategies() {
    let rig = Rig::new(false);
    rig.wpdb.answer(
        "COUNT(NULLIF",
        vec![row(&[
            ("a", "1"),
            ("b", "2"),
            ("c", "0"),
            ("d", "4"),
            ("e", "1"),
            ("f", "9"),
        ])],
    );
    rig.wpdb.answer(
        "SELECT meta_value",
        vec![
            row(&[("meta_value", "a:1:{s:13:\"administrator\";b:1;}")]),
            row(&[("meta_value", "a:2:{s:6:\"editor\";b:1;s:6:\"author\";b:1;}")]),
            row(&[("meta_value", "a:0:{}")]),
            row(&[("meta_value", "garbage")]),
            row(&[("meta_value", "a:1:{s:9:\"gone_role\";b:1;}")]),
        ],
    );
    let ports = rig.ports();
    let counts = NativeUserCounts::new(&ports);
    let time = counts.count_users(&s("time"), &PhpValue::Null).unwrap();
    assert_eq!(get(&time, "total_users"), &PhpValue::Int(9));
    assert_eq!(
        get(&time, "avail_roles"),
        &arr(vec![
            ("administrator", PhpValue::Int(1)),
            ("editor", PhpValue::Int(2)),
            ("subscriber", PhpValue::Int(4)),
            ("none", PhpValue::Int(1))
        ])
    );
    let sent = rig.sent();
    assert!(
        sent[0].contains("COUNT(NULLIF(`meta_value` LIKE '{ph}\\\"administrator\\\"{ph}', false))"),
        "{}",
        sent[0]
    );
    assert!(sent[0].contains("WHERE meta_key = 'wp_capabilities'"));
    let memory = counts.count_users(&s("memory"), &PhpValue::Null).unwrap();
    assert_eq!(get(&memory, "total_users"), &PhpValue::Int(5));
    assert_eq!(
        get(&memory, "avail_roles"),
        &arr(vec![
            ("none", PhpValue::Int(1)),
            ("administrator", PhpValue::Int(1)),
            ("editor", PhpValue::Int(1)),
            ("author", PhpValue::Int(1)),
            ("gone_role", PhpValue::Int(1))
        ])
    );
    rig.answer("pre_count_users", HookValue::Str("pre".into()));
    assert_eq!(
        counts.count_users(&s("time"), &PhpValue::Null).unwrap(),
        s("pre")
    );
    assert_eq!(
        counts.count_users(&s("memory"), &PhpValue::Null).unwrap(),
        s("pre")
    );
}

#[test]
fn count_edges() {
    let rig = Rig::new(true);
    let ports = rig.ports();
    let counts = NativeUserCounts::new(&ports);
    // A string site id switches, even for the current site, with the caller's value.
    counts.count_users(&s("time"), &s("1")).unwrap();
    assert_eq!(
        rig.sites.switches.borrow().clone(),
        vec!["switch Str([49])", "restore"]
    );
    // No roles left: NOT REGEXP ''.
    struct NoRoles;
    impl UserQueryRoles for NoRoles {
        fn names(&self, _: &PhpValue) -> Result<PhpValue, UserError> {
            Ok(PhpValue::Array(Vec::new()))
        }
        fn roles_for_site(&self, _: u64) -> Result<PhpValue, UserError> {
            Ok(PhpValue::Array(Vec::new()))
        }
    }
    let mut bare = rig.ports();
    bare.roles = &NoRoles;
    rig.sent();
    NativeUserCounts::new(&bare)
        .users_with_no_role(&PhpValue::Null)
        .unwrap();
    assert!(rig.sent()[0].ends_with("AND meta_value NOT REGEXP ''"));
    // A non-numeric network id answers 0 without a statement.
    assert_eq!(counts.get_user_count(&s("abc")).unwrap(), 0);
    assert!(rig.sent().is_empty());
    // count_many_users_posts( array( '3', 0, 3 ) ) asks for IN (3), keyed by 3; cached for an hour in post-queries.
    rig.wpdb.answer(
        "GROUP BY post_author",
        vec![row(&[("post_author", "3"), ("COUNT(*)", "2")])],
    );
    let many = counts
        .count_many_users_posts(
            &list(vec![s("3"), PhpValue::Int(0), PhpValue::Int(3)]),
            &s("post"),
            &PhpValue::Bool(false),
        )
        .unwrap();
    assert_eq!(
        from_hook_value(&many).unwrap(),
        PhpValue::Array(vec![(PhpKey::Int(3), s("2"))])
    );
    let sent = rig.sent();
    assert!(
        sent[0].ends_with("AND post_author IN (3) GROUP BY post_author"),
        "{}",
        sent[0]
    );
    assert_eq!(rig.cached("post-queries").len(), 1);
    assert_eq!(rig.cache.1.borrow().last(), Some(&3600));
    // get_usernumposts receives the sorted, unique post types.
    rig.watch("get_usernumposts");
    counts
        .count_user_posts(
            &PhpValue::Int(3),
            &list(vec![s("page"), s("post"), s("page")]),
            &PhpValue::Bool(false),
        )
        .unwrap();
    assert!(
        rig.log.borrow()[0].contains("{0: \"page\", 1: \"post\"}"),
        "{:?}",
        rig.log.borrow()
    );
}

#[test]
fn count_network_rules() {
    let rig = Rig::new(false);
    let ports = rig.ports();
    let counts = NativeUserCounts::new(&ports);
    assert_eq!(counts.get_user_count(&PhpValue::Null).unwrap(), -1);
    assert!(rig.notices.0.borrow().is_empty());
    counts.get_user_count(&PhpValue::Int(1)).unwrap();
    assert!(rig.notices.0.borrow()[0].starts_with("doing_it_wrong get_user_count Unable to pass <code>$network_id</code> if not using multisite. 6.0.0"));
    rig.wpdb
        .answer("SELECT COUNT(ID) as c", vec![row(&[("c", "12")])]);
    assert!(counts.update_user_counts(&PhpValue::Null).unwrap());
    assert_eq!(
        rig.network.0.borrow().clone(),
        vec![(None, "user_count=Str(\"12\")".to_owned())]
    );
    assert_eq!(rig.sent(), vec!["SELECT COUNT(ID) as c FROM wp_users"]);
    rig.answer("enable_live_network_counts", HookValue::Bool(false));
    assert_eq!(
        counts.maybe_update_user_counts(&PhpValue::Null).unwrap(),
        HookValue::Bool(false)
    );
}

#[test]
fn schedule_once() {
    let rig = Rig::new(false);
    let ports = rig.ports();
    let counts = NativeUserCounts::new(&ports);
    counts.schedule_update_user_counts().unwrap();
    counts.schedule_update_user_counts().unwrap();
    assert_eq!(
        rig.schedule.scheduled.borrow().clone(),
        vec![(
            1_767_225_600,
            "twicedaily".to_owned(),
            "wp_update_user_counts".to_owned()
        )]
    );
    let mut installing = Rig::new(false);
    installing.schedule.installing = true;
    NativeUserCounts::new(&installing.ports())
        .schedule_update_user_counts()
        .unwrap();
    assert!(installing.schedule.scheduled.borrow().is_empty());
    let second = Rig::new(true);
    *second.sites.current.borrow_mut() = 2;
    NativeUserCounts::new(&second.ports())
        .schedule_update_user_counts()
        .unwrap();
    assert!(second.schedule.scheduled.borrow().is_empty());
}

#[test]
fn get_users_answers_results() {
    let rig = Rig::new(false);
    rig.wpdb
        .answer("SELECT wp_users.ID", vec![row(&[("ID", "4")])]);
    let ports = rig.ports();
    let users = NativeUserQueries::new(&ports)
        .get_users(&arr(vec![("fields", s("ID"))]))
        .unwrap();
    assert_eq!(from_hook_value(&users).unwrap(), list(vec![s("4")]));
    // count_total is forced false: no FOUND_ROWS.
    assert_eq!(rig.sent().len(), 1);
}

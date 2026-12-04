//! Replays every `query` step of `compat/users-query` (single site and multisite) through `prepare_query()`, and
//! compares the five clauses and the hooks the clause builder fires with WordPress 7.2-RC2's.
//!
//! The ports answer what the recording shows WordPress's own code answered: the meta query's SQL is the recorded
//! `get_meta_sql` value, the date query's the recorded `get_date_sql` value, `get_posts_by_author_sql()` the clause
//! the recorded join holds, and `$wp_roles` the fixture's roles. A step whose context changes the object from PHP
//! (`pre_get_users`, `pre_user_query`, `users_pre_query`, `meta_sql_where`, `search_columns_vars`) or that runs after
//! a write is skipped: the PHP replay covers it.

use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;

use serde_json::Value as Json;
use speedyspec_data::Statement;
use speedyspec_php_serialize::{PhpKey, PhpValue};
use speedyspec_wp_db_contracts::{Field, QueryOutcome, WpDbError, WpValue, Wpdb};
use speedyspec_wp_hooks::{IgnoreDeprecations, WpHookApi};
use speedyspec_wp_hooks_contracts::{Callback, HookName, HookValue, Key};
use speedyspec_wp_hooks_memory::MemoryHookStore;
use speedyspec_wp_object_cache::{ObjectCachePorts, WpObjectCache};
use speedyspec_wp_options_contracts::{NetworkOptions, OptionsError};
use speedyspec_wp_users::{RustSteps, UserQueryPorts, UserQueryRoles, prepare_query};
use speedyspec_wp_users_contracts::{
    ActionCounts, CountSchedule, Formatting, Microtime, Notices, Sites, SqlText, Translator,
    UserCacheWarmer, UserError, UserQueryClauses, UserQueryPosts, UserQueryState,
};

use super::support::{field, pairs, php, plain};

fn recording(multisite: bool) -> (Json, Json) {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../compat/users-query");
    let name = if multisite {
        "wordpress-7.2-RC2-multisite.json"
    } else {
        "wordpress-7.2-RC2.json"
    };
    let read = |p: PathBuf| -> Json {
        serde_json::from_str(&std::fs::read_to_string(p).unwrap()).unwrap()
    };
    (read(dir.join("scenarios.json")), read(dir.join(name)))
}

fn s(text: &str) -> PhpValue {
    PhpValue::Str(text.as_bytes().to_vec())
}

fn bytes_of(value: &PhpValue) -> Vec<u8> {
    match value {
        PhpValue::Str(b) => b.clone(),
        PhpValue::Int(i) => i.to_string().into_bytes(),
        PhpValue::Float(f) => f.to_string().into_bytes(),
        PhpValue::Bool(true) => b"1".to_vec(),
        _ => Vec::new(),
    }
}

/// wpdb's `prepare()` for `%s` and `%d`: `addslashes()`, quotes, and wpdb's placeholder escape (`{placeholder}`, as
/// the recording writes it) where an argument holds `%`.
struct PrepareOnly;

fn wp_bytes(value: &WpValue) -> Vec<u8> {
    match value {
        WpValue::Str(s) => s.as_bytes().to_vec(),
        WpValue::Bytes(b) => b.clone(),
        WpValue::Int(i) => i.to_string().into_bytes(),
        WpValue::Float(f) => f.to_string().into_bytes(),
        WpValue::Bool(true) => b"1".to_vec(),
        _ => Vec::new(),
    }
}

impl Wpdb for PrepareOnly {
    fn table_name(&self, logical: &str) -> String {
        format!("wp_{logical}")
    }
    fn query_statement(&self, _: Statement) -> Result<QueryOutcome, WpDbError> {
        unimplemented!("the clause builder sends nothing")
    }
    fn query_bytes(&self, _: &[u8]) -> Result<QueryOutcome, WpDbError> {
        unimplemented!("the clause builder sends nothing")
    }
    fn prepare(&self, query: Option<&[u8]>, args: &[WpValue]) -> Option<Vec<u8>> {
        let query = query?;
        let mut out = Vec::new();
        let mut args = args.iter();
        let mut i = 0;
        while i < query.len() {
            if query[i] != b'%' || i + 1 >= query.len() {
                out.push(query[i]);
                i += 1;
                continue;
            }
            match query[i + 1] {
                b's' => {
                    out.push(b'\'');
                    for b in wp_bytes(args.next().unwrap_or(&WpValue::Null)) {
                        match b {
                            b'\'' | b'"' | b'\\' => out.extend([b'\\', b]),
                            b'%' => out.extend(b"{placeholder}"),
                            other => out.push(other),
                        }
                    }
                    out.push(b'\'');
                }
                b'd' => {
                    let v = args.next().unwrap_or(&WpValue::Null);
                    let n = match v {
                        WpValue::Int(n) => *n,
                        other => String::from_utf8_lossy(&wp_bytes(other))
                            .trim()
                            .parse()
                            .unwrap_or(0),
                    };
                    out.extend(n.to_string().into_bytes());
                }
                other => out.extend([b'%', other]),
            }
            i += 2;
        }
        Some(out)
    }
    fn process_fields(
        &self,
        _: &str,
        _: &[(String, WpValue)],
        _: Option<&[String]>,
    ) -> Result<Vec<Field>, WpDbError> {
        unimplemented!()
    }
    fn insert(
        &self,
        _: &str,
        _: &[(String, WpValue)],
        _: Option<&[String]>,
    ) -> Result<u64, WpDbError> {
        unimplemented!()
    }
    fn update(
        &self,
        _: &str,
        _: &[(String, WpValue)],
        _: &[(String, WpValue)],
        _: Option<&[String]>,
        _: Option<&[String]>,
    ) -> Result<u64, WpDbError> {
        unimplemented!()
    }
    fn delete(
        &self,
        _: &str,
        _: &[(String, WpValue)],
        _: Option<&[String]>,
    ) -> Result<u64, WpDbError> {
        unimplemented!()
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

/// What the recording says WordPress's own code answered for one step.
struct Recorded {
    meta_sql: Option<PhpValue>,
    or_relation: bool,
    date_sql: PhpValue,
    by_author: Vec<u8>,
    clauses: PhpValue,
    queries: RefCell<PhpValue>,
}

impl UserQueryClauses for Recorded {
    fn new_meta_query(&self) -> Result<HookValue, UserError> {
        Ok(HookValue::Str("WP_Meta_Query".into()))
    }
    fn meta_parse_query_vars(&self, _: &HookValue, _: &PhpValue) -> Result<(), UserError> {
        // The recorded SQL decides whether the queries end up empty.
        *self.queries.borrow_mut() = match &self.meta_sql {
            Some(_) => PhpValue::Array(vec![(PhpKey::Int(0), PhpValue::Bool(true))]),
            None => PhpValue::Array(Vec::new()),
        };
        Ok(())
    }
    fn meta_queries(&self, _: &HookValue) -> Result<PhpValue, UserError> {
        Ok(self.queries.borrow().clone())
    }
    fn set_meta_queries(&self, _: &HookValue, _: &PhpValue) -> Result<(), UserError> {
        Ok(())
    }
    fn meta_get_sql(&self, _: &HookValue, _: &[u8], _: &HookValue) -> Result<PhpValue, UserError> {
        Ok(self.meta_sql.clone().unwrap_or(PhpValue::Bool(false)))
    }
    fn meta_has_or_relation(&self, _: &HookValue) -> Result<bool, UserError> {
        Ok(self.or_relation)
    }
    fn meta_clauses(&self, _: &HookValue) -> Result<PhpValue, UserError> {
        Ok(self.clauses.clone())
    }
    fn date_query_sql(&self, _: &PhpValue) -> Result<PhpValue, UserError> {
        Ok(self.date_sql.clone())
    }
}

impl UserQueryPosts for Recorded {
    fn posts_by_author_sql(
        &self,
        _: &PhpValue,
        _: bool,
        _: &PhpValue,
        _: &PhpValue,
    ) -> Result<Vec<u8>, UserError> {
        Ok(self.by_author.clone())
    }
    fn public_post_types(&self) -> Result<PhpValue, UserError> {
        Ok(PhpValue::Array(
            ["post", "page", "attachment"]
                .iter()
                .map(|t| (PhpKey::Str(t.as_bytes().to_vec()), s(t)))
                .collect(),
        ))
    }
}

struct Site(bool);
impl Sites for Site {
    fn is_multisite(&self) -> Result<bool, UserError> {
        Ok(self.0)
    }
    fn current_blog_id(&self) -> Result<u64, UserError> {
        Ok(1)
    }
    fn blog_prefix(&self, site: u64) -> Result<Vec<u8>, UserError> {
        Ok(if site <= 1 {
            b"wp_".to_vec()
        } else {
            format!("wp_{site}_").into_bytes()
        })
    }
    fn blog_option(&self, _: u64, _: &[u8], d: &PhpValue) -> Result<PhpValue, UserError> {
        Ok(d.clone())
    }
    fn update_blog_option(&self, _: u64, _: &[u8], _: &PhpValue) -> Result<bool, UserError> {
        Ok(false)
    }
}

/// The notices, as the recording logs them.
#[derive(Default)]
struct Logged(Rc<RefCell<Vec<Json>>>);
impl Notices for Logged {
    fn doing_it_wrong(&self, f: &str, m: &str, v: &str) -> Result<(), UserError> {
        self.0
            .borrow_mut()
            .push(serde_json::json!({"notice": [f, m, v]}));
        Ok(())
    }
    fn deprecated_function(&self, _: &str, _: &str, _: &str) -> Result<(), UserError> {
        Ok(())
    }
    fn deprecated_hook(&self, _: &str, _: &str, _: &str) -> Result<(), UserError> {
        Ok(())
    }
    fn deprecated_argument(&self, f: &str, v: &str, m: &str) -> Result<(), UserError> {
        self.0
            .borrow_mut()
            .push(serde_json::json!({"deprecated_argument": [f, m, v]}));
        Ok(())
    }
}

struct Same;
impl Translator for Same {
    fn translate(&self, text: &str, _: Option<&str>) -> Result<String, UserError> {
        Ok(text.to_owned())
    }
}

/// `wp_parse_args()` of a query string (`a=b&c=d`).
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
    fn sanitize_user(&self, n: &PhpValue, _: bool) -> Result<PhpValue, UserError> {
        Ok(n.clone())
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
        Ok(match args {
            PhpValue::Str(b) => PhpValue::Array(
                String::from_utf8_lossy(b)
                    .split('&')
                    .filter(|p| !p.is_empty())
                    .map(|p| {
                        let (n, v) = p.split_once('=').unwrap_or((p, ""));
                        (PhpKey::Str(n.as_bytes().to_vec()), s(v))
                    })
                    .collect(),
            ),
            PhpValue::Array(_) => args.clone(),
            _ => PhpValue::Array(Vec::new()),
        })
    }
}

/// `esc_sql()` without a connection: `addslashes()`.
struct Slashes;
impl SqlText for Slashes {
    fn placeholder_escape(&self) -> Vec<u8> {
        b"{placeholder}".to_vec()
    }
    fn remove_placeholder_escape(&self, t: &[u8]) -> Result<Vec<u8>, UserError> {
        Ok(t.to_vec())
    }
    fn esc_sql(&self, data: &PhpValue) -> Result<PhpValue, UserError> {
        let mut out = Vec::new();
        for b in bytes_of(data) {
            if matches!(b, b'\'' | b'"' | b'\\') {
                out.push(b'\\');
            }
            out.push(b);
        }
        Ok(PhpValue::Str(out))
    }
}

struct Unused;
impl ActionCounts for Unused {
    fn did_action(&self, _: &str) -> Result<i64, UserError> {
        Ok(1)
    }
}
impl CountSchedule for Unused {
    fn next_scheduled(&self, _: &str) -> Result<HookValue, UserError> {
        Ok(HookValue::Bool(false))
    }
    fn schedule_event(&self, _: i64, _: &str, _: &str) -> Result<HookValue, UserError> {
        Ok(HookValue::Bool(false))
    }
    fn installing(&self) -> Result<bool, UserError> {
        Ok(false)
    }
    fn time(&self) -> i64 {
        0
    }
}
impl UserCacheWarmer for Unused {
    fn cache_users(&self, _: &HookValue) -> Result<(), UserError> {
        Ok(())
    }
}
impl Microtime for Unused {
    fn microtime(&self) -> Result<Vec<u8>, UserError> {
        Ok(b"0.00000000 1767225600".to_vec())
    }
}
impl NetworkOptions for Unused {
    fn get_network_option(
        &self,
        _: Option<u64>,
        _: &str,
        d: Option<HookValue>,
    ) -> Result<HookValue, OptionsError> {
        Ok(d.unwrap_or(HookValue::Bool(false)))
    }
    fn add_network_option(
        &self,
        _: Option<u64>,
        _: &str,
        _: HookValue,
    ) -> Result<bool, OptionsError> {
        Ok(false)
    }
    fn update_network_option(
        &self,
        _: Option<u64>,
        _: &str,
        _: HookValue,
    ) -> Result<bool, OptionsError> {
        Ok(false)
    }
    fn delete_network_option(&self, _: Option<u64>, _: &str) -> Result<bool, OptionsError> {
        Ok(false)
    }
}

/// The fixture's roles as `populate_roles()` makes them, with the capabilities the scenarios ask for; site 2's as
/// the fixture writes them; none once a scenario removed them.
struct FixtureRoles {
    removed: bool,
}

fn role(caps: &[&str]) -> PhpValue {
    PhpValue::Array(vec![(
        PhpKey::Str(b"capabilities".to_vec()),
        PhpValue::Array(
            caps.iter()
                .map(|c| (PhpKey::Str(c.as_bytes().to_vec()), PhpValue::Bool(true)))
                .collect(),
        ),
    )])
}

impl UserQueryRoles for FixtureRoles {
    fn names(&self, _: &PhpValue) -> Result<PhpValue, UserError> {
        unimplemented!("only the counts read the names")
    }
    fn roles_for_site(&self, blog_id: u64) -> Result<PhpValue, UserError> {
        if self.removed {
            return Ok(PhpValue::Array(Vec::new()));
        }
        let named = |pairs: Vec<(&str, PhpValue)>| {
            PhpValue::Array(
                pairs
                    .into_iter()
                    .map(|(n, v)| (PhpKey::Str(n.as_bytes().to_vec()), v))
                    .collect(),
            )
        };
        Ok(if blog_id == 2 {
            named(vec![
                ("subscriber", role(&["read"])),
                ("author", role(&["read", "edit_posts", "publish_posts"])),
                ("editor", role(&["read", "edit_posts", "edit_others_posts"])),
            ])
        } else {
            named(vec![
                (
                    "administrator",
                    role(&[
                        "manage_options",
                        "moderate_comments",
                        "edit_posts",
                        "publish_posts",
                        "read",
                    ]),
                ),
                (
                    "editor",
                    role(&["moderate_comments", "edit_posts", "publish_posts", "read"]),
                ),
                ("author", role(&["edit_posts", "publish_posts", "read"])),
                ("contributor", role(&["edit_posts", "read"])),
                ("subscriber", role(&["read"])),
            ])
        })
    }
}

/// The hooks the clause builder fires, as the recording logs them.
const HOOKS: [&str; 4] = [
    "pre_get_users",
    "user_search_columns",
    "pre_user_query",
    "sanitize_key",
];

fn watched(entry: &Json) -> Option<String> {
    if let Some(hook) = field(entry, "hook").as_str() {
        if !HOOKS.contains(&hook) {
            return None;
        }
        let args = pairs(field(entry, "args"));
        // WP_Meta_Query's and WP_User's own sanitize_key( 'user_id' ) run in code the fakes stand in for.
        if hook == "sanitize_key" && args[1].1 == "user_id" {
            return None;
        }
        return Some(match hook {
            "sanitize_key" => format!("{hook} {} {}", args[0].1, args[1].1),
            "user_search_columns" => format!("{hook} {} {}", args[0].1, args[1].1),
            _ => hook.to_owned(),
        });
    }
    let notice = field(entry, "notice");
    if !notice.is_null() {
        let args: Vec<Json> = pairs(notice).into_iter().map(|(_, v)| v).collect();
        // query()'s own notice comes after the clauses.
        if args[0] == "WP_User_Query::query" {
            return None;
        }
        return Some(format!("notice {}", Json::Array(args)));
    }
    let deprecated = field(entry, "deprecated_argument");
    if !deprecated.is_null() {
        let args: Vec<Json> = pairs(deprecated).into_iter().map(|(_, v)| v).collect();
        return Some(format!("deprecated_argument {}", Json::Array(args)));
    }
    None
}

fn hook_text(value: &HookValue) -> Json {
    plain(&speedyspec_php_serialize::from_hook_value(value).expect("a PHP value"))
}

/// The step's fixture labels resolved to the recorded ids.
fn resolve(value: &Json, ids: &[(String, i64)]) -> Json {
    match value {
        Json::String(text) => ids
            .iter()
            .find(|(label, _)| label == text)
            .map_or(value.clone(), |(_, id)| Json::from(*id)),
        Json::Array(items) => Json::Array(items.iter().map(|v| resolve(v, ids)).collect()),
        Json::Object(map) => Json::Object(
            map.iter()
                .map(|(k, v)| (k.clone(), resolve(v, ids)))
                .collect(),
        ),
        other => other.clone(),
    }
}

/// The ids the recording shows for the fixture's users: user N was inserted N-th.
fn fixture_ids() -> Vec<(String, i64)> {
    [
        "admin", "ed", "au", "co", "sub", "two", "norole", "empty", "gone", "direct", "odd", "sub2",
    ]
    .iter()
    .enumerate()
    .map(|(i, login)| (format!("user:{login}"), i as i64 + 1))
    .collect()
}

fn prepare_replay(multisite: bool) -> (usize, Vec<String>) {
    let (catalogue, recording) = recording(multisite);
    let ids = fixture_ids();
    let mut failures = Vec::new();
    let mut compared = 0;
    for scenario in catalogue["scenarios"].as_array().unwrap() {
        if scenario.get("multisite").is_some_and(|m| m == true) != multisite {
            continue;
        }
        let name = scenario["name"].as_str().unwrap();
        let mut written = false;
        for (i, step) in scenario["steps"].as_array().unwrap().iter().enumerate() {
            let args = step["args"].as_array().unwrap();
            let op = args[0].as_str().unwrap();
            if op == "write" && args[1][0] != "remove_roles" {
                written = true;
            }
            let context = args.get(2).cloned().unwrap_or(Json::Null);
            let changes_object = [
                "pre_get_users",
                "pre_get_users_fields",
                "pre_user_query",
                "users_pre_query",
                "meta_sql_where",
                "search_columns_vars",
            ]
            .iter()
            .any(|c| context.get(*c).is_some());
            if op != "query" || written || changes_object {
                continue;
            }
            let recorded = &recording["results"][name][i]["returned"];
            let props = field(recorded, "props");
            if props.is_null() || field(props, "query_fields").is_null() {
                continue;
            }
            let log: Vec<Json> = pairs(field(recorded, "log"))
                .into_iter()
                .map(|(_, v)| v)
                .collect();
            let hook_arg = |hook: &str| {
                log.iter()
                    .find(|e| field(e, "hook") == hook)
                    .map(|e| pairs(field(e, "args"))[0].1.clone())
            };
            let orderby = php(&field(props, "query_orderby").clone());
            let mut clauses = Vec::new();
            let order_text = String::from_utf8_lossy(&bytes_of(&orderby)).into_owned();
            if let Some(meta_query) = args[1][0].get("meta_query").and_then(|m| m.as_object()) {
                let casts: Vec<(String, String)> = order_text
                    .match_indices("CAST(")
                    .map(|(at, _)| {
                        let rest = &order_text[at + 5..];
                        let alias = rest.split(".meta_value AS ").next().unwrap().to_owned();
                        let cast = rest
                            .split(".meta_value AS ")
                            .nth(1)
                            .unwrap()
                            .split(')')
                            .next()
                            .unwrap()
                            .to_owned();
                        (alias, cast)
                    })
                    .collect();
                for ((clause, _), (alias, cast)) in meta_query
                    .iter()
                    .filter(|(k, _)| k.ends_with("_clause"))
                    .zip(casts)
                {
                    clauses.push((
                        PhpKey::Str(clause.as_bytes().to_vec()),
                        PhpValue::Array(vec![
                            (PhpKey::Str(b"alias".to_vec()), s(&alias)),
                            (PhpKey::Str(b"cast".to_vec()), s(&cast)),
                        ]),
                    ));
                }
            }
            let from =
                String::from_utf8_lossy(&bytes_of(&php(field(props, "query_from")))).into_owned();
            let by_author = from
                .split("FROM wp_posts\n\t\t\t\t")
                .nth(1)
                .and_then(|rest| rest.split("\n\t\t\t\tGROUP BY").next())
                .unwrap_or("")
                .as_bytes()
                .to_vec();
            let ports_data = Recorded {
                meta_sql: hook_arg("get_meta_sql").map(|v| php(&v)),
                or_relation: String::from_utf8_lossy(&bytes_of(&php(field(props, "query_fields"))))
                    .contains("DISTINCT "),
                date_sql: hook_arg("get_date_sql").map_or(s(""), |v| php(&v)),
                by_author,
                clauses: PhpValue::Array(clauses),
                queries: RefCell::new(PhpValue::Array(Vec::new())),
            };
            let hooks =
                WpHookApi::new(Rc::new(MemoryHookStore::new()), Rc::new(IgnoreDeprecations));
            let cache = WpObjectCache::new(ObjectCachePorts::rust(), None);
            let seen: Rc<RefCell<Vec<Json>>> = Rc::new(RefCell::new(Vec::new()));
            for hook in HOOKS {
                let seen = Rc::clone(&seen);
                hooks
                    .add_filter(
                        &HookName::from(hook),
                        Callback::rust(&format!("seen_{hook}"), move |a: &[HookValue]| {
                            let mut entry = serde_json::json!({"hook": hook});
                            if hook == "sanitize_key" || hook == "user_search_columns" {
                                entry["a"] = hook_text(&a[0]);
                                entry["b"] = hook_text(&a[1]);
                            }
                            seen.borrow_mut().push(entry);
                            Ok(a.first().cloned().unwrap_or(HookValue::Null))
                        }),
                        &HookValue::Int(i64::MIN),
                        99,
                    )
                    .unwrap();
            }
            if context.get("user_search_columns").is_some() {
                hooks
                    .add_filter(
                        &HookName::from("user_search_columns"),
                        Callback::rust("display_name", |_: &[HookValue]| {
                            Ok(HookValue::Array(vec![(
                                Key::Int(0),
                                HookValue::Str("display_name".into()),
                            )]))
                        }),
                        &HookValue::Int(10),
                        3,
                    )
                    .unwrap();
            }
            let notices = Logged(Rc::clone(&seen));
            let roles = FixtureRoles {
                removed: name == "no_roles_left",
            };
            let site = Site(multisite);
            let ports = UserQueryPorts {
                hooks: &hooks,
                wpdb: &PrepareOnly,
                cache: &cache,
                network: &Unused,
                sites: &site,
                notices: &notices,
                translator: &Same,
                formatting: &Parse,
                clauses: &ports_data,
                posts: &ports_data,
                sql: &Slashes,
                actions: &Unused,
                schedule: &Unused,
                warmer: &Unused,
                clock: &Unused,
                roles: &roles,
            };
            let steps = RustSteps::new(&ports, HookValue::Null);
            let mut state = UserQueryState::default();
            let query = php(&resolve(&args[1][0], &ids));
            compared += 1;
            if let Err(e) = prepare_query(&mut state, &query, &steps, &ports) {
                failures.push(format!("{name} step {i}: {e}"));
                continue;
            }
            for (prop, got) in [
                ("query_fields", &state.query_fields),
                ("query_from", &state.query_from),
                ("query_where", &state.query_where),
                ("query_orderby", &state.query_orderby),
                ("query_limit", &state.query_limit),
            ] {
                let want = field(props, prop);
                let got = plain(got);
                if &got != want {
                    failures.push(format!(
                        "{name} step {i} {prop}\n  want: {want}\n  got:  {got}"
                    ));
                }
            }
            let want_log: Vec<String> = log.iter().filter_map(watched).collect();
            let got_log: Vec<String> = seen
                .borrow()
                .iter()
                .map(|e| match e["hook"].as_str() {
                    Some(hook @ ("sanitize_key" | "user_search_columns")) => {
                        format!("{hook} {} {}", e["a"], e["b"])
                    }
                    Some(hook) => hook.to_owned(),
                    None => {
                        let (kind, args) = e.as_object().unwrap().iter().next().unwrap();
                        format!("{kind} {args}")
                    }
                })
                .collect();
            if want_log != got_log {
                failures.push(format!(
                    "{name} step {i} log\n  want: {want_log:?}\n  got:  {got_log:?}"
                ));
            }
        }
    }
    (compared, failures)
}

#[test]
fn prepare_replay_single_site() {
    let (compared, failures) = prepare_replay(false);
    println!("{compared} query steps compared (single site)");
    assert!(compared > 100, "only {compared} steps compared");
    assert!(
        failures.is_empty(),
        "{} differ:\n{}",
        failures.len(),
        failures.join("\n")
    );
}

#[test]
fn prepare_replay_multisite() {
    let (compared, failures) = prepare_replay(true);
    println!("{compared} query steps compared (multisite)");
    assert!(compared > 100, "only {compared} steps compared");
    assert!(
        failures.is_empty(),
        "{} differ:\n{}",
        failures.len(),
        failures.join("\n")
    );
}

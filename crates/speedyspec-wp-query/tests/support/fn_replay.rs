//! The compat/query-functions replay: every `compat_fn` step of a function a group ports, run in Rust on a
//! [`FnWorld`] and compared with what RC2 reported after it (Template Method: the walk is here; each test asserts its
//! own group).
//!
//! Per scenario one world, its clock moved to each step's. The world follows the scenario as WordPress's would:
//! `compat_permalinks` sets the structure, `compat_change` inserts and updates the posts and moves the `posts`
//! `last_changed` as `wp_cache_set_posts_last_changed()` does, and a request (`go_to`, or a step's `request`
//! set-up) flushes the object cache as `go_to()` does unless it says not to.
//!
//! Each replayed call starts from `$wp_query` as the step reports it (`compat_run_state()`'s diff from a fresh query,
//! `=previous` resolved to the previous step's report): the functions that read the query leave it as it was, so the
//! state after the call is the state before it. The call runs with the step's filters through their Rust twins, its
//! recorders on the hooks it names, and the step's statements as the wpdb's answers. After it the replay compares
//! the answer (or what it threw), the redirect setup.php captured, the hooks the recorders saw, the notices, the
//! function's own statements in order (the ports' — `get_post()`'s row reads — are counted, not run), and the
//! `post-queries` entries with their salt read symbolically.

use std::cell::RefCell;
use std::rc::Rc;

use speedyspec_php_serialize::{PhpKey, PhpValue, from_hook_value, to_hook_value};
use speedyspec_wp_hooks_contracts::{Callback, CallbackId, HookError, HookName, HookValue};
use speedyspec_wp_query::QueryThis;
use speedyspec_wp_query_contracts::{QueryError, QueryState};

use super::Scenario;
use super::fn_site::{FnWorld, port_statement};
use super::loop_replay::{RUN_NAMES, base_plain, json_php, materialize, unset};
use super::parse::{Baselines, arg, entries, field, record, set_prop, slots};
use super::run::{expanded, run_baselines, run_scenarios, statements};
use super::{assoc, s, scenarios};

/// The group a function is replayed under, as the tests split them.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum FnGroup {
    /// `wp_old_slug_redirect()`, `_find_post_by_old_slug()` and `_find_post_by_old_date()` (Task 4).
    OldSlug,
    /// The 13 random-content functions (Task 5): their direct calls, the `do_action` steps that run the flush
    /// function, and the random-content part of each request `WP::handle_random()` hooked them onto.
    Random,
    /// post.php's `get_posts()`, `get_children()`, `get_pages()` and `wp_get_recent_posts()` (Task 6), each query run
    /// through the native `WP_Query` behind posts-contracts' `PostQuery`.
    Family,
}

/// One recorded call, replayed or not.
pub struct FnCheck {
    /// `<scenario> step <i> <function>`.
    pub context: String,
    pub group: FnGroup,
    /// `Err(reason)` where the call is not replayed; else what differs from the recording (nothing when it matches).
    pub outcome: Result<Vec<String>, &'static str>,
    /// The recorded statements that were the ports'.
    pub statements: usize,
}

/// The group of a function, where one ports it.
fn group_of(name: &str) -> Option<FnGroup> {
    match name {
        "wp_old_slug_redirect" | "_find_post_by_old_slug" | "_find_post_by_old_date" => {
            Some(FnGroup::OldSlug)
        }
        "wp_is_random_content_redirect_enabled"
        | "wp_is_random_content_query"
        | "wp_get_random_content_post_types"
        | "wp_random_content_pre_get_posts"
        | "wp_get_random_content_sample_ids"
        | "_wp_random_content_sample_clause"
        | "wp_random_content_posts_where"
        | "wp_random_content_posts_orderby"
        | "wp_random_content_post_limits"
        | "wp_random_content_posts_fields"
        | "wp_random_content_posts_pre_query"
        | "wp_random_content_redirect"
        | "wp_random_content_flush_rewrite_rules_for_post" => Some(FnGroup::Random),
        "get_posts" | "get_children" | "get_pages" | "wp_get_recent_posts" => Some(FnGroup::Family),
        _ => None,
    }
}

/// The scenarios of compat/query-functions, in `scenarios.json` order.
pub fn fn_scenarios() -> Vec<Scenario> {
    scenarios("query-functions", false)
}

/// What a call answered: its value, or what it threw.
type Answer = Result<PhpValue, QueryError>;

/// A helper's Rust twin: the hook arguments in, the filtered value out.
type Twin = dyn Fn(&[HookValue]) -> Result<HookValue, HookError>;

/// One scenario's world and what the walk remembers between its steps.
struct Replayer<'a> {
    world: FnWorld,
    baselines: &'a Baselines,
    /// `$wp_query` as the last `compat_fn` step reported it, `=previous` resolved.
    last_wp_query: Option<PhpValue>,
    /// What the recorders saw in the running step.
    seen: Rc<RefCell<Vec<PhpValue>>>,
    /// The filters a `compat_change` kept for the rest of the scenario: hook and callback.
    kept_filters: Vec<(String, String)>,
    /// The key of the main query's pool as the last step left it (`compat_age_pool` and `compat_lock_pool` change
    /// it).
    last_pool_key: Option<String>,
}

/// `$GLOBALS['wp_query']` as a step's report holds it.
enum Held {
    /// Unset, or null: `isset( $wp_query )` is false.
    Unset,
    /// A query, with its state diff.
    Query(PhpValue),
    /// Something that is not a query.
    Other,
}

impl<'a> Replayer<'a> {
    fn new(baselines: &'a Baselines) -> Self {
        Replayer {
            world: FnWorld::new(),
            baselines,
            last_wp_query: None,
            seen: Rc::default(),
            kept_filters: Vec::new(),
            last_pool_key: None,
        }
    }

    /// The step's `$wp_query`, `=previous` resolved, remembered as the last.
    fn wp_query(&mut self, report: &PhpValue) -> Option<PhpValue> {
        let reported = field(report, "wp_query")?.clone();
        if reported == s("=previous") {
            return self.last_wp_query.clone();
        }
        self.last_wp_query = Some(reported.clone());
        Some(reported)
    }

    /// What `$wp_query` held.
    fn held(reported: &PhpValue) -> Held {
        if *reported == s("{unset}") {
            return Held::Unset;
        }
        if let Some(value) = field(reported, "value") {
            return match value {
                PhpValue::Null => Held::Unset,
                _ => Held::Other,
            };
        }
        match field(reported, "state") {
            Some(state) => Held::Query(state.clone()),
            None => Held::Other,
        }
    }

    /// The `WP_Tax_Query` a taxonomy archive holds, which the recording does not carry: its `queried_terms` rebuilt
    /// from the query vars of the taxonomies a scenario registered (`parse_tax_query()`'s slug clause for each).
    fn tax_query(&self, state: &QueryState) -> Option<PhpValue> {
        let mut queried = Vec::new();
        for (taxonomy, _) in self.world.terms.registered.borrow().iter() {
            if let PhpValue::Str(term) = query_var(state, taxonomy) {
                queried.push((
                    super::php_key(taxonomy),
                    assoc(vec![
                        ("terms", super::list(vec![PhpValue::Str(term)])),
                        ("field", s("slug")),
                    ]),
                ));
            }
        }
        (!queried.is_empty()).then(|| PhpValue::Object {
            class: "WP_Tax_Query".into(),
            properties: vec![(super::php_key("queried_terms"), PhpValue::Array(queried))],
        })
    }

    /// A query's state rebuilt from its diff: the run's properties, the flags and `query_vars`.
    fn state(&self, diff: &PhpValue) -> QueryState {
        let mut state = QueryState::default();
        let props = self.baselines.state(&expanded(diff));
        for (name, _) in slots(&QueryState::default()) {
            if !(RUN_NAMES.contains(&name) || name.starts_with("is_") || name == "query_vars") {
                continue;
            }
            match props.iter().find(|(n, _)| n == name) {
                Some((_, value)) => {
                    let listed = matches!(name, "posts" | "comments");
                    set_prop(
                        &mut state,
                        name,
                        materialize(&self.world.posts, value, listed),
                    );
                }
                None => unset(&mut state, name),
            }
        }
        if state.flags.is_tax == Some(PhpValue::Bool(true)) {
            state.tax_query = self.tax_query(&state);
        }
        state
    }

    /// The step's filters through their Rust twins, kept to be removed after it; `Err` names one only PHP can run.
    fn filters(
        &self,
        filters: &[serde_json::Value],
    ) -> Result<Vec<(String, String, i64)>, &'static str> {
        let mut added = Vec::new();
        for filter in filters {
            let hook = filter[0].as_str().unwrap().to_owned();
            let callback = filter[1].as_str().unwrap().to_owned();
            let twin: Box<Twin> = match callback.as_str() {
                "compat_filter_old_slug_url_capture" => {
                    let capture = self.world.capture.clone();
                    Box::new(move |args: &[HookValue]| {
                        let url = from_hook_value(&args[0]).unwrap();
                        *capture.borrow_mut() = Some(assoc(vec![("old_slug_url", url)]));
                        Ok(HookValue::Bool(false))
                    })
                }
                "compat_filter_zero" => Box::new(|_| Ok(HookValue::Int(0))),
                "compat_filter_empty" => Box::new(|_| Ok(HookValue::Str(String::new()))),
                "compat_filter_false" | "__return_false" => {
                    Box::new(|_| Ok(HookValue::Bool(false)))
                }
                "__return_true" => Box::new(|_| Ok(HookValue::Bool(true))),
                "compat_filter_post_seven" => Box::new(|_| Ok(HookValue::Int(7))),
                "compat_filter_one" => Box::new(|_| Ok(HookValue::Int(1))),
                "compat_fn_yes" => Box::new(|_| Ok(HookValue::Str("yes".into()))),
                _ => return Err("a filter with no Rust twin"),
            };
            let priority = filter.get(2).and_then(|p| p.as_i64()).unwrap_or(10);
            self.world
                .hooks
                .add_filter(
                    &HookName::from(hook.as_str()),
                    Callback::rust(&callback, twin),
                    &HookValue::Int(priority),
                    4,
                )
                .unwrap();
            added.push((hook, callback, priority));
        }
        Ok(added)
    }

    /// The recorders on `hooks`, at `PHP_INT_MIN` (`compat_base_hook()`): each call's hook and arguments.
    fn record(&self, hooks: &[String]) -> Vec<(String, String, i64)> {
        let mut added = Vec::new();
        for hook in hooks {
            let (seen, name) = (self.seen.clone(), hook.clone());
            self.world
                .hooks
                .add_filter(
                    &HookName::from(hook.as_str()),
                    Callback::rust("compat_base_hook", move |args: &[HookValue]| {
                        let kept: Vec<PhpValue> = args
                            .iter()
                            .map(|a| base_plain(&from_hook_value(a).unwrap()))
                            .collect();
                        seen.borrow_mut()
                            .push(assoc(vec![("hook", s(&name)), ("args", super::list(kept))]));
                        Ok(args.first().cloned().unwrap_or(HookValue::Null))
                    }),
                    &HookValue::Int(i64::MIN),
                    4,
                )
                .unwrap();
            added.push((hook.clone(), "compat_base_hook".to_owned(), i64::MIN));
        }
        added
    }

    /// Removes what [`filters`](Self::filters) and [`record`](Self::record) added.
    fn remove(&self, added: &[(String, String, i64)]) {
        for (hook, callback, priority) in added {
            self.world
                .hooks
                .remove_filter(
                    &HookName::from(hook.as_str()),
                    CallbackId(Some(callback.clone())),
                    &HookValue::Int(*priority),
                )
                .unwrap();
        }
    }

    /// `wp_cache_set_posts_last_changed()`: the `posts` group's `last_changed` set to the clock's `microtime()`.
    fn posts_changed(&self) {
        speedyspec_wp_query::php_builtins::query_cache(&self.world.runner)
            .set_last_changed("posts")
            .unwrap();
    }

    /// A `compat_change` step, as the world follows it.
    fn change(&mut self, args: &serde_json::Value) {
        match args[0].as_str().unwrap() {
            "insert_posts" => {
                for fields in args[1][0].as_array().unwrap() {
                    let PhpValue::Array(fields) = json_php(fields) else {
                        unreachable!()
                    };
                    self.world.posts.insert(&fields);
                    self.posts_changed();
                }
            }
            "update_post" => {
                let id = args[1][0].as_i64().unwrap();
                let PhpValue::Array(fields) = json_php(&args[1][1]) else {
                    unreachable!()
                };
                self.world.posts.update(id, &fields);
                self.posts_changed();
            }
            "mutate" if args[1][0] == "posts_last_changed" => self.posts_changed(),
            "mutate"
                if matches!(
                    args[1][0].as_str(),
                    Some(
                        "add_post_meta"
                            | "update_post_meta"
                            | "delete_post_meta"
                            | "compat_delete_meta_by_key"
                    )
                ) =>
            {
                self.posts_changed();
            }
            "mutate" if args[1][0] == "compat_users" => {
                for user in args[1][1].as_array().into_iter().flatten() {
                    self.world.users.added.borrow_mut().push((
                        user[0].as_i64().unwrap(),
                        user[1].as_str().unwrap().to_owned(),
                    ));
                }
            }
            "mutate" if args[1][0] == "compat_register_status" => {
                let name = args[1][1][0].as_str().unwrap();
                self.world.registry.statuses.borrow_mut().push(
                    speedyspec_wp_posts_contracts::PostStatusObject::new(
                        speedyspec_wp_posts_contracts::PostStatusName::new(name),
                        vec![
                            (super::php_key("name"), s(name)),
                            (super::php_key("public"), PhpValue::Bool(true)),
                            (super::php_key("exclude_from_search"), PhpValue::Bool(false)),
                            (super::php_key("internal"), PhpValue::Bool(false)),
                            (super::php_key("protected"), PhpValue::Bool(false)),
                            (super::php_key("private"), PhpValue::Bool(false)),
                            (
                                super::php_key("show_in_admin_all_list"),
                                PhpValue::Bool(true),
                            ),
                            (super::php_key("_builtin"), PhpValue::Bool(false)),
                        ],
                    ),
                );
            }
            "mutate" if args[1][0] == "compat_unpublish_quotes" => {
                for id in 90..=93 {
                    let fields = vec![(super::php_key("post_status"), s("draft"))];
                    self.world.posts.update(id, &fields);
                }
            }
            "mutate"
                if matches!(
                    args[1][0].as_str(),
                    Some("compat_age_pool" | "compat_lock_pool")
                ) =>
            {
                use speedyspec_wp_object_cache_contracts::ObjectCache;
                let Some(key) = self.last_pool_key.clone() else {
                    return;
                };
                let group = HookValue::Str(GROUP.into());
                if args[1][0] == "compat_lock_pool" {
                    self.world
                        .cache
                        .add(
                            &HookValue::Str(format!("{key}:lock")),
                            HookValue::Int(1),
                            &group,
                            60,
                        )
                        .unwrap();
                } else if let Some(PhpValue::Array(mut pool)) = self.world.cache.held(GROUP, &key) {
                    for (k, v) in &mut pool {
                        if *k == super::php_key("expires") {
                            *v = PhpValue::Int(self.world.clock.now.get() - 1);
                        }
                    }
                    self.world
                        .cache
                        .set(
                            &HookValue::Str(key),
                            to_hook_value(&PhpValue::Array(pool)),
                            &group,
                            3600,
                        )
                        .unwrap();
                }
            }
            "filter" => {
                let hook = args[1][0].as_str().unwrap_or_default().to_owned();
                let callback = args[1][1].as_str().unwrap_or_default().to_owned();
                self.kept_filters.push((hook, callback));
            }
            "unfilter" => {
                let hook = args[1][0].as_str().unwrap_or_default();
                let callback = args[1][1].as_str().unwrap_or_default();
                self.kept_filters
                    .retain(|(h, c)| !(h == hook && c == callback));
            }
            "delete_post" => {
                self.world.posts.delete(args[1][0].as_i64().unwrap());
                self.posts_changed();
            }
            "register_taxonomy" => {
                let name = args[1][0].as_str().unwrap().to_owned();
                let types = match &args[1][1] {
                    serde_json::Value::String(t) => vec![t.clone()],
                    other => other
                        .as_array()
                        .map(|t| {
                            t.iter()
                                .filter_map(|v| v.as_str().map(String::from))
                                .collect()
                        })
                        .unwrap_or_default(),
                };
                self.world.terms.registered.borrow_mut().push((name, types));
            }
            "random_base" => {
                *self.world.rewrite.random_base.borrow_mut() =
                    args[1][0].as_str().unwrap_or("random").to_owned();
            }
            "make_randomable" => {
                let name = args[1][0].as_str().unwrap();
                let randomable = args[1][1].as_bool().unwrap_or(false);
                let mut types = self.world.registry.post_types.borrow_mut();
                for t in types.iter_mut() {
                    if t.name().as_str() == name {
                        let properties = t
                            .properties()
                            .iter()
                            .map(|(k, v)| {
                                if *k == super::php_key("randomable") {
                                    (k.clone(), PhpValue::Bool(randomable))
                                } else {
                                    (k.clone(), v.clone())
                                }
                            })
                            .collect();
                        *t = speedyspec_wp_posts_contracts::PostType::new(
                            t.name().clone(),
                            properties,
                        );
                    }
                }
            }
            "register_post_type" => {
                let name = args[1][0].as_str().unwrap();
                let a = &args[1][1];
                let flag = |k: &str| a[k].as_bool();
                let public = flag("public").unwrap_or(false);
                let queryable = flag("publicly_queryable").unwrap_or(public);
                let has_archive = a["has_archive"]
                    .as_bool()
                    .unwrap_or(a["has_archive"].is_string());
                let randomable = flag("randomable").unwrap_or(queryable && has_archive);
                let hierarchical = flag("hierarchical").unwrap_or(false);
                let mut pt =
                    super::fn_site::fn_post_type(name, public, hierarchical, randomable, false);
                if let Some(exclude) = flag("exclude_from_search") {
                    pt = speedyspec_wp_posts_contracts::PostType::new(
                        pt.name().clone(),
                        pt.properties()
                            .iter()
                            .map(|(k, v)| {
                                if *k == super::php_key("exclude_from_search") {
                                    (k.clone(), PhpValue::Bool(exclude))
                                } else {
                                    (k.clone(), v.clone())
                                }
                            })
                            .collect(),
                    );
                }
                let mut types = self.world.registry.post_types.borrow_mut();
                types.retain(|t| t.name().as_str() != name);
                types.push(pt);
                if let Some(slug) = a["rewrite"]["slug"].as_str() {
                    self.world
                        .links
                        .bases
                        .borrow_mut()
                        .push((name.to_owned(), slug.to_owned()));
                }
            }
            _ => {}
        }
    }
}

/// A step's `wp_redirect()` and `old_slug_redirect_url` capture, as setup.php reports it.
fn capture_of(world: &FnWorld) -> PhpValue {
    world.capture.borrow().clone().unwrap_or(PhpValue::Null)
}

/// What a recorded step answered: `answer`, or `threw` with its `message`.
fn recorded_answer(report: &PhpValue) -> Answer {
    if let Some(PhpValue::Str(class)) = field(report, "threw") {
        let message = match field(report, "message") {
            Some(PhpValue::Str(m)) => String::from_utf8_lossy(m).into_owned(),
            _ => String::new(),
        };
        return Err(QueryError::Thrown {
            class: String::from_utf8_lossy(class).into_owned(),
            message,
        });
    }
    Ok(field(report, "answer").cloned().unwrap_or(PhpValue::Null))
}

/// Readable text for an answer.
fn show(answer: &Answer) -> String {
    match answer {
        Ok(v) => super::loop_replay::show(v),
        Err(e) => format!("{e:?}"),
    }
}

/// Whether two answers agree: values by equality, throws by class and message.
fn agree(a: &Answer, b: &Answer) -> bool {
    match (a, b) {
        (Ok(x), Ok(y)) => x == y,
        (
            Err(QueryError::Thrown {
                class: c1,
                message: m1,
            }),
            Err(QueryError::Thrown {
                class: c2,
                message: m2,
            }),
        ) => c1 == c2 && m1 == m2,
        // A `TypeError` the rules raise is `QueryError::Type`; the recorder names the class.
        (Err(QueryError::Type(m1)), Err(QueryError::Thrown { class, message })) => {
            class == "TypeError" && m1 == message
        }
        _ => false,
    }
}

/// Runs an old-slug function on `$wp_query`.
fn run_old_slug(
    world: &FnWorld,
    name: &str,
    args: &[serde_json::Value],
    global: Option<(&dyn QueryThis, &mut QueryState)>,
) -> Answer {
    let redirect = &world.redirect;
    match name {
        "wp_old_slug_redirect" => redirect.old_slug_redirect(global).map(|redirected| {
            if redirected {
                s("{redirected}")
            } else {
                PhpValue::Null
            }
        }),
        "_find_post_by_old_slug" => redirect
            .find_post_by_old_slug(global, &arg(&args[0]))
            .map(PhpValue::Int),
        "_find_post_by_old_date" => redirect
            .find_post_by_old_date(global, &arg(&args[0]))
            .map(PhpValue::Int),
        other => unreachable!("{other} is not an old-slug function"),
    }
}

/// The `post-queries` entries compared with the recording's: each key's data, and its salt as `posts` where it is
/// the `posts` group's `last_changed`, else `stale`.
fn post_queries(world: &FnWorld, report: &PhpValue, differences: &mut Vec<String>) {
    let Some(expected) = field(report, "post_queries") else {
        return;
    };
    let last_changed = world.cache.held("posts", "last_changed");
    for (key, want) in entries(expected) {
        let PhpKey::Str(key) = key else { continue };
        let key = String::from_utf8_lossy(key).into_owned();
        let got = match world.cache.held("post-queries", &key) {
            None => PhpValue::Bool(false),
            Some(entry) => {
                let salt = field(&entry, "salt").cloned();
                let symbolic = if salt.is_some() && salt == last_changed {
                    s("posts")
                } else {
                    s("stale")
                };
                assoc(vec![
                    (
                        "data",
                        field(&entry, "data").cloned().unwrap_or(PhpValue::Null),
                    ),
                    ("salt", symbolic),
                ])
            }
        };
        if got != *want {
            differences.push(format!(
                "post_queries {key}: {} (recorded {})",
                super::loop_replay::show(&got),
                super::loop_replay::show(want)
            ));
        }
    }
}

/// The function's own recorded statements, and how many were the ports'.
fn own_statements(report: &PhpValue) -> (Vec<Vec<u8>>, usize) {
    let all = statements(report);
    let ports = all.iter().filter(|st| port_statement(&st.sql)).count();
    (
        all.into_iter()
            .filter(|st| !port_statement(&st.sql))
            .map(|st| st.sql)
            .collect(),
        ports,
    )
}

/// The options a replayed step may give: the ones the replay sets up.
const REPLAYED_OPTIONS: [&str; 6] = [
    "filters",
    "record",
    "request",
    "request_opts",
    "wp_query",
    "override",
];

/// One old-slug step: `Err(reason)` where it is not replayed.
fn replay_old_slug(
    replayer: &mut Replayer<'_>,
    name: &str,
    args: &[serde_json::Value],
    opts: &serde_json::Value,
    report: &PhpValue,
    wp_query: Option<PhpValue>,
) -> Result<Vec<String>, &'static str> {
    if opts["wp_query"] == "subclass" {
        return Err("a subclass's override (Task 8)");
    }
    if let Some(map) = opts.as_object()
        && map.keys().any(|k| !REPLAYED_OPTIONS.contains(&k.as_str()))
    {
        return Err("a set-up option the replay does not make");
    }
    let held = match wp_query.as_ref().map(Replayer::held) {
        Some(Held::Unset) | None => None,
        Some(Held::Query(diff)) => Some(diff),
        Some(Held::Other) => return Err("a $wp_query that is not a query"),
    };
    let filters = opts["filters"].as_array().cloned().unwrap_or_default();
    let mut added = replayer.filters(&filters)?;
    let hooks: Vec<String> = opts["record"]
        .as_array()
        .map(|r| r.iter().map(|h| h.as_str().unwrap().to_owned()).collect())
        .unwrap_or_default();
    added.extend(replayer.record(&hooks));
    let world = &replayer.world;
    world.wpdb.expect(statements(report));
    *world.capture.borrow_mut() = None;
    world.notices.kept.borrow_mut().clear();
    replayer.seen.borrow_mut().clear();

    let answer = match &held {
        None => run_old_slug(world, name, args, None),
        Some(diff) => {
            let mut state = replayer.state(diff);
            let this = world.loop_api.native(to_hook_value(&s("q")));
            run_old_slug(world, name, args, Some((&this, &mut state)))
        }
    };
    replayer.remove(&added);

    let mut differences = Vec::new();
    let expected = recorded_answer(report);
    if !agree(&answer, &expected) {
        differences.push(format!(
            "answer: {} (recorded {})",
            show(&answer),
            show(&expected)
        ));
    }
    let world = &replayer.world;
    let captured = capture_of(world);
    let recorded = field(report, "redirect").cloned().unwrap_or(PhpValue::Null);
    if captured != recorded {
        differences.push(format!(
            "redirect: {} (recorded {})",
            super::loop_replay::show(&captured),
            super::loop_replay::show(&recorded)
        ));
    }
    let seen = super::list(replayer.seen.borrow().clone());
    let recorded_hooks = field(report, "hooks")
        .cloned()
        .unwrap_or(super::list(vec![]));
    if seen != recorded_hooks {
        differences.push(format!(
            "hooks: {} (recorded {})",
            super::loop_replay::show(&seen),
            super::loop_replay::show(&recorded_hooks)
        ));
    }
    let notices = super::list(world.notices.kept.borrow().clone());
    let recorded_notices = field(report, "notices")
        .cloned()
        .unwrap_or(super::list(vec![]));
    if notices != recorded_notices {
        differences.push(format!(
            "notices: {} (recorded {})",
            super::loop_replay::show(&notices),
            super::loop_replay::show(&recorded_notices)
        ));
    }
    let (own, _) = own_statements(report);
    let ran = world.wpdb.ran.borrow().clone();
    if ran != own {
        let text = |list: &[Vec<u8>]| {
            list.iter()
                .map(|q| String::from_utf8_lossy(q).into_owned())
                .collect::<Vec<_>>()
        };
        differences.push(format!(
            "statements: {:?} (recorded {:?})",
            text(&ran),
            text(&own)
        ));
    }
    post_queries(world, report, &mut differences);
    Ok(differences)
}

/// The random-content statements a step's recording holds: the sample's `SELECT MAX(ID)` (or a `query` twin's
/// rewrite of it) and the lookups' `SELECT   wp_posts.ID` requests.
pub fn random_statement(sql: &[u8]) -> bool {
    sql.starts_with(b"SELECT MAX(ID)")
        || sql == b"SELECT 4000000000"
        || sql.starts_with(b"SELECT   wp_posts.ID")
}

/// The main query's `$this` as the hooks and `is_main_query()` see it.
fn main_owner() -> HookValue {
    HookValue::Str("WP_Query#main".into())
}

/// The `random-content` group's cache group.
const GROUP: &str = "random-content";

/// A diff with its compact encodings undone: `"int:<ids>"` lists back to ints, and a `leading` key list written as
/// `md5:<digest>:<count>` dropped (WP's whole list of query vars, whose order the replay does not compare).
fn decompact(value: &PhpValue) -> PhpValue {
    match value {
        PhpValue::Str(text) if text.starts_with(b"int:") => {
            super::run::id_list(&String::from_utf8_lossy(text)).unwrap_or_else(|| value.clone())
        }
        PhpValue::Array(items) => PhpValue::Array(
            items
                .iter()
                .filter(|(k, v)| {
                    !(*k == super::php_key("leading")
                        && matches!(v, PhpValue::Str(t) if t.starts_with(b"md5:")))
                })
                .map(|(k, v)| (k.clone(), decompact(v)))
                .collect(),
        ),
        other => other.clone(),
    }
}

/// A query var of a state, null where unset.
fn query_var(state: &QueryState, name: &str) -> PhpValue {
    state
        .query_vars
        .as_ref()
        .and_then(|qv| field(qv, name).cloned())
        .unwrap_or(PhpValue::Null)
}

/// The key RC2 keeps the main query's pool under (`compat_fn_random_cache()`): `pool:` and the md5 of the request
/// without the sample's clause, where the sample is a non-empty array whose clause the request holds once.
fn pool_key(world: &FnWorld, state: &QueryState) -> Option<String> {
    use speedyspec_wp_query_contracts::SqlText;
    let Some(PhpValue::Str(request)) = &state.request else {
        return None;
    };
    let sample = query_var(state, "random_sample_ids");
    if !matches!(&sample, PhpValue::Array(items) if !items.is_empty()) {
        return None;
    }
    let request = super::run::RecorderSqlText
        .remove_placeholder_escape(request)
        .ok()?;
    let clause = world.random_content.sample_clause(&sample).ok()?;
    let count = request
        .windows(clause.len())
        .filter(|w| *w == clause.as_slice())
        .count();
    if count != 1 {
        return None;
    }
    let text = String::from_utf8_lossy(&request).replace(&*String::from_utf8_lossy(&clause), "");
    let md5 = speedyspec_wp_query::php_builtins::call(
        &super::site::SiteStrings,
        "md5",
        &[PhpValue::Str(text.into_bytes())],
    )
    .ok()?;
    let PhpValue::Str(md5) = md5 else { return None };
    Some(format!("pool:{}", String::from_utf8_lossy(&md5)))
}

/// The `random-content` group as `compat_fn_random_cache()` reports it, from the Rust cache: `max_post_id`, and at
/// `key` the pool (its `expires` relative to the clock) and the lock, each its value or `false`.
fn random_cache(world: &FnWorld, key: Option<&str>) -> PhpValue {
    let held = |k: &str| world.cache.held(GROUP, k).unwrap_or(PhpValue::Bool(false));
    let mut out = vec![("max_post_id", held("max_post_id"))];
    if let Some(key) = key {
        let pool = match held(key) {
            PhpValue::Array(items) => PhpValue::Array(
                items
                    .into_iter()
                    .map(|(k, v)| match (&k, &v) {
                        (PhpKey::Str(n), PhpValue::Int(e)) if n == b"expires" => {
                            (k, s(&format!("clock+{}", e - world.clock.now.get())))
                        }
                        _ => (k, v),
                    })
                    .collect(),
            ),
            other => other,
        };
        out.push(("pool", pool));
        out.push(("lock", held(&format!("{key}:lock"))));
    }
    assoc(out)
}

/// The Rust cache's `random-content` entries set to what the step's report holds, so the next step starts where
/// RC2's did.
fn sync_random_cache(world: &FnWorld, report: &PhpValue, key: Option<&str>) {
    use speedyspec_wp_object_cache_contracts::ObjectCache;
    let Some(recorded) = field(report, "random_content") else {
        return;
    };
    let put = |k: &str, value: Option<&PhpValue>| {
        let (k, group) = (HookValue::Str(k.into()), HookValue::Str(GROUP.into()));
        match value {
            None | Some(PhpValue::Bool(false)) => {
                world.cache.delete(&k, &group).unwrap();
            }
            Some(value) => {
                world
                    .cache
                    .set(&k, to_hook_value(value), &group, 0)
                    .unwrap();
            }
        }
    };
    put("max_post_id", field(recorded, "max_post_id"));
    if let Some(key) = key {
        let pool = field(recorded, "pool").map(|pool| match pool {
            PhpValue::Array(items) => PhpValue::Array(
                items
                    .iter()
                    .map(|(k, v)| match v {
                        PhpValue::Str(text) if text.starts_with(b"clock+") => (
                            k.clone(),
                            PhpValue::Int(
                                world.clock.now.get()
                                    + String::from_utf8_lossy(&text[6..]).parse::<i64>().unwrap(),
                            ),
                        ),
                        _ => (k.clone(), v.clone()),
                    })
                    .collect(),
            ),
            other => other.clone(),
        });
        put(key, pool.as_ref());
        put(&format!("{key}:lock"), field(recorded, "lock"));
    }
}

/// The step's `wp_the_query` report, `=wp_query` resolved.
fn the_query(report: &PhpValue, wp_query: &Option<PhpValue>) -> Option<PhpValue> {
    match field(report, "wp_the_query")? {
        v if *v == s("=wp_query") => wp_query.clone(),
        other => Some(other.clone()),
    }
}

/// Adds a step's filters: `query` twins on the wpdb, the flush function and the flush recorder left to the walk,
/// every other through [`Replayer::filters`].
fn random_filters(
    replayer: &Replayer<'_>,
    filters: &[serde_json::Value],
) -> Result<Vec<(String, String, i64)>, &'static str> {
    let mut rest = Vec::new();
    replayer.world.wpdb.query_filters.borrow_mut().clear();
    replayer.world.links.post_link.borrow_mut().take();
    for filter in filters {
        match (filter[0].as_str().unwrap(), filter[1].as_str().unwrap()) {
            ("query", "compat_fn_highest_post_id") => replayer
                .world
                .wpdb
                .query_filters
                .borrow_mut()
                .push(("SELECT MAX(ID)", "SELECT 4000000000")),
            ("query", "compat_fn_no_posts_max_id") => replayer
                .world
                .wpdb
                .query_filters
                .borrow_mut()
                .push(("SELECT MAX(ID)", "SELECT MAX(ID) FROM wp_posts WHERE 1 = 0")),
            ("post_link", "compat_fn_post_link_elsewhere") => {
                *replayer.world.links.post_link.borrow_mut() =
                    Some("https://elsewhere.example/post/".into());
            }
            (_, "compat_fn_rules_flush" | "wp_random_content_flush_rewrite_rules_for_post") => {}
            (_, "compat_filter_gettext_global") => return Err("a PHP global reader (Task 8)"),
            _ => rest.push(filter.clone()),
        }
    }
    replayer.filters(&rest)
}

/// The flushes the step's recorder saw (`pre_update_option_rewrite_rules`).
fn recorded_flushes(report: &PhpValue) -> usize {
    field(report, "hooks").map_or(0, |hooks| {
        entries(hooks)
            .iter()
            .filter(|(_, h)| field(h, "hook") == Some(&s("pre_update_option_rewrite_rules")))
            .count()
    })
}

/// The options a replayed random-content step may give.
const RANDOM_OPTIONS: [&str; 11] = [
    "filters",
    "record",
    "request",
    "request_opts",
    "wp_query",
    "override",
    "admin",
    "method",
    "max_id",
    "seed",
    "query",
];

/// What a random-content step leaves to compare: the statements, the cache, the redirect, the headers, the flushes
/// and the notices, each against the recording.
fn compare_random(
    world: &FnWorld,
    report: &PhpValue,
    key: Option<&str>,
    differences: &mut Vec<String>,
) {
    let own: Vec<Vec<u8>> = statements(report)
        .into_iter()
        .filter(|st| random_statement(&st.sql))
        .map(|st| st.sql)
        .collect();
    let ran = world.wpdb.ran.borrow().clone();
    if ran != own {
        let text = |list: &[Vec<u8>]| {
            list.iter()
                .map(|q| String::from_utf8_lossy(q).into_owned())
                .collect::<Vec<_>>()
        };
        differences.push(format!(
            "statements: {:?} (recorded {:?})",
            text(&ran),
            text(&own)
        ));
    }
    let cache = random_cache(world, key);
    let recorded = field(report, "random_content")
        .cloned()
        .unwrap_or(PhpValue::Null);
    if cache != recorded {
        differences.push(format!(
            "random_content: {} (recorded {})",
            super::loop_replay::show(&cache),
            super::loop_replay::show(&recorded)
        ));
    }
    let notices = super::list(world.notices.kept.borrow().clone());
    let recorded_notices = field(report, "notices")
        .cloned()
        .unwrap_or(super::list(vec![]));
    if notices != recorded_notices {
        differences.push(format!(
            "notices: {} (recorded {})",
            super::loop_replay::show(&notices),
            super::loop_replay::show(&recorded_notices)
        ));
    }
    let flushes = world.rewrite.flushes.get();
    if flushes != recorded_flushes(report) {
        differences.push(format!(
            "flushes: {flushes} (recorded {})",
            recorded_flushes(report)
        ));
    }
}

/// The redirect and the headers the random-content redirect sent, against the recording (the headers RC2's `WP`
/// sends itself, `Content-Type`, left out).
fn compare_redirect(world: &FnWorld, report: &PhpValue, differences: &mut Vec<String>) {
    let captured = capture_of(world);
    let recorded = field(report, "redirect").cloned().unwrap_or(PhpValue::Null);
    let sent = world.responses.sent.borrow().clone();
    let recorded_headers: Vec<String> = field(report, "headers")
        .map(|h| {
            entries(h)
                .iter()
                .filter_map(|(_, v)| match v {
                    PhpValue::Str(line) => Some(String::from_utf8_lossy(line).into_owned()),
                    _ => None,
                })
                .filter(|line| !line.starts_with("Content-Type:"))
                .collect()
        })
        .unwrap_or_default();
    // `WP` sends its own `nocache_headers()` for a 404 or a logged-in user, and `WP::handle_random()` its own 301 to
    // the search results: the headers and the redirect are this function's only where it sent its `X-Robots-Tag`.
    let ours = recorded_headers
        .iter()
        .any(|h| h.starts_with("X-Robots-Tag:"));
    if (ours || !matches!(captured, PhpValue::Null)) && captured != recorded {
        differences.push(format!(
            "redirect: {} (recorded {})",
            super::loop_replay::show(&captured),
            super::loop_replay::show(&recorded)
        ));
    }
    if (ours || !sent.is_empty()) && sent != recorded_headers {
        differences.push(format!("headers: {sent:?} (recorded {recorded_headers:?})"));
    }
}

/// Readies the world for a random-content step: the statements, the counters and the captures cleared.
fn ready_random(world: &FnWorld, report: &PhpValue) {
    world.wpdb.expect(statements(report));
    world.wpdb.own.set(random_statement);
    world.responses.sent.borrow_mut().clear();
    world.rewrite.flushes.set(0);
    *world.capture.borrow_mut() = None;
    world.notices.kept.borrow_mut().clear();
}

/// A random-content function's call on its arguments (`main`'s marker standing for the main query).
fn run_random(
    world: &FnWorld,
    name: &str,
    args: &[PhpValue],
    main: Option<(&dyn QueryThis, &mut QueryState)>,
) -> Answer {
    let api = &world.random_content;
    let arg = |i: usize| args.get(i).cloned().unwrap_or(PhpValue::Null);
    let text = |bytes: Vec<u8>| PhpValue::Str(bytes);
    let needs = || Err(QueryError::Type("the call needs the main query".into()));
    match (name, main) {
        ("wp_is_random_content_redirect_enabled", _) => api.redirect_enabled().map(PhpValue::Bool),
        ("wp_get_random_content_sample_ids", _) => api
            .sample_ids()
            .map(|ids| super::list(ids.into_iter().map(PhpValue::Int).collect())),
        ("_wp_random_content_sample_clause", _) => api.sample_clause(&arg(0)).map(text),
        ("wp_random_content_flush_rewrite_rules_for_post", _) => {
            let (post_id, post, update, before) = (
                arg(0),
                args.get(1).cloned().unwrap_or(PhpValue::Null),
                args.get(2).cloned().unwrap_or(PhpValue::Bool(false)),
                args.get(3).cloned().unwrap_or(PhpValue::Null),
            );
            api.flush_rewrite_rules_for_post(&post_id, &post, &update, &before)
                .map(|()| PhpValue::Null)
        }
        ("wp_random_content_redirect", main) => api.redirect(main).map(|redirected| {
            if redirected {
                s("{redirected}")
            } else {
                PhpValue::Null
            }
        }),
        (_, None) => needs(),
        ("wp_is_random_content_query", Some((this, state))) => {
            api.is_random_content_query(this, state).map(PhpValue::Bool)
        }
        ("wp_get_random_content_post_types", Some((this, state))) => {
            api.post_types(this, state).map(super::list)
        }
        ("wp_random_content_pre_get_posts", Some((this, state))) => {
            api.pre_get_posts(this, state).map(|()| PhpValue::Null)
        }
        ("wp_random_content_posts_where", Some((this, state))) => {
            api.posts_where(&arg(0), this, state).map(text)
        }
        ("wp_random_content_posts_orderby", Some((this, state))) => {
            api.posts_orderby(&arg(0), this, state).map(text)
        }
        ("wp_random_content_post_limits", Some((this, state))) => {
            api.post_limits(&arg(0), this, state).map(text)
        }
        ("wp_random_content_posts_fields", Some((this, state))) => {
            api.posts_fields(&arg(0), this, state).map(text)
        }
        ("wp_random_content_posts_pre_query", Some((this, state))) => {
            api.posts_pre_query(arg(0), this, state)
        }
        (other, _) => unreachable!("{other} is not a random-content function"),
    }
}

/// A query var map's entries in PHP's order: a PHP array is ordered, and the order reaches `get_posts()`'s
/// `md5( serialize( $this->query_vars ) )`, so a comparison reads it.
fn ordered_vars(value: &PhpValue) -> Vec<(String, String)> {
    match value {
        PhpValue::Array(items) => items
            .iter()
            .map(|(k, v)| (format!("{k:?}"), super::loop_replay::show(v)))
            .collect(),
        other => vec![(String::new(), super::loop_replay::show(other))],
    }
}

/// One random-content function step: `Err(reason)` where it is not replayed.
fn replay_random_call(
    replayer: &mut Replayer<'_>,
    name: &str,
    args: &[serde_json::Value],
    opts: &serde_json::Value,
    report: &PhpValue,
    main: Option<PhpValue>,
) -> Result<Vec<String>, &'static str> {
    if opts["wp_query"] == "subclass" {
        return Err("a subclass's override (Task 8)");
    }
    if let Some(map) = opts.as_object()
        && map.keys().any(|k| !RANDOM_OPTIONS.contains(&k.as_str()))
    {
        return Err("a set-up option the replay does not make");
    }
    let mut filters = opts["filters"].as_array().cloned().unwrap_or_default();
    filters.extend(
        replayer
            .kept_filters
            .iter()
            .map(|(h, c)| serde_json::json!([h, c, 10, 4])),
    );
    let added = random_filters(replayer, &filters)?;
    let values: Vec<PhpValue> = args
        .iter()
        .map(|a| super::loop_replay::base_value(&replayer.world.posts, a))
        .collect::<Option<Vec<_>>>()
        .ok_or("an argument only WordPress makes")?;
    let main_state = match main.as_ref().map(Replayer::held) {
        Some(Held::Query(diff)) => Some(replayer.state(&decompact(&diff))),
        _ => None,
    };
    let world = &replayer.world;
    ready_random(world, report);
    *world.request.main.borrow_mut() = main_owner();
    let key = main_state.as_ref().and_then(|st| pool_key(world, st));
    let (answer, after) = match main_state {
        Some(mut state) => {
            let this = world.loop_api.native(main_owner());
            let answer = run_random(world, name, &values, Some((&this, &mut state)));
            (answer, Some(state))
        }
        None => (run_random(world, name, &values, None), None),
    };
    replayer.remove(&added);
    let world = &replayer.world;
    let answer = answer.map(|v| base_plain(&v));
    let mut differences = Vec::new();
    let expected = recorded_answer(report);
    if !agree(&answer, &expected) {
        differences.push(format!(
            "answer: {} (recorded {})",
            show(&answer),
            show(&expected)
        ));
    }
    if name == "wp_random_content_pre_get_posts"
        && let (Some(after), Some(Held::Query(diff))) = (&after, main.as_ref().map(Replayer::held))
    {
        let recorded = replayer.state(&decompact(&diff));
        let (got, want) = (
            ordered_vars(after.query_vars.as_ref().unwrap_or(&PhpValue::Null)),
            ordered_vars(recorded.query_vars.as_ref().unwrap_or(&PhpValue::Null)),
        );
        if got != want {
            differences.push(format!("query_vars: {got:?} (recorded {want:?})"));
        }
    }
    compare_random(world, report, key.as_deref(), &mut differences);
    compare_redirect(world, report, &mut differences);
    Ok(differences)
}

/// The flush function a `do_action` step runs, and its accepted arguments: setup.php's `wp_after_insert_post` (4)
/// and `after_delete_post` (2) hooks, or the step's own filter.
fn flush_hooked(hook: &str, opts: &serde_json::Value) -> Option<usize> {
    for filter in opts["filters"].as_array().into_iter().flatten() {
        if filter[0] == hook && filter[1] == "wp_random_content_flush_rewrite_rules_for_post" {
            return Some(filter[3].as_u64().unwrap_or(1) as usize);
        }
    }
    match hook {
        "wp_after_insert_post" => Some(4),
        "after_delete_post" => Some(2),
        _ => None,
    }
}

/// A `do_action` step that runs the flush function: the function on the action's arguments (as many as it accepts),
/// with `current_action()` the action.
fn replay_flush_action(
    replayer: &mut Replayer<'_>,
    args: &[serde_json::Value],
    opts: &serde_json::Value,
    report: &PhpValue,
    accepted: usize,
) -> Result<Vec<String>, &'static str> {
    let hook = args[0].as_str().unwrap().to_owned();
    let mut filters = opts["filters"].as_array().cloned().unwrap_or_default();
    filters.extend(
        replayer
            .kept_filters
            .iter()
            .map(|(h, c)| serde_json::json!([h, c, 10, 4])),
    );
    let added = random_filters(replayer, &filters)?;
    let values: Vec<PhpValue> = args[1..]
        .iter()
        .take(accepted)
        .map(|a| super::loop_replay::base_value(&replayer.world.posts, a))
        .collect::<Option<Vec<_>>>()
        .ok_or("an argument only WordPress makes")?;
    let world = &replayer.world;
    ready_random(world, report);
    *world.registry_hooks.current.borrow_mut() = Some(hook);
    let answer = run_random(
        world,
        "wp_random_content_flush_rewrite_rules_for_post",
        &values,
        None,
    );
    *world.registry_hooks.current.borrow_mut() = None;
    replayer.remove(&added);
    let mut differences = Vec::new();
    if let Err(e) = &answer {
        differences.push(format!("answer: {e:?}"));
    }
    compare_random(&replayer.world, report, None, &mut differences);
    Ok(differences)
}

/// The request filters whose effect the main query's state already holds, or that the walk twins.
fn request_filter_replayed(hook: &str, callback: &str) -> bool {
    matches!(
        (hook, callback),
        ("query", "compat_fn_highest_post_id" | "compat_fn_no_posts_max_id")
            | ("pre_get_posts", _)
            | ("posts_where" | "posts_orderby" | "post_limits", _)
            | ("post_link", "compat_fn_post_link_elsewhere")
            | ("wp_enable_random_content_redirect", _)
            | ("pre_update_option_rewrite_rules", "compat_fn_rules_flush")
            // The routing filters: what they change, the request's query vars, the main query holds.
            | ("random_rewrite_rules" | "request", _)
            // Recorders, whose entries are `WP::main()`'s order of hooks, not this port's: nothing they do reaches it.
            | ("wp", "compat_fn_on_wp")
            | ("wp_redirect", "compat_fn_redirect_after_wp")
            // `query_posts()` replaces `$wp_query` only: `$wp_the_query`, which the recording reports and the redirect
            // reads, is still the main query.
            | ("wp" | "template_redirect", "compat_fn_query_posts_pages")
            // After `posts_pre_query`: the main query's `posts` are the filter's, compared as `the_posts_compared()`
            // says.
            | ("the_posts", "compat_fn_the_posts_keyed" | "__return_empty_array")
    )
}

/// What `posts_pre_query`'s answer is compared with where a `the_posts` filter changed the main query's `posts`
/// after it: `compat_fn_the_posts_keyed` keeps the posts under new keys, so their values; `__return_empty_array`
/// keeps none, so nothing (the step's cache and redirect are still compared).
fn the_posts_compared(filters: &[serde_json::Value], posts: &PhpValue) -> Option<PhpValue> {
    match filters
        .iter()
        .find(|f| f[0] == "the_posts")
        .and_then(|f| f[1].as_str())
    {
        None => Some(base_plain(posts)),
        Some("compat_fn_the_posts_keyed") => {
            Some(base_plain(&super::list(super::list_values(posts))))
        }
        Some(_) => None,
    }
}

/// A request `WP::handle_random()` hooked the random-content functions onto: its random-content part replayed on
/// the main query as the request left it. A random-content query (one `pre_get_posts` gave a sample): the sample
/// (`wp_get_random_content_sample_ids()` from the step's seed), `wp_random_content_posts_pre_query( null )`'s post
/// (the query's `posts`), and, where `template_redirect` ran, `wp_random_content_redirect()`. Any other: neither is
/// a random-content query, `posts_pre_query` leaves `null`, and the redirect sends nothing.
fn replay_random_request(
    replayer: &mut Replayer<'_>,
    call_args: &[serde_json::Value],
    opts: &serde_json::Value,
    report: &PhpValue,
    main: Option<PhpValue>,
) -> Result<Vec<String>, &'static str> {
    let go = call_args.get(1).cloned().unwrap_or_default();
    let mut filters = opts["filters"].as_array().cloned().unwrap_or_default();
    filters.extend(
        replayer
            .kept_filters
            .iter()
            .map(|(h, c)| serde_json::json!([h, c, 10, 4])),
    );
    if filters
        .iter()
        .any(|f| !request_filter_replayed(f[0].as_str().unwrap_or(""), f[1].as_str().unwrap_or("")))
    {
        return Err("a request filter that runs after the main query (WP::main())");
    }
    let sample_set_by_filter = filters
        .iter()
        .any(|f| f[1] == "compat_fn_pre_get_posts_sample");
    let other_pre_get_posts = filters.iter().any(|f| f[0] == "pre_get_posts");
    let twins: Vec<serde_json::Value> = filters
        .iter()
        .filter(|f| {
            !matches!(
                f[0].as_str(),
                Some(
                    "pre_get_posts"
                        | "posts_where"
                        | "posts_orderby"
                        | "post_limits"
                        | "random_rewrite_rules"
                        | "request"
                        | "wp"
                        | "template_redirect"
                        | "wp_redirect"
                        | "the_posts"
                )
            )
        })
        .cloned()
        .collect();
    let added = random_filters(replayer, &twins)?;
    let Some(Held::Query(diff)) = main.as_ref().map(Replayer::held) else {
        return Err("a request whose main query is not reported");
    };
    let mut state = replayer.state(&decompact(&diff));
    let world = &replayer.world;
    ready_random(world, report);
    *world.request.main.borrow_mut() = main_owner();
    let key = pool_key(world, &state);
    let sample = query_var(&state, "random_sample_ids");
    let random_query = !matches!(sample, PhpValue::Null);
    let mut differences = Vec::new();
    let this = world.loop_api.native(main_owner());
    let api = &world.random_content;
    if random_query {
        // A request that found nothing is a 404 by its end: `WP::handle_404()`'s `set_404()` cleared the flags the
        // query read, `is_random` among them, after the query ran.
        let flags = state.flags.clone();
        if state.flags.is_404 == Some(PhpValue::Bool(true)) {
            state.flags.is_random = Some(true);
        }
        if other_pre_get_posts {
            // Another `pre_get_posts` callback changed the vars after this one: only its sample is compared.
            let drawn = api
                .sample_ids()
                .map(|ids| super::list(ids.into_iter().map(PhpValue::Int).collect()));
            if !sample_set_by_filter && !agree(&drawn, &Ok(sample.clone())) {
                differences.push(format!(
                    "random_sample_ids: {} (recorded {})",
                    show(&drawn),
                    super::loop_replay::show(&sample)
                ));
            }
        } else {
            // `wp_random_content_pre_get_posts()` again on the vars it left: each var it sets, the sample from the
            // step's seed among them, as the request left it.
            let mut probe = state.clone();
            let set = api.pre_get_posts(&this, &mut probe);
            let (got, want) = (
                ordered_vars(probe.query_vars.as_ref().unwrap_or(&PhpValue::Null)),
                ordered_vars(state.query_vars.as_ref().unwrap_or(&PhpValue::Null)),
            );
            if set.is_err() || got != want {
                differences.push(format!(
                    "pre_get_posts: {set:?} {got:?} (recorded {want:?})"
                ));
            }
        }
        let posts = state.posts.clone().unwrap_or(PhpValue::Null);
        let answer = api
            .posts_pre_query(PhpValue::Null, &this, &mut state)
            .map(|v| base_plain(&v));
        state.flags = flags;
        if let Some(recorded_posts) = the_posts_compared(&filters, &posts)
            && !agree(&answer, &Ok(recorded_posts.clone()))
        {
            differences.push(format!(
                "posts_pre_query: {} (recorded posts {})",
                show(&answer),
                super::loop_replay::show(&recorded_posts)
            ));
        }
        state.posts = Some(posts);
    } else {
        for (what, answer) in [
            (
                "is_random_content_query",
                api.is_random_content_query(&this, &mut state)
                    .map(PhpValue::Bool),
            ),
            (
                "posts_pre_query",
                api.posts_pre_query(PhpValue::Null, &this, &mut state),
            ),
        ] {
            if !agree(
                &answer,
                &Ok(if what == "posts_pre_query" {
                    PhpValue::Null
                } else {
                    PhpValue::Bool(false)
                }),
            ) {
                differences.push(format!(
                    "{what}: {} on a request with no sample",
                    show(&answer)
                ));
            }
        }
    }
    if go["template_redirect"].as_bool() != Some(false) {
        if let Err(e) = api.redirect(Some((&this, &mut state))) {
            differences.push(format!("redirect: {e:?}"));
        }
        compare_redirect(world, report, &mut differences);
    }
    compare_random(world, report, key.as_deref(), &mut differences);
    replayer.remove(&added);
    Ok(differences)
}

/// The family's filter twins: `compat_fn_record` (the hook and its arguments, as setup.php keeps them),
/// `compat_fn_get_pages_reverse` and `compat_fn_get_pages_query_args`.
fn family_filters(
    replayer: &Replayer<'_>,
    filters: &[serde_json::Value],
) -> Result<Vec<(String, String, i64)>, &'static str> {
    let mut added = Vec::new();
    let mut rest = Vec::new();
    for filter in filters {
        let hook = filter[0].as_str().unwrap().to_owned();
        let callback = filter[1].as_str().unwrap().to_owned();
        let twin: Box<Twin> = match callback.as_str() {
            "compat_fn_record" => {
                let (seen, name) = (replayer.seen.clone(), hook.clone());
                Box::new(move |args: &[HookValue]| {
                    let kept: Vec<PhpValue> =
                        args.iter().map(|a| from_hook_value(a).unwrap()).collect();
                    seen.borrow_mut().push(assoc(vec![
                        ("hook", s(&name)),
                        ("args", base_plain(&super::list(kept))),
                    ]));
                    Ok(args.first().cloned().unwrap_or(HookValue::Null))
                })
            }
            "compat_fn_get_pages_reverse" => Box::new(|args: &[HookValue]| {
                Ok(match from_hook_value(&args[0]).unwrap() {
                    PhpValue::Array(items) => {
                        let mut next = 0;
                        let reversed: Vec<(PhpKey, PhpValue)> = items
                            .into_iter()
                            .rev()
                            .map(|(k, v)| match k {
                                PhpKey::Int(_) => {
                                    next += 1;
                                    (PhpKey::Int(next - 1), v)
                                }
                                other => (other, v),
                            })
                            .collect();
                        to_hook_value(&PhpValue::Array(reversed))
                    }
                    _ => args[0].clone(),
                })
            }),
            "compat_fn_get_pages_query_args" => Box::new(|args: &[HookValue]| {
                let PhpValue::Array(mut items) = from_hook_value(&args[0]).unwrap() else {
                    return Ok(args[0].clone());
                };
                let post_in = super::list(vec![PhpValue::Int(30)]);
                match items
                    .iter_mut()
                    .find(|(k, _)| *k == super::php_key("post__in"))
                {
                    Some(slot) => slot.1 = post_in,
                    None => items.push((super::php_key("post__in"), post_in)),
                }
                Ok(to_hook_value(&PhpValue::Array(items)))
            }),
            "compat_filter_gettext_global" | "compat_fn_pre_get_posts_is_main_query" => {
                return Err("a PHP global reader (Task 8)");
            }
            _ => {
                rest.push(filter.clone());
                continue;
            }
        };
        let priority = filter.get(2).and_then(|p| p.as_i64()).unwrap_or(10);
        replayer
            .world
            .hooks
            .add_filter(
                &HookName::from(hook.as_str()),
                Callback::rust(&callback, twin),
                &HookValue::Int(priority),
                4,
            )
            .unwrap();
        added.push((hook, callback, priority));
    }
    added.extend(replayer.filters(&rest)?);
    Ok(added)
}

/// The options a replayed family step may give.
const FAMILY_OPTIONS: [&str; 4] = ["filters", "record", "wp_query", "override"];

/// One `get_posts()`-family step: the function on its arguments, its query run through the native `WP_Query`,
/// compared on the answer (or what it threw), `WP_Query`'s own statements in order, the hooks the recorders saw and
/// the notices.
fn replay_family(
    replayer: &mut Replayer<'_>,
    name: &str,
    args: &[serde_json::Value],
    opts: &serde_json::Value,
    report: &PhpValue,
) -> Result<Vec<String>, &'static str> {
    if opts["wp_query"] == "subclass" {
        return Err("a subclass's override (Task 8)");
    }
    if let Some(map) = opts.as_object()
        && map.keys().any(|k| !FAMILY_OPTIONS.contains(&k.as_str()))
    {
        return Err("a set-up option the replay does not make");
    }
    let filters = opts["filters"].as_array().cloned().unwrap_or_default();
    let mut added = family_filters(replayer, &filters)?;
    let hooks: Vec<String> = opts["record"]
        .as_array()
        .map(|r| r.iter().map(|h| h.as_str().unwrap().to_owned()).collect())
        .unwrap_or_default();
    added.extend(replayer.record(&hooks));
    let values: Vec<PhpValue> = args
        .iter()
        .map(|a| super::loop_replay::base_value(&replayer.world.posts, a))
        .collect::<Option<Vec<_>>>()
        .ok_or("an argument only WordPress makes")?;
    let fresh = replayer.state(&PhpValue::Array(Vec::new()));
    let world = &replayer.world;
    *world.post_query.fresh.borrow_mut() = Some(fresh);
    world.wpdb.expect(statements(report));
    world.wpdb.own.set(super::run::own_statement);
    world.notices.kept.borrow_mut().clear();
    replayer.seen.borrow_mut().clear();
    let arg = |i: usize, or: &str| values.get(i).cloned().unwrap_or(s(or));
    let output = |i: usize, or: &str| match arg(i, or) {
        PhpValue::Str(bytes) => bytes,
        other => speedyspec_php_serialize::semantics::to_php_string(&other),
    };
    let family = &world.family;
    let answer = match name {
        "get_posts" => family.get_posts(&values.first().cloned().unwrap_or(PhpValue::Null)),
        "get_children" => family.get_children(&arg(0, ""), &output(1, "OBJECT")),
        "get_pages" => family.get_pages(
            &values
                .first()
                .cloned()
                .unwrap_or(PhpValue::Array(Vec::new())),
        ),
        "wp_get_recent_posts" => family.recent_posts(
            &values
                .first()
                .cloned()
                .unwrap_or(PhpValue::Array(Vec::new())),
            &output(1, "ARRAY_A"),
        ),
        other => unreachable!("{other} is not of the family"),
    };
    replayer.remove(&added);
    let world = &replayer.world;
    let answer = answer.map(|v| base_plain(&v));
    let mut differences = Vec::new();
    let expected = recorded_answer(report);
    if !agree(&answer, &expected) {
        differences.push(format!(
            "answer: {} (recorded {})",
            show(&answer),
            show(&expected)
        ));
    }
    let own: Vec<Vec<u8>> = statements(report)
        .into_iter()
        .filter(|st| super::run::own_statement(&st.sql))
        .map(|st| st.sql)
        .collect();
    let ran = world.wpdb.ran.borrow().clone();
    let same = ran.len() == own.len()
        && ran.iter().zip(&own).all(|(mine, recorded)| {
            mine == recorded || super::run::matches_with_markers(mine, recorded)
        });
    if !same {
        let text = |list: &[Vec<u8>]| {
            list.iter()
                .map(|q| String::from_utf8_lossy(q).into_owned())
                .collect::<Vec<_>>()
        };
        differences.push(format!(
            "statements: {:?} (recorded {:?})",
            text(&ran),
            text(&own)
        ));
    }
    // A hook given the family's own query reports it as `compat_base_hook()` does (its cursor and state): compared
    // by which query it is, the query-run replay comparing its state at each hook.
    let seen = queries_named(&super::list(replayer.seen.borrow().clone()));
    let recorded_hooks = queries_named(
        &field(report, "hooks")
            .cloned()
            .unwrap_or(super::list(vec![])),
    );
    if seen != recorded_hooks {
        differences.push(format!(
            "hooks: {} (recorded {})",
            super::loop_replay::show(&seen),
            super::loop_replay::show(&recorded_hooks)
        ));
    }
    let notices = super::list(world.notices.kept.borrow().clone());
    let recorded_notices = field(report, "notices")
        .cloned()
        .unwrap_or(super::list(vec![]));
    if notices != recorded_notices {
        differences.push(format!(
            "notices: {} (recorded {})",
            super::loop_replay::show(&notices),
            super::loop_replay::show(&recorded_notices)
        ));
    }
    Ok(differences)
}

/// A hook log with each query argument as `{query}`: the recorder's `{query, cursor, state}` and the Rust side's
/// owner alike.
fn queries_named(value: &PhpValue) -> PhpValue {
    match value {
        PhpValue::Str(owner) if owner.starts_with(b"WP_Query#") => s("{query}"),
        PhpValue::Array(items)
            if field(value, "query").is_some() && field(value, "cursor").is_some() =>
        {
            let _ = items;
            s("{query}")
        }
        PhpValue::Array(items) => PhpValue::Array(
            items
                .iter()
                .map(|(k, v)| (k.clone(), queries_named(v)))
                .collect(),
        ),
        other => other.clone(),
    }
}

/// Replays every `compat_fn` step of `group`'s functions.
pub fn replay_functions(group: FnGroup) -> Vec<FnCheck> {
    let baselines = run_baselines(&run_scenarios());
    let mut checks = Vec::new();
    for scenario in fn_scenarios() {
        let mut replayer = Replayer::new(&baselines);
        for (i, step) in scenario.steps.iter().enumerate() {
            if let Some(clock) = step["clock"].as_i64() {
                replayer.world.clock.now.set(clock);
            }
            let args = &step["args"];
            match step["call"].as_str().unwrap() {
                "compat_permalinks" => {
                    *replayer.world.links.structure.borrow_mut() =
                        args[0].as_str().unwrap().to_owned();
                    continue;
                }
                "compat_change" => {
                    replayer.change(args);
                    continue;
                }
                "compat_fn" => {}
                _ => continue,
            }
            let report = record(&scenario.recorded[i]["returned"]);
            let name = args[0].as_str().unwrap();
            let call_args = args[1].as_array().cloned().unwrap_or_default();
            let opts = args.get(2).cloned().unwrap_or(serde_json::json!({}));
            let world = &replayer.world;
            // compat_fn()'s set-up, in its order: the sequence restarted, `is_admin()`, the set-up request (which
            // flushes the object cache unless it says not to, and sets the method), `max_post_id`, the call's
            // method; a `go_to` call flushes and sets the method itself.
            world
                .random
                .reset(opts["seed"].as_i64().unwrap_or(20_261_201));
            world
                .request
                .admin
                .set(opts["admin"].as_bool() == Some(true));
            let flushes = |o: &serde_json::Value| o["flush"].as_bool() != Some(false);
            let method_of = |o: &serde_json::Value| match o.get("method") {
                Some(serde_json::Value::Null) => None,
                Some(m) => Some(m.as_str().unwrap_or("GET").as_bytes().to_vec()),
                None => Some(b"GET".to_vec()),
            };
            if let Some(request) = opts.get("request") {
                // compat_fn() restarts the sequence before its set-up request, so a random-content set-up request
                // draws its sample there, which this walk does not mirror: no step may hold one.
                assert!(
                    !request.to_string().contains("random"),
                    "{}: a random-content set-up request ({request}) draws from the sequence the call then reads; \
                     mirror its draws before replaying it",
                    scenario.name
                );
                if flushes(&opts["request_opts"]) {
                    world.cache.flush();
                }
                *world.request.method.borrow_mut() = method_of(&opts["request_opts"]);
            }
            match opts.get("max_id") {
                Some(serde_json::Value::Null) => {
                    world.cache.flush_key(GROUP, "max_post_id");
                }
                Some(max) => {
                    use speedyspec_wp_object_cache_contracts::ObjectCache;
                    world
                        .cache
                        .set(
                            &HookValue::Str("max_post_id".into()),
                            to_hook_value(&json_php(max)),
                            &HookValue::Str(GROUP.into()),
                            600,
                        )
                        .unwrap();
                }
                None => {}
            }
            let method_before = world.request.method.borrow().clone();
            if let Some(m) = opts.get("method") {
                *world.request.method.borrow_mut() = m.as_str().map(|m| m.as_bytes().to_vec());
            }
            let go = call_args.get(1).cloned().unwrap_or_default();
            if name == "go_to" {
                if flushes(&go) {
                    world.cache.flush();
                }
                *world.request.method.borrow_mut() = method_of(&go);
            }
            if name == "compat_fn_set_global_post" {
                let post = replayer
                    .world
                    .posts
                    .post(call_args[0].as_i64().unwrap_or(0));
                use speedyspec_wp_query_contracts::Globals;
                replayer.world.globals.write_global("post", post).unwrap();
            }
            if name == "compat_permalinks" {
                *replayer.world.links.structure.borrow_mut() =
                    call_args[0].as_str().unwrap_or_default().to_owned();
            }
            let wp_query = replayer.wp_query(&report);
            let main = the_query(&report, &wp_query);
            let main_state_key = match main.as_ref().map(Replayer::held) {
                Some(Held::Query(diff)) => {
                    let state = replayer.state(&decompact(&diff));
                    pool_key(&replayer.world, &state)
                }
                _ => None,
            };
            let in_slice = match name {
                "go_to" => {
                    let hooked = field(&report, "wp")
                        .and_then(|wp| field(wp, "redirect_hooked"))
                        .is_some_and(|h| *h != PhpValue::Bool(false));
                    let sampled = match main.as_ref().map(Replayer::held) {
                        Some(Held::Query(diff)) => !matches!(
                            query_var(&replayer.state(&decompact(&diff)), "random_sample_ids"),
                            PhpValue::Null
                        ),
                        _ => false,
                    };
                    (hooked || sampled).then_some(FnGroup::Random)
                }
                "do_action" => flush_hooked(call_args[0].as_str().unwrap_or(""), &opts)
                    .map(|_| FnGroup::Random),
                other => group_of(other),
            };
            if in_slice == Some(group) {
                let own: fn(&[u8]) -> bool = match group {
                    FnGroup::OldSlug => |sql| !port_statement(sql),
                    FnGroup::Random => random_statement,
                    FnGroup::Family => super::run::own_statement,
                };
                let ports = statements(&report)
                    .iter()
                    .filter(|st| !own(&st.sql))
                    .count();
                let outcome = match (group, name) {
                    (FnGroup::OldSlug, _) => {
                        replay_old_slug(&mut replayer, name, &call_args, &opts, &report, wp_query)
                    }
                    (FnGroup::Random, "go_to") => {
                        replay_random_request(&mut replayer, &call_args, &opts, &report, main)
                    }
                    (FnGroup::Random, "do_action") => {
                        let accepted = flush_hooked(call_args[0].as_str().unwrap(), &opts).unwrap();
                        replay_flush_action(&mut replayer, &call_args, &opts, &report, accepted)
                    }
                    (FnGroup::Random, _) => {
                        replay_random_call(&mut replayer, name, &call_args, &opts, &report, main)
                    }
                    (FnGroup::Family, _) => {
                        replay_family(&mut replayer, name, &call_args, &opts, &report)
                    }
                };
                checks.push(FnCheck {
                    context: format!("{} step {i} {name}", scenario.name),
                    group,
                    outcome,
                    statements: ports,
                });
            }
            let world = &replayer.world;
            if opts.get("method").is_some() {
                *world.request.method.borrow_mut() = method_before;
            }
            sync_random_cache(world, &report, main_state_key.as_deref());
            if main_state_key.is_some() {
                replayer.last_pool_key = main_state_key;
            }
        }
    }
    checks
}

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
    fn change(&self, args: &serde_json::Value) {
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
            // A request flushes the object cache unless it says not to.
            let flushes = |o: &serde_json::Value| o["flush"].as_bool() != Some(false);
            if (opts.get("request").is_some() && flushes(&opts["request_opts"]))
                || (name == "go_to" && flushes(&call_args.get(1).cloned().unwrap_or_default()))
            {
                replayer.world.cache.flush();
            }
            let wp_query = replayer.wp_query(&report);
            if group_of(name) != Some(group) {
                continue;
            }
            let (_, ports) = own_statements(&report);
            let outcome = match group {
                FnGroup::OldSlug => {
                    replay_old_slug(&mut replayer, name, &call_args, &opts, &report, wp_query)
                }
            };
            checks.push(FnCheck {
                context: format!("{} step {i} {name}", scenario.name),
                group,
                outcome,
                statements: ports,
            });
        }
    }
    checks
}

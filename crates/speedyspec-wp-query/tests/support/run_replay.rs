//! The compat/query-run replay of `get_posts()` through the `posts_request` filter: every `compat_query_run` step of
//! every scenario, on the run seed's doubles ([`RunWorld::seeded`]), handed to the caller with what the recorders
//! kept, so each test compares its own part (Template Method: the walk is here, the comparison is the visitor's).
//!
//! Per scenario: one world, the scenario's clock, and setup.php's always-hooked snapshot recorder at `PHP_INT_MAX` on
//! `posts_search`, `posts_where`, `posts_join`, `posts_groupby` and `posts_orderby` (`compat_snapshot_record()`:
//! the piece, and at `posts_where` the query vars, for the step's own query). Per step:
//! - the options, the user, `is_admin()`, the main query, and `exclude_from_search`, as `compat_query_run()` sets
//!   them;
//! - `query( $args )`'s `init()` and arguments, or the `get_posts` method's;
//! - the scenario's filters on the hooks the replay runs, through their Rust twins;
//! - the `hooks-*` recorders (`compat_hook_in()` at `PHP_INT_MIN`, `compat_hook_out()` at `PHP_INT_MAX`) on the
//!   hooks `record_hooks` names;
//! - the recorded comment-feed statements scripted on the wpdb double (every other statement the step ran comes
//!   after `posts_request`).
//!
//! After a step the world goes on as WordPress's would have: Task 6's unconditional
//! `wp_cache_get_last_changed( 'posts' )` (and `'terms'` with a tax query) after `posts_pre_query`, and, for a
//! `compat_mutate` call, the `last_changed` salts its cache cleaning moves.

use std::cell::RefCell;
use std::rc::Rc;

use speedyspec_php_serialize::{PhpValue, from_hook_value, to_hook_value};
use speedyspec_wp_hooks_contracts::{Callback, HookError, HookName, HookValue};
use speedyspec_wp_object_cache_contracts::ObjectCache;
use speedyspec_wp_options_contracts::Options;
use speedyspec_wp_query::php_builtins::{Build, get_posts_to_request};
use speedyspec_wp_query_contracts::{QueryError, QueryState};

use super::Scenario;
use super::parse::{Baselines, TestObject, arg, field, owner, record, remove_helper};
use super::run::{
    Firing, HookEntry, Recorded, RunWorld, Seen, add_run_helper, early_hook, run_arg,
    run_baselines, run_scenarios, statements,
};

/// The 39 hooks a `record_hooks: true` step records (`compat_run_hook_names()`).
pub const HOOK_NAMES: [&str; 39] = [
    "pre_get_posts",
    "wp_allow_query_attachment_by_filename",
    "posts_search",
    "posts_search_orderby",
    "posts_where",
    "posts_join",
    "comment_feed_join",
    "comment_feed_where",
    "comment_feed_groupby",
    "comment_feed_orderby",
    "comment_feed_limits",
    "posts_where_paged",
    "posts_groupby",
    "posts_join_paged",
    "posts_orderby",
    "posts_distinct",
    "post_limits",
    "posts_fields",
    "posts_clauses",
    "posts_selection",
    "posts_where_request",
    "posts_groupby_request",
    "posts_join_request",
    "posts_orderby_request",
    "posts_distinct_request",
    "posts_fields_request",
    "post_limits_request",
    "posts_clauses_request",
    "posts_request",
    "posts_pre_query",
    "split_the_query",
    "posts_request_ids",
    "posts_results",
    "the_preview",
    "the_posts",
    "found_posts_query",
    "found_posts",
    "get_meta_sql",
    "wp_cache_set_last_changed",
];

/// The hooks setup.php's snapshot recorder is on through the request (`compat_run_snapshot_hooks()`).
const SNAPSHOT_HOOKS: [&str; 5] = [
    "posts_search",
    "posts_where",
    "posts_join",
    "posts_groupby",
    "posts_orderby",
];

/// The methods a `Compat_Query_Override` may answer on the path to the request; an override of one with a value
/// changes what RC2 computes there. A null entry only records the call and runs the parent, as does every override of
/// a later method (`generate_cache_key`, `set_found_posts`, `get_posts`'s null).
const EARLY_METHODS: [&str; 9] = [
    "init",
    "parse_query",
    "fill_query_vars",
    "parse_tax_query",
    "parse_search",
    "parse_search_order",
    "parse_orderby",
    "parse_order",
    "set",
];

/// One step the replay ran.
pub struct Ran {
    /// `<scenario> step <i>`.
    pub context: String,
    /// The step's options (`compat_query_run()`'s second argument).
    pub opts: serde_json::Value,
    /// The step's query arguments.
    pub args: PhpValue,
    /// The step's report.
    pub recorded: Recorded,
    /// `get_posts()` through `posts_request`: its locals, or what it threw.
    pub outcome: Result<Build, QueryError>,
    /// The state after it.
    pub state: QueryState,
    /// What the snapshot recorder kept, by name (`search`, `where`, `join`, `groupby`, `orderby`,
    /// `query_vars_at_where`), as setup.php's `compat_snapshots`.
    pub snapshots: Vec<(String, PhpValue)>,
    /// What the `hooks-*` recorders and the reporting helpers kept, in order.
    pub hooks: Vec<HookEntry>,
    /// The scripted comment-feed statements the step never ran.
    pub unrun: Vec<Vec<u8>>,
    /// The statements the step ran that the script lacked, or whose bytes differ, with what it expected there.
    pub mismatched: Vec<super::run::Mismatch>,
}

impl Ran {
    /// A snapshot the recorder kept.
    pub fn snapshot(&self, name: &str) -> Option<&PhpValue> {
        self.snapshots
            .iter()
            .find(|(n, _)| n == name)
            .map(|(_, v)| v)
    }

    /// Whether the step ran the comment feed before the request (L2839): a comment feed that is not singular. A
    /// singular feed's comments come after the posts (Task 6).
    pub fn feed_before_request(&self) -> bool {
        let on = |f: &Option<PhpValue>| f.as_ref() == Some(&PhpValue::Bool(true));
        on(&self.state.flags.is_comment_feed) && !on(&self.state.flags.is_singular)
    }

    /// Whether the step names `name` among its options with a value that is not empty.
    pub fn truth(&self, name: &str) -> bool {
        option_truth(&self.opts, name)
    }
}

/// A step the replay visits.
pub enum Replay {
    /// Not replayed, and why.
    Skipped(&'static str),
    /// Replayed.
    Ran(Box<Ran>),
}

/// Whether `opts` names `name` with a value that is not empty.
fn option_truth(opts: &serde_json::Value, name: &str) -> bool {
    opts.get(name)
        .is_some_and(|v| !speedyspec_php_serialize::semantics::is_empty(&arg(v)))
}

/// Why a recorded step is not replayed, `None` for one that is: a step reusing the previous step's query (its state
/// is the previous run's, Task 6), an override answering an early method (Task 7 replays the subclass), and a MIME
/// type query (`wp_post_mime_type_where()` has only its neutral double).
fn not_replayed(opts: &serde_json::Value, args: &PhpValue) -> Option<&'static str> {
    if opts.get("reuse").is_some_and(|r| r.as_bool() == Some(true)) {
        return Some("reuse");
    }
    if let Some(serde_json::Value::Object(overrides)) = opts.get("override")
        && overrides
            .iter()
            .any(|(method, entry)| EARLY_METHODS.contains(&method.as_str()) && !entry.is_null())
    {
        return Some("override answering an early method");
    }
    let text = speedyspec_php_serialize::semantics::to_php_string(args);
    if field(args, "post_mime_type").is_some() || text.windows(14).any(|w| w == b"post_mime_type") {
        return Some("post_mime_type");
    }
    None
}

/// What a recorder sees of a hook argument: the step's query (the owner) as the object holds it, else the value.
fn seen(object: &TestObject, value: &HookValue) -> Seen {
    if *value == owner() {
        Seen::This(object.state.borrow().clone().map(Box::new))
    } else {
        Seen::Value(from_hook_value(value).expect("a PHP value"))
    }
}

/// `compat_hook_in()` and `compat_hook_out()` on `hook`.
fn add_hook_recorders(world: &RunWorld, hook: &str, open: &Rc<RefCell<Vec<usize>>>) {
    let name = HookName::from(hook);
    let (log, object) = (world.hook_log.clone(), world.parse.object.clone());
    let (open_in, hook_name) = (open.clone(), hook.to_owned());
    world
        .parse
        .hooks
        .add_filter(
            &name,
            Callback::rust("compat_hook_in", move |args: &[HookValue]| {
                let entry = HookEntry::Hook {
                    hook: hook_name.clone(),
                    args: args.iter().map(|a| seen(&object, a)).collect(),
                    returned: None,
                };
                let mut log = log.borrow_mut();
                log.push(entry);
                open_in.borrow_mut().push(log.len() - 1);
                Ok::<HookValue, HookError>(args.first().cloned().unwrap_or(HookValue::Null))
            }),
            &HookValue::Int(i64::MIN),
            6,
        )
        .unwrap();
    let (log, open_out, object) = (
        world.hook_log.clone(),
        open.clone(),
        world.parse.object.clone(),
    );
    world
        .parse
        .hooks
        .add_filter(
            &name,
            Callback::rust("compat_hook_out", move |args: &[HookValue]| {
                let first = args.first().cloned().unwrap_or(HookValue::Null);
                if let Some(index) = open_out.borrow_mut().pop()
                    && let Some(HookEntry::Hook { returned, .. }) = log.borrow_mut().get_mut(index)
                {
                    *returned = Some(seen(&object, &first));
                }
                Ok::<HookValue, HookError>(first)
            }),
            &HookValue::Int(i64::MAX),
            6,
        )
        .unwrap();
}

/// The hooks a step's `record_hooks` names: all 39 for `true`, else the list given.
fn recorded_hooks(opts: &serde_json::Value) -> Vec<String> {
    match opts.get("record_hooks") {
        Some(serde_json::Value::Bool(true)) => HOOK_NAMES.iter().map(|h| (*h).to_owned()).collect(),
        Some(serde_json::Value::Array(hooks)) => hooks
            .iter()
            .map(|h| h.as_str().unwrap().to_owned())
            .collect(),
        _ => Vec::new(),
    }
}

/// setup.php's snapshot recorder on `hook`, keeping into `kept`.
fn add_snapshot_recorder(
    world: &RunWorld,
    hook: &str,
    kept: &Rc<RefCell<Vec<(String, PhpValue)>>>,
) {
    let piece = hook.strip_prefix("posts_").unwrap().to_owned();
    let (kept, object) = (kept.clone(), world.parse.object.clone());
    world
        .parse
        .hooks
        .add_filter(
            &HookName::from(hook),
            Callback::rust("compat_snapshot_record", move |args: &[HookValue]| {
                if args.get(1) == Some(&owner()) {
                    let mut kept = kept.borrow_mut();
                    let value = from_hook_value(&args[0]).expect("a PHP value");
                    put(&mut kept, &piece, value);
                    if piece == "where" {
                        let vars = object
                            .state
                            .borrow()
                            .as_ref()
                            .and_then(|s| s.query_vars.clone())
                            .unwrap_or(PhpValue::Null);
                        put(&mut kept, "query_vars_at_where", vars);
                    }
                }
                Ok::<HookValue, HookError>(args[0].clone())
            }),
            &HookValue::Int(i64::MAX),
            2,
        )
        .unwrap();
}

/// `$snapshots[ $name ] = $value`.
fn put(kept: &mut Vec<(String, PhpValue)>, name: &str, value: PhpValue) {
    match kept.iter_mut().find(|(n, _)| n == name) {
        Some(slot) => slot.1 = value,
        None => kept.push((name.to_owned(), value)),
    }
}

/// Whether the query holds a tax query with clauses (`! empty( $this->tax_query->queries )`).
fn has_tax_queries(state: &QueryState) -> bool {
    match &state.tax_query {
        Some(PhpValue::Object { properties, .. }) => properties
            .iter()
            .find(|(k, _)| *k == speedyspec_php_serialize::PhpKey::Str(b"queries".to_vec()))
            .is_some_and(|(_, v)| !speedyspec_php_serialize::semantics::is_empty(v)),
        _ => false,
    }
}

/// Removes `last_changed` of `group`, so the next read sets it from the clock (a cache cleaning's
/// `wp_cache_set_last_changed()`).
fn move_last_changed(world: &RunWorld, group: &str) {
    world
        .cache
        .delete(
            &to_hook_value(&PhpValue::Str(b"last_changed".to_vec())),
            &to_hook_value(&PhpValue::Str(group.as_bytes().to_vec())),
        )
        .unwrap();
}

/// The recorded comment-feed statements of a step: its comment ID `SELECT`s (with no rows, the recorder reports a
/// count of 0 and no columns).
fn comment_statements(report: &PhpValue) -> Vec<super::run::Statement> {
    statements(report)
        .into_iter()
        .filter(|s| {
            s.sql.starts_with(b"SELECT ") && s.sql.windows(17).any(|w| w == b".comment_ID FROM ")
        })
        .collect()
}

/// Every compat/query-run step, replayed through `posts_request` and handed to `visit` with its world.
pub fn replay_corpus(mut visit: impl FnMut(&Baselines, &Scenario, &RunWorld, Replay)) {
    let scenarios = run_scenarios();
    let baselines = run_baselines(&scenarios);
    for scenario in &scenarios {
        // Every scenario's `clock` is the recorder's frozen base plus one day, the double's own.
        let world = RunWorld::seeded();
        let kept: Rc<RefCell<Vec<(String, PhpValue)>>> = Rc::default();
        for hook in SNAPSHOT_HOOKS {
            add_snapshot_recorder(&world, hook, &kept);
        }
        let seeded = world.registry.post_types.borrow().clone();
        for (i, step) in scenario.steps.iter().enumerate() {
            if let Some(clock) = step.get("clock").and_then(|c| c.as_i64()) {
                world.clock.now.set(clock);
            }
            match step["call"].as_str() {
                Some("compat_query_run") => {}
                Some("compat_mutate") => {
                    // clean_comment_cache(), clean_post_cache() and clean_term_cache() move their salts.
                    for group in ["comment", "posts", "terms"] {
                        move_last_changed(&world, group);
                    }
                    continue;
                }
                _ => continue,
            }
            let none = serde_json::json!({});
            let opts = step["args"].get(1).unwrap_or(&none).clone();
            // compat_run_options(): update_option() persists for the scenario, null deletes.
            if let Some(serde_json::Value::Object(options)) = opts.get("options") {
                for (name, value) in options {
                    match run_arg(value) {
                        PhpValue::Null => {
                            world.parse.options.delete_option(name).unwrap();
                        }
                        PhpValue::Array(items) => world
                            .parse
                            .options
                            .force(name, to_hook_value(&PhpValue::Array(items))),
                        other => world.parse.options.force(
                            name,
                            HookValue::Bytes(speedyspec_php_serialize::semantics::to_php_string(
                                &other,
                            )),
                        ),
                    }
                }
            }
            let args = run_arg(&step["args"][0]);
            let recorded = Recorded::new(&baselines, record(&scenario.recorded[i]["returned"]));
            if let Some(reason) = not_replayed(&opts, &args) {
                visit(&baselines, scenario, &world, Replay::Skipped(reason));
                continue;
            }
            world
                .users
                .current
                .set(opts.get("user").map_or(0, |u| u.as_i64().unwrap()));
            world.parse.request.admin.set(option_truth(&opts, "admin"));
            world.parse.request.main.set(option_truth(&opts, "main"));
            let mut types = seeded.clone();
            if let Some(flag) = opts.get("exclude_from_search") {
                let flag =
                    PhpValue::Bool(!speedyspec_php_serialize::semantics::is_empty(&arg(flag)));
                for t in &mut types {
                    t.set("exclude_from_search", flag.clone());
                }
            }
            *world.registry.post_types.borrow_mut() = types;

            // `query( $args )`'s `init()` and arguments, or the get_posts method's (a fresh query given them).
            let mut state = super::replay::state_from(&baselines.props);
            if opts.get("method").and_then(|m| m.as_str()) != Some("get_posts") {
                speedyspec_wp_query_contracts::QueryParser::init(world.runner.parser(), &mut state);
            }
            let parsed = world
                .runner
                .parser()
                .ports()
                .formatting
                .parse_args(&args)
                .unwrap();
            state.query = Some(parsed.clone());
            state.query_vars = Some(parsed);

            // The scenario's filters on the hooks the replay runs, through their Rust twins.
            let mut hooked: Vec<(String, String, i64)> = Vec::new();
            let mut untwinned = false;
            for filter in opts
                .get("filters")
                .and_then(|f| f.as_array())
                .into_iter()
                .flatten()
            {
                let (hook, helper) = (filter[0].as_str().unwrap(), filter[1].as_str().unwrap());
                let (priority, accepted) =
                    (filter[2].as_i64().unwrap(), filter[3].as_i64().unwrap_or(1));
                if early_hook(hook) == Firing::Late {
                    continue;
                }
                if add_run_helper(
                    &world,
                    hook,
                    helper,
                    priority,
                    accepted,
                    option_truth(&opts, "global"),
                ) {
                    hooked.push((hook.to_owned(), helper.to_owned(), priority));
                } else {
                    untwinned = true;
                }
            }
            let unhook = |hooked: &[(String, String, i64)]| {
                for (hook, helper, priority) in hooked {
                    remove_helper(&world.parse.hooks, hook, helper, *priority);
                }
            };
            if untwinned {
                unhook(&hooked);
                visit(
                    &baselines,
                    scenario,
                    &world,
                    Replay::Skipped("filter without a Rust twin"),
                );
                continue;
            }
            let recorders = recorded_hooks(&opts);
            let open: Rc<RefCell<Vec<usize>>> = Rc::default();
            for hook in &recorders {
                add_hook_recorders(&world, hook, &open);
            }
            world.hook_log.borrow_mut().clear();
            kept.borrow_mut().clear();
            world.wpdb.expect(comment_statements(&recorded.report));
            *world.wpdb.mismatched.borrow_mut() = Some(Vec::new());

            let this = world.runner.native(owner()).exposed(&*world.parse.object);
            let outcome = get_posts_to_request(&world.runner, &this, &mut state);

            for hook in &recorders {
                remove_helper(&world.parse.hooks, hook, "compat_hook_in", i64::MIN);
                remove_helper(&world.parse.hooks, hook, "compat_hook_out", i64::MAX);
            }
            unhook(&hooked);
            let unrun = world.wpdb.left();
            world.wpdb.expect(Vec::new());
            let mismatched = world
                .wpdb
                .mismatched
                .borrow_mut()
                .take()
                .unwrap_or_default();
            if outcome.is_ok() {
                // Task 6's `wp_cache_get_last_changed( 'posts' )` (and `'terms'`), after `posts_pre_query`.
                let cache = world.runner.query_cache();
                cache.get_last_changed("posts").unwrap();
                if has_tax_queries(&state) {
                    cache.get_last_changed("terms").unwrap();
                }
            }
            let ran = Ran {
                context: format!("{} step {i}", scenario.name),
                opts,
                args,
                recorded,
                outcome,
                state,
                snapshots: kept.borrow().clone(),
                hooks: world.hook_log.borrow().clone(),
                unrun,
                mismatched,
            };
            visit(&baselines, scenario, &world, Replay::Ran(Box::new(ran)));
        }
    }
}

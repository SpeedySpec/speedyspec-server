//! The compat/query-run replay of `get_posts()`, whole: every `compat_query_run` step of every scenario, on the run
//! seed's doubles ([`RunWorld::seeded`]), handed to the caller with what the recorders kept, so each test compares
//! its own part (Template Method: the walk is here, the comparison is the visitor's).
//!
//! Per scenario: one world, the scenario's clock, and setup.php's always-hooked snapshot recorders: at `PHP_INT_MAX`
//! on `posts_search`, `posts_where`, `posts_join`, `posts_groupby` and `posts_orderby` (`compat_snapshot_record()`:
//! the piece, and at `posts_where` the query vars), and at `PHP_INT_MIN` on `posts_pre_query` (`$q->request`), each
//! for the step's own query. Per step:
//! - the options, the user, `is_admin()`, the main query, `wp_using_ext_object_cache()` and `exclude_from_search`,
//!   as `compat_query_run()` sets them;
//! - the query: a fresh one, or the previous step's (`reuse`), its state kept between the steps;
//! - `$q->query( $args )`, or the `get_posts` method's `$q->query = wp_parse_args( $args )`, `$q->query_vars =
//!   $q->query`, `$q->get_posts()`;
//! - an override answering `generate_cache_key()` through a `$this` that answers it ([`Answering`]);
//! - the scenario's filters through their Rust twins;
//! - the `hooks-*` recorders (`compat_hook_in()` at `PHP_INT_MIN`, `compat_hook_out()` at `PHP_INT_MAX`) on the
//!   hooks `record_hooks` names, a hook given another query (the stickies' nested one) kept as its name only;
//! - every recorded statement scripted on the wpdb double: `get_posts()`'s own must run, byte for byte, in order;
//!   the ports' (their cache priming, the options, users and terms the parse reads) are passed over and counted.
//!
//! Between the steps the world changes as WordPress's would: a `compat_mutate` call moves exactly the `last_changed`
//! salts its cache cleaning moves, deletes the keys `clean_post_cache()` deletes, and changes the seed's posts and
//! the sticky posts as it does; a `wp_cache_delete` call deletes its key.

use std::cell::RefCell;
use std::rc::Rc;

use speedyspec_php_serialize::{PhpKey, PhpValue, from_hook_value, to_hook_value};
use speedyspec_wp_hooks_contracts::{Callback, HookError, HookName, HookValue};
use speedyspec_wp_object_cache_contracts::ObjectCache;
use speedyspec_wp_options_contracts::Options;
use speedyspec_wp_query::{NativeQuery, QueryRunnerApi, QueryThis, VarsRef};
use speedyspec_wp_query_contracts::{QueryError, QueryState};

use super::Scenario;
use super::parse::{Baselines, TestObject, arg, field, owner, record, remove_helper};
use super::run::{
    HookEntry, Recorded, RunWorld, Seen, add_run_helper, other_owner, resolve_digests, run_arg,
    run_baselines, run_scenarios, statements,
};
use super::run_site::PortCall;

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

/// The hooks setup.php's snapshot recorder is on at `PHP_INT_MAX` through the request
/// (`compat_run_snapshot_hooks()`).
const SNAPSHOT_HOOKS: [&str; 5] = [
    "posts_search",
    "posts_where",
    "posts_join",
    "posts_groupby",
    "posts_orderby",
];

/// The methods a `Compat_Query_Override` may answer on the path to the request; an override of one with a value
/// changes what RC2 computes there (Task 7's subclass dispatch replays them). A null entry only records the call
/// and runs the parent.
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
    /// `query()`'s (or `get_posts()`'s) answer, or what it threw.
    pub outcome: Result<PhpValue, QueryError>,
    /// The state after it.
    pub state: QueryState,
    /// What the snapshot recorders kept, by name (`search`, `where`, `join`, `groupby`, `orderby`,
    /// `query_vars_at_where`, `request_at_pre_query`), as setup.php's `compat_snapshots`.
    pub snapshots: Vec<(String, PhpValue)>,
    /// What the `hooks-*` recorders and the reporting helpers kept, in order.
    pub hooks: Vec<HookEntry>,
    /// The scripted statements of `get_posts()`'s own that the step never ran.
    pub unrun: Vec<Vec<u8>>,
    /// The statements the step ran that the script lacked, or whose bytes differ, with what it expected there.
    pub mismatched: Vec<super::run::Mismatch>,
    /// The statements the step ran through wpdb (its own, and the stickies' nested query's), in order.
    pub statements_ran: Vec<Vec<u8>>,
    /// The statements it ran.
    pub ran: usize,
    /// Whether the step's `get_posts()` called `$this->generate_cache_key()`.
    pub generated: bool,
    /// The recorded statements that were the ports', which the doubles stand for.
    pub ported: usize,
    /// What `get_posts()` asked of the posts seam, in order, each with the number of statements run before it.
    pub calls: Vec<(usize, PortCall)>,
    /// The meta capabilities `get_posts()` checked (`current_user_can( $cap, $id )`), in order.
    pub checks: Vec<(String, Vec<PhpValue>)>,
    /// The key an answering `generate_cache_key()` override gave.
    pub answered_key: Option<Vec<u8>>,
    /// The arguments of each stickies' nested `get_posts()` the step ran.
    pub nested: Vec<PhpValue>,
}

impl Ran {
    /// A snapshot the recorder kept.
    pub fn snapshot(&self, name: &str) -> Option<&PhpValue> {
        self.snapshots
            .iter()
            .find(|(n, _)| n == name)
            .map(|(_, v)| v)
    }

    /// Whether the step ran the comment feed before the request (L2839): a comment feed that is not singular.
    pub fn feed_before_request(&self) -> bool {
        on(&self.state.flags.is_comment_feed) && !on(&self.state.flags.is_singular)
    }

    /// Whether the step is a singular comment feed (L3555).
    pub fn singular_feed(&self) -> bool {
        on(&self.state.flags.is_comment_feed) && on(&self.state.flags.is_singular)
    }

    /// Whether the step names `name` among its options with a value that is not empty.
    pub fn truth(&self, name: &str) -> bool {
        option_truth(&self.opts, name)
    }
}

/// A flag's truth.
fn on(flag: &Option<PhpValue>) -> bool {
    flag.as_ref() == Some(&PhpValue::Bool(true))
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

/// Why a recorded step is not replayed, `None` for one that is: an override answering an early method (Task 7
/// replays the subclass), and a MIME type query (`wp_post_mime_type_where()` has only its neutral double).
fn not_replayed(opts: &serde_json::Value, args: &PhpValue) -> Option<&'static str> {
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

/// The answer an override gives for `method` (`["answer", value]`), where it gives one.
fn override_answer(opts: &serde_json::Value, method: &str) -> Option<PhpValue> {
    let entry = opts.get("override")?.get(method)?;
    let pair = entry.as_array()?;
    (pair.len() == 2 && pair[0].as_str() == Some("answer")).then(|| run_arg(&pair[1]))
}

/// What a recorder sees of a hook argument: the step's query (the owner) as the object holds it, else the value.
fn seen(object: &TestObject, value: &HookValue) -> Seen {
    if *value == owner() {
        Seen::This(object.state.borrow().clone().map(Box::new))
    } else {
        Seen::Value(from_hook_value(value).expect("a PHP value"))
    }
}

/// `compat_hook_in()` and `compat_hook_out()` on `hook`: a hook given another query (the stickies' nested one) is
/// kept as its name only, with no answer.
fn add_hook_recorders(world: &RunWorld, hook: &str, open: &Rc<RefCell<Vec<Option<usize>>>>) {
    let name = HookName::from(hook);
    let (log, object) = (world.hook_log.clone(), world.parse.object.clone());
    let (open_in, hook_name) = (open.clone(), hook.to_owned());
    world
        .parse
        .hooks
        .add_filter(
            &name,
            Callback::rust("compat_hook_in", move |args: &[HookValue]| {
                let first = args.first().cloned().unwrap_or(HookValue::Null);
                let mut log = log.borrow_mut();
                if args.contains(&other_owner()) {
                    log.push(HookEntry::Other(hook_name.clone()));
                    open_in.borrow_mut().push(None);
                    return Ok::<HookValue, HookError>(first);
                }
                log.push(HookEntry::Hook {
                    hook: hook_name.clone(),
                    args: args.iter().map(|a| seen(&object, a)).collect(),
                    returned: None,
                });
                open_in.borrow_mut().push(Some(log.len() - 1));
                Ok(first)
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
                if let Some(Some(index)) = open_out.borrow_mut().pop()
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

/// setup.php's snapshot recorder on `hook` at `PHP_INT_MAX`, keeping into `kept`.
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

/// setup.php's `compat_snapshot_pre_query()` (`PHP_INT_MIN` on `posts_pre_query`): `$q->request` of the step's
/// query, which `posts_request` has already filtered.
fn add_pre_query_recorder(world: &RunWorld, kept: &Rc<RefCell<Vec<(String, PhpValue)>>>) {
    let (kept, object) = (kept.clone(), world.parse.object.clone());
    world
        .parse
        .hooks
        .add_filter(
            &HookName::from("posts_pre_query"),
            Callback::rust("compat_snapshot_pre_query", move |args: &[HookValue]| {
                if args.get(1) == Some(&owner()) {
                    let request = object
                        .state
                        .borrow()
                        .as_ref()
                        .and_then(|s| s.request.clone())
                        .unwrap_or(PhpValue::Null);
                    put(&mut kept.borrow_mut(), "request_at_pre_query", request);
                }
                Ok::<HookValue, HookError>(args[0].clone())
            }),
            &HookValue::Int(i64::MIN),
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

/// A `compat_mutate` call as WordPress makes it, in the world: the `last_changed` salts its cache cleaning moves (in
/// order: `clean_post_cache()` moves `terms` through `clean_object_term_cache()` before `posts`), the keys
/// `clean_post_cache()` deletes, the seed's posts it changes or deletes, and `update_option( 'sticky_posts' )`. A meta
/// or term-relationship removal that answered false moved nothing.
fn mutate(world: &RunWorld, op: &str, args: &PhpValue, returned: &PhpValue) {
    let argument = |i: i64| match args {
        PhpValue::Array(items) => items
            .iter()
            .find(|(k, _)| *k == PhpKey::Int(i))
            .map_or(PhpValue::Null, |(_, v)| v.clone()),
        _ => PhpValue::Null,
    };
    let changed = !speedyspec_php_serialize::semantics::is_empty(returned);
    let clean_post = |id: i64| {
        let posts = to_hook_value(&PhpValue::Str(b"posts".to_vec()));
        for key in [id.to_string(), format!("post_parent:{id}")] {
            world
                .cache
                .delete(&to_hook_value(&PhpValue::Str(key.into_bytes())), &posts)
                .unwrap();
        }
    };
    let moved: &[&str] = match op {
        "posts_last_changed" => &["posts"],
        "terms_last_changed" => &["terms"],
        "comments_last_changed" => &["comment"],
        "update_post_meta" | "add_post_meta" | "delete_post_meta" if changed => &["posts"],
        "update_post_meta" | "add_post_meta" | "delete_post_meta" => &[],
        "set_object_terms" | "insert_term" | "delete_term" => &["terms"],
        "remove_object_terms" if changed => &["terms"],
        "remove_object_terms" => &[],
        "update_post" => {
            let id = speedyspec_php_serialize::semantics::to_php_int(&argument(0));
            if let PhpValue::Array(fields) = argument(1) {
                for (k, v) in fields {
                    let PhpKey::Str(name) = k else { continue };
                    let name = String::from_utf8(name).unwrap();
                    let v = match name.as_str() {
                        "post_parent" => {
                            PhpValue::Int(speedyspec_php_serialize::semantics::to_php_int(&v))
                        }
                        _ => v,
                    };
                    world.posts.changed.borrow_mut().push((id, name, v));
                }
            }
            clean_post(id);
            &["terms", "posts"]
        }
        "delete_post" => {
            let id = speedyspec_php_serialize::semantics::to_php_int(&argument(0));
            world.posts.deleted.borrow_mut().push(id);
            clean_post(id);
            &["terms", "posts"]
        }
        "insert_comment" | "delete_comment" => &["comment"],
        "sticky" => {
            world
                .parse
                .options
                .force("sticky_posts", to_hook_value(&argument(0)));
            &[]
        }
        other => panic!("compat_mutate does not know {other}"),
    };
    for group in moved {
        speedyspec_wp_query::php_builtins::query_cache(&world.runner)
            .set_last_changed(group)
            .unwrap();
    }
}

/// The recorded `returned` of a non-query step.
fn returned_of(recorded: &serde_json::Value) -> PhpValue {
    field(&record(&recorded["returned"]), "returned")
        .cloned()
        .unwrap_or(PhpValue::Null)
}

/// Every compat/query-run step, replayed whole and handed to `visit` with its world.
pub fn replay_corpus(mut visit: impl FnMut(&Baselines, &Scenario, &RunWorld, Replay)) {
    let scenarios = run_scenarios();
    let baselines = run_baselines(&scenarios);
    for scenario in &scenarios {
        // Every scenario's `clock` is the recorder's frozen base plus one day, the double's own.
        let world = RunWorld::seeded();
        *world.nested.fresh.borrow_mut() = Some(super::replay::state_from(&baselines.props));
        let kept: Rc<RefCell<Vec<(String, PhpValue)>>> = Rc::default();
        for hook in SNAPSHOT_HOOKS {
            add_snapshot_recorder(&world, hook, &kept);
        }
        add_pre_query_recorder(&world, &kept);
        let seeded = world.registry.post_types.borrow().clone();
        // The query a `reuse` step runs on: the previous step's, where it was replayed.
        let mut last: Option<QueryState> = None;
        for (i, step) in scenario.steps.iter().enumerate() {
            if let Some(clock) = step.get("clock").and_then(|c| c.as_i64()) {
                world.clock.now.set(clock);
            }
            match step["call"].as_str() {
                Some("compat_query_run") => {}
                Some("compat_mutate") => {
                    let args = run_arg(&step["args"][1]);
                    let returned = returned_of(&scenario.recorded[i]);
                    mutate(&world, step["args"][0].as_str().unwrap(), &args, &returned);
                    continue;
                }
                Some("wp_cache_delete") => {
                    world
                        .cache
                        .delete(
                            &to_hook_value(&run_arg(&step["args"][0])),
                            &to_hook_value(&run_arg(&step["args"][1])),
                        )
                        .unwrap();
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
            let reuse = opts.get("reuse").is_some_and(|r| r.as_bool() == Some(true));
            let previous = last.take();
            if let Some(reason) = not_replayed(&opts, &args) {
                visit(&baselines, scenario, &world, Replay::Skipped(reason));
                continue;
            }
            if reuse && previous.is_none() {
                visit(
                    &baselines,
                    scenario,
                    &world,
                    Replay::Skipped("reuse of a step not replayed"),
                );
                continue;
            }
            world
                .users
                .current
                .set(opts.get("user").map_or(0, |u| u.as_i64().unwrap()));
            world.parse.request.admin.set(option_truth(&opts, "admin"));
            world.parse.request.main.set(option_truth(&opts, "main"));
            world
                .parse
                .request
                .ext_object_cache
                .set(option_truth(&opts, "ext_object_cache"));
            let mut types = seeded.clone();
            if let Some(flag) = opts.get("exclude_from_search") {
                let flag =
                    PhpValue::Bool(!speedyspec_php_serialize::semantics::is_empty(&arg(flag)));
                for t in &mut types {
                    t.set("exclude_from_search", flag.clone());
                }
            }
            *world.registry.post_types.borrow_mut() = types;

            let mut state = match previous {
                Some(state) if reuse => state,
                _ => super::replay::state_from(&baselines.props),
            };

            // The scenario's filters, through their Rust twins.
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
            let open: Rc<RefCell<Vec<Option<usize>>>> = Rc::default();
            for hook in &recorders {
                add_hook_recorders(&world, hook, &open);
            }
            world.hook_log.borrow_mut().clear();
            world.notices.raised.borrow_mut().clear();
            world.posts.calls.borrow_mut().clear();
            world.users.checks.borrow_mut().clear();
            world.wpdb.count.set(0);
            world.nested.calls.borrow_mut().clear();
            kept.borrow_mut().clear();
            world
                .wpdb
                .expect(resolve_digests(statements(&recorded.report), &recorded));
            world.wpdb.ran.borrow_mut().clear();
            world.wpdb.ports.set(0);
            *world.wpdb.mismatched.borrow_mut() = Some(Vec::new());

            let answered_key = override_answer(&opts, "generate_cache_key")
                .map(|key| speedyspec_php_serialize::semantics::to_php_string(&key));
            let native = world.runner.native(owner()).exposed(&*world.parse.object);
            let this = Answering {
                inner: native,
                runner: &world.runner,
                key: answered_key.clone(),
                generated: std::cell::Cell::new(false),
            };
            let outcome = if opts.get("method").and_then(|m| m.as_str()) == Some("get_posts") {
                let parsed = world
                    .runner
                    .parser()
                    .ports()
                    .formatting
                    .parse_args(&args)
                    .unwrap();
                state.query = Some(parsed.clone());
                state.query_vars = Some(parsed);
                this.get_posts(&mut state)
            } else {
                world.runner.query_with(&this, &mut state, &args)
            };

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
            last = Some(state.clone());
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
                statements_ran: world.wpdb.ran.borrow().clone(),
                ran: world.wpdb.ran.borrow().len(),
                generated: this.generated.get(),
                ported: world.wpdb.ports.get(),
                calls: world.posts.calls.borrow().clone(),
                checks: world.users.checks.borrow().clone(),
                answered_key,
                nested: world.nested.calls.borrow().clone(),
            };
            visit(&baselines, scenario, &world, Replay::Ran(Box::new(ran)));
        }
    }
}

/// The `$this` of a `Compat_Query_Override` whose `generate_cache_key()` answers (`["answer", key]`): every other
/// step WordPress's own, through [`NativeQuery`]; `get_posts()` runs its body with this `$this`, so its
/// `$this->generate_cache_key()` reaches the override.
pub struct Answering<'a> {
    pub inner: NativeQuery<'a>,
    pub runner: &'a QueryRunnerApi,
    pub key: Option<Vec<u8>>,
    /// Whether `generate_cache_key()` was called.
    pub generated: std::cell::Cell<bool>,
}

impl QueryThis for Answering<'_> {
    fn owner(&self) -> HookValue {
        self.inner.owner()
    }

    fn before_hook(&self, state: &QueryState, given: Option<&PhpValue>) -> Result<(), QueryError> {
        self.inner.before_hook(state, given)
    }

    fn after_hook(
        &self,
        state: &mut QueryState,
        given: Option<&mut PhpValue>,
    ) -> Result<(), QueryError> {
        self.inner.after_hook(state, given)
    }

    /// Decision 4's boundary, as the PHP binding crosses it: the state written to the object before a port call
    /// that may run a callback (a `gettext` reader of the global query), and read back after.
    fn lend_state(&self, state: &mut QueryState) {
        self.inner.before_hook(state, None).unwrap();
    }

    fn reclaim_state(&self, state: &mut QueryState) -> Result<(), QueryError> {
        self.inner.after_hook(state, None)
    }

    fn init(&self, state: &mut QueryState) -> Result<(), QueryError> {
        self.inner.init(state)
    }

    fn fill_query_vars(
        &self,
        state: &mut QueryState,
        query_vars: &PhpValue,
    ) -> Result<PhpValue, QueryError> {
        self.inner.fill_query_vars(state, query_vars)
    }

    fn parse_tax_query(&self, state: &mut QueryState, vars: VarsRef<'_>) -> Result<(), QueryError> {
        self.inner.parse_tax_query(state, vars)
    }

    fn is_main_query(&self, state: &mut QueryState) -> Result<bool, QueryError> {
        self.inner.is_main_query(state)
    }

    fn set_404(&self, state: &mut QueryState) -> Result<(), QueryError> {
        self.inner.set_404(state)
    }

    fn get(
        &self,
        state: &mut QueryState,
        query_var: &PhpValue,
        default_value: Option<&PhpValue>,
    ) -> Result<PhpValue, QueryError> {
        self.inner.get(state, query_var, default_value)
    }

    fn parse_search_terms(
        &self,
        state: &mut QueryState,
        terms: &PhpValue,
    ) -> Result<PhpValue, QueryError> {
        self.inner.parse_search_terms(state, terms)
    }

    fn get_search_stopwords(&self, state: &mut QueryState) -> Result<PhpValue, QueryError> {
        self.inner.get_search_stopwords(state)
    }

    fn parse_query(
        &self,
        state: &mut QueryState,
        query: Option<&PhpValue>,
    ) -> Result<(), QueryError> {
        self.inner.parse_query(state, query)
    }

    fn get_queried_object(&self, state: &mut QueryState) -> Result<PhpValue, QueryError> {
        self.inner.get_queried_object(state)
    }

    fn meta_clauses(&self, state: &mut QueryState) -> Result<PhpValue, QueryError> {
        self.inner.meta_clauses(state)
    }

    fn tax_queries(&self, state: &mut QueryState) -> Result<PhpValue, QueryError> {
        self.inner.tax_queries(state)
    }

    fn tax_queried_terms(&self, state: &mut QueryState) -> Result<PhpValue, QueryError> {
        self.inner.tax_queried_terms(state)
    }

    fn get_posts(&self, state: &mut QueryState) -> Result<PhpValue, QueryError> {
        self.runner.get_posts_with(self, state)
    }

    fn parse_search(
        &self,
        state: &mut QueryState,
        vars: VarsRef<'_>,
    ) -> Result<Vec<u8>, QueryError> {
        self.inner.parse_search(state, vars)
    }

    fn parse_search_order(
        &self,
        state: &mut QueryState,
        vars: VarsRef<'_>,
    ) -> Result<Vec<u8>, QueryError> {
        self.inner.parse_search_order(state, vars)
    }

    fn parse_orderby(
        &self,
        state: &mut QueryState,
        orderby: &PhpValue,
    ) -> Result<Option<Vec<u8>>, QueryError> {
        self.inner.parse_orderby(state, orderby)
    }

    fn parse_order(
        &self,
        state: &mut QueryState,
        order: &PhpValue,
    ) -> Result<PhpValue, QueryError> {
        self.inner.parse_order(state, order)
    }

    fn set(
        &self,
        state: &mut QueryState,
        query_var: &PhpValue,
        value: PhpValue,
    ) -> Result<(), QueryError> {
        self.inner.set(state, query_var, value)
    }

    fn generate_cache_key(
        &self,
        state: &mut QueryState,
        args: &PhpValue,
        sql: &[u8],
    ) -> Result<Vec<u8>, QueryError> {
        self.generated.set(true);
        match &self.key {
            Some(key) => Ok(key.clone()),
            None => self.inner.generate_cache_key(state, args, sql),
        }
    }

    fn new_meta_query(&self, state: &mut QueryState, vars: &PhpValue) -> Result<(), QueryError> {
        self.inner.new_meta_query(state, vars)
    }

    fn meta_sql(&self, state: &mut QueryState, table: &[u8]) -> Result<PhpValue, QueryError> {
        self.inner.meta_sql(state, table)
    }

    fn meta_queries(&self, state: &mut QueryState) -> Result<PhpValue, QueryError> {
        self.inner.meta_queries(state)
    }

    fn new_date_query(&self, args: &PhpValue) -> Result<PhpValue, QueryError> {
        self.inner.new_date_query(args)
    }

    fn date_sql(&self, date_query: &PhpValue) -> Result<Vec<u8>, QueryError> {
        self.inner.date_sql(date_query)
    }

    fn tax_sql(&self, state: &mut QueryState) -> Result<PhpValue, QueryError> {
        self.inner.tax_sql(state)
    }
}

//! The compat/query-loop replay: every call of every `compat_loop` step, run in Rust on [`CursorWorld`] and compared
//! with what RC2 reported after it (Template Method: the walk is here; each test asserts its own group).
//!
//! Each call starts from what the recording holds before it, so a difference stays with the call that made it:
//! - the query's state, rebuilt from the last report of it (`compat_run_state()`'s diff, `=previous` resolved in the
//!   order setup.php updated it: each hook's query, then the step's query, then `$wp_the_query`) and its cursor line
//!   (`current_post`, `in_the_loop`, `before_loop`, `post`, `current_comment`, `comment`); what neither carries (the
//!   tax query, the queried object) is the Rust state's own, the tax query rebuilt by `parse_tax_query()` from the
//!   recorded vars when the step makes a new query;
//! - a new query's state before its first call is that first report's, with the cursor `query()` leaves (`-1`,
//!   outside the loop, `post` the first post);
//! - the globals, from the last globals line (`$wp_query` and `$wp_the_query` as the step sets them).
//!
//! After the call it compares the answer (or what it threw), the cursor, the state, `$wp_the_query`'s when it is
//! another query, the globals, the hooks the recorders saw (each query argument with its cursor and state at that
//! moment) and the notices. The statements are the ports' (priming, users, options), which the doubles stand for:
//! they are counted, not run. PHP's own warnings are the `engine-warnings-and-deprecations` break.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::Rc;

use speedyspec_php_serialize::{PhpKey, PhpValue, to_hook_value};
use speedyspec_wp_hooks_contracts::{Callback, HookError, HookName, HookValue};
use speedyspec_wp_query::{QueryExposure, VarsRef};
use speedyspec_wp_query_contracts::{Globals, PostData, QueryError, QueryState};

use super::Scenario;
use super::cursor::php;
use super::loop_site::{CursorWorld, LoopPosts, object, prop, wp_post_from, wp_user};
use super::parse::{Baselines, arg, entries, field, record, set_prop, slots};
use super::run::{expanded, run_baselines, run_scenarios};
use super::{list, php_key, s, scenarios};

/// The group a call is counted under, as the four replay tests split them.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Group {
    /// The post loop, and the steps that only change the query or the globals.
    Loop,
    /// `setup_postdata()`, `generate_postdata()`, `reset_postdata()` and their functions.
    Postdata,
    /// The conditionals, `get()` and `get_queried_object()`.
    Conditionals,
    /// The comment loop.
    Comments,
}

/// One recorded call, replayed or not.
pub struct CallCheck {
    /// `<scenario> step <i> call <j> <op>`.
    pub context: String,
    pub group: Group,
    /// `Err(reason)` where the call is not replayed; else what differs from the recording (nothing when it
    /// matches).
    pub outcome: Result<Vec<String>, &'static str>,
    /// The recorded statements the call made through the ports.
    pub statements: usize,
}

/// The run's state names `compat_run_state()` reports, beside the flags and `query_vars`.
pub const RUN_NAMES: [&str; 11] = [
    "posts",
    "post",
    "post_count",
    "found_posts",
    "max_num_pages",
    "comments",
    "comment_count",
    "request",
    "query_cache_key",
    "query_vars_changed",
    "query_vars_hash",
];

/// The globals a report lists, in its order.
const GLOBALS: [&str; 13] = [
    "post",
    "id",
    "authordata",
    "currentday",
    "currentmonth",
    "page",
    "pages",
    "multipage",
    "more",
    "numpages",
    "comment",
    "wp_query",
    "wp_the_query",
];

/// `WP_Query`'s public properties, which a call from outside the class reads and writes directly.
const PUBLIC: [&str; 22] = [
    "query",
    "query_vars",
    "tax_query",
    "meta_query",
    "date_query",
    "queried_object",
    "queried_object_id",
    "request",
    "posts",
    "post_count",
    "current_post",
    "before_loop",
    "in_the_loop",
    "post",
    "comments",
    "comment_count",
    "current_comment",
    "comment",
    "found_posts",
    "max_num_pages",
    "max_num_comment_pages",
    "thumbnails_cached",
];

/// The marker a query is held by in the globals and given to the hooks as: `"q"` (the step's) or `"main"`.
pub fn marker(which: &str) -> PhpValue {
    object("WP_Query", vec![("compat_which", s(which))])
}

/// Which query a value is, by its marker.
fn which_of(value: &PhpValue) -> Option<String> {
    match value {
        PhpValue::Object { class, .. } if class == "WP_Query" => {
            match prop(value, "compat_which") {
                PhpValue::Str(w) => Some(String::from_utf8_lossy(&w).into_owned()),
                _ => None,
            }
        }
        _ => None,
    }
}

/// The text of a string.
fn text(value: &PhpValue) -> String {
    String::from_utf8_lossy(&speedyspec_php_serialize::semantics::to_php_string(value)).into_owned()
}

/// A value as readable text for a difference.
pub fn show(value: &PhpValue) -> String {
    match value {
        PhpValue::Str(b) => format!("{:?}", String::from_utf8_lossy(b)),
        PhpValue::Array(items) => format!(
            "[{}]",
            items
                .iter()
                .map(|(k, v)| match k {
                    PhpKey::Int(i) => format!("{i} => {}", show(v)),
                    PhpKey::Str(n) => format!("{:?} => {}", String::from_utf8_lossy(n), show(v)),
                })
                .collect::<Vec<_>>()
                .join(", ")
        ),
        PhpValue::Object { class, properties } => {
            format!("{class}{}", show(&PhpValue::Array(properties.clone())))
        }
        other => format!("{other:?}"),
    }
}

/// An optional value as readable text.
fn show_opt(value: &Option<PhpValue>) -> String {
    value.as_ref().map_or("(unset)".into(), show)
}

// ---- the compact encoding ----

/// `compat_plain()` (query-run's): a `WP_Post` or `WP_Comment` as `"<class>:<id>"`, a `WP_Tax_Query` its class,
/// queries, relation and queried terms, a query its class, any other object its class and properties.
fn compat_plain(value: &PhpValue) -> PhpValue {
    match value {
        PhpValue::Array(items) => PhpValue::Array(
            items
                .iter()
                .map(|(k, v)| (k.clone(), compat_plain(v)))
                .collect(),
        ),
        PhpValue::Object { class, .. } if class == "WP_Post" => {
            s(&format!("WP_Post:{}", text(&prop(value, "ID"))))
        }
        PhpValue::Object { class, .. } if class == "WP_Comment" => {
            s(&format!("WP_Comment:{}", text(&prop(value, "comment_ID"))))
        }
        PhpValue::Object { class, .. } if class == "WP_Query" => {
            super::assoc(vec![("class", s("WP_Query"))])
        }
        PhpValue::Object { class, properties } => super::assoc(vec![
            ("class", s(class)),
            (
                "props",
                PhpValue::Array(
                    properties
                        .iter()
                        .map(|(k, v)| (k.clone(), compat_plain(v)))
                        .collect(),
                ),
            ),
        ]),
        other => other.clone(),
    }
}

/// `compat_run_posts()`: a non-empty list of `WP_Post`s (or `WP_Comment`s) as `"<class>:<ids>"`, else each entry as
/// `compat_plain()` reports it.
fn run_posts(value: &PhpValue) -> PhpValue {
    let PhpValue::Array(items) = value else {
        return compat_plain(value);
    };
    let is_list = items
        .iter()
        .enumerate()
        .all(|(i, (k, _))| *k == PhpKey::Int(i as i64));
    if !items.is_empty() && is_list {
        for (class, id) in [("WP_Post", "ID"), ("WP_Comment", "comment_ID")] {
            if items
                .iter()
                .all(|(_, v)| matches!(v, PhpValue::Object { class: c, .. } if c == class))
            {
                let ids: Vec<String> = items.iter().map(|(_, v)| text(&prop(v, id))).collect();
                return s(&format!("{class}:{}", ids.join(",")));
            }
        }
    }
    PhpValue::Array(
        items
            .iter()
            .map(|(k, v)| (k.clone(), compat_plain(v)))
            .collect(),
    )
}

/// `compat_base_plain()`: `"<class>:<id>"` for posts, users, comments and terms, `"WP_Post_Type:<name>"`, a query as
/// `"q"` or `"main"`, a list of posts as `compat_run_posts()` reports it, arrays entry by entry, anything else as
/// `compat_plain()`.
pub fn base_plain(value: &PhpValue) -> PhpValue {
    if let Some(which) = which_of(value) {
        return s(&which);
    }
    match value {
        PhpValue::Object { class, .. } => match class.as_str() {
            "WP_Post" => s(&format!("WP_Post:{}", text(&prop(value, "ID")))),
            "WP_User" => s(&format!("WP_User:{}", text(&prop(value, "ID")))),
            "WP_Comment" => s(&format!("WP_Comment:{}", text(&prop(value, "comment_ID")))),
            "WP_Term" => s(&format!("WP_Term:{}", text(&prop(value, "term_id")))),
            "WP_Post_Type" => s(&format!("WP_Post_Type:{}", text(&prop(value, "name")))),
            _ => compat_plain(value),
        },
        PhpValue::Array(items) => {
            if !items.is_empty()
                && let PhpValue::Str(_) = run_posts(value)
            {
                return run_posts(value);
            }
            PhpValue::Array(
                items
                    .iter()
                    .map(|(k, v)| (k.clone(), base_plain(v)))
                    .collect(),
            )
        }
        other => other.clone(),
    }
}

/// A value with every map's entries in key order (a line's JSON objects lose theirs).
fn normal(value: &PhpValue) -> PhpValue {
    match value {
        PhpValue::Array(items) => {
            let is_list = items
                .iter()
                .enumerate()
                .all(|(i, (k, _))| *k == PhpKey::Int(i as i64));
            let mut items: Vec<(PhpKey, PhpValue)> =
                items.iter().map(|(k, v)| (k.clone(), normal(v))).collect();
            if !is_list {
                items.sort_by(|(a, _), (b, _)| format!("{a:?}").cmp(&format!("{b:?}")));
            }
            PhpValue::Array(items)
        }
        other => other.clone(),
    }
}

/// A line's JSON value as PHP's `json_encode()` wrote it.
pub fn json_php(value: &serde_json::Value) -> PhpValue {
    match value {
        serde_json::Value::Null => PhpValue::Null,
        serde_json::Value::Bool(b) => PhpValue::Bool(*b),
        serde_json::Value::Number(n) => match n.as_i64() {
            Some(i) => PhpValue::Int(i),
            None => PhpValue::Float(n.as_f64().unwrap()),
        },
        serde_json::Value::String(t) => s(t),
        serde_json::Value::Array(items) => list(items.iter().map(json_php).collect()),
        serde_json::Value::Object(map) => {
            PhpValue::Array(map.iter().map(|(k, v)| (php_key(k), json_php(v))).collect())
        }
    }
}

/// `compat_base_line()` read back: `name=<json>` joined by spaces.
pub fn parse_line(line: &str) -> Vec<(String, PhpValue)> {
    let mut out = Vec::new();
    let mut rest = line;
    while !rest.is_empty() {
        let (name, after) = rest.split_once('=').expect("a name=value pair");
        let mut values = serde_json::Deserializer::from_str(after).into_iter::<serde_json::Value>();
        let value = values.next().expect("a value").expect("JSON");
        let used = values.byte_offset();
        out.push((name.to_owned(), json_php(&value)));
        rest = after[used..].strip_prefix(' ').unwrap_or(&after[used..]);
    }
    out
}

/// A line's value by name.
fn line_value<'a>(line: &'a [(String, PhpValue)], name: &str) -> &'a PhpValue {
    &line
        .iter()
        .find(|(n, _)| n == name)
        .unwrap_or_else(|| panic!("the line holds {name}"))
        .1
}

// ---- back from the compact encoding ----

/// A recorded value made a PHP value again: `"WP_Post:<id>"` the site's post (a list of them where `list` asks, as
/// `compat_run_posts()` writes `posts`), `"WP_User:<id>"` the user, `"WP_Comment:<id>"` a comment, `"q"`/`"main"` a
/// query's marker where `queries` allows, `{class, props}` the object, arrays entry by entry.
pub fn materialize(posts: &LoopPosts, value: &PhpValue, list_context: bool) -> PhpValue {
    match value {
        PhpValue::Str(_) => {
            let t = text(value);
            if let Some(ids) = t.strip_prefix("WP_Post:") {
                let items: Vec<PhpValue> = ids
                    .split(',')
                    .map(|id| {
                        let id: i64 = id.parse().unwrap();
                        match posts.post(id) {
                            PhpValue::Null => object("WP_Post", vec![("ID", PhpValue::Int(id))]),
                            post => post,
                        }
                    })
                    .collect();
                return if list_context {
                    list(items)
                } else {
                    items[0].clone()
                };
            }
            if let Some(ids) = t.strip_prefix("WP_Comment:") {
                let items: Vec<PhpValue> = ids
                    .split(',')
                    .map(|id| object("WP_Comment", vec![("comment_ID", s(id))]))
                    .collect();
                return if list_context {
                    list(items)
                } else {
                    items[0].clone()
                };
            }
            if let Some(id) = t.strip_prefix("WP_User:") {
                return wp_user(id.parse().unwrap());
            }
            value.clone()
        }
        PhpValue::Array(items) => {
            if let (Some(class), 2) = (field(value, "class"), items.len())
                && let Some(PhpValue::Array(props)) = field(value, "props")
            {
                return PhpValue::Object {
                    class: text(class),
                    properties: props
                        .iter()
                        .map(|(k, v)| (k.clone(), materialize(posts, v, false)))
                        .collect(),
                };
            }
            PhpValue::Array(
                items
                    .iter()
                    .map(|(k, v)| (k.clone(), materialize(posts, v, false)))
                    .collect(),
            )
        }
        other => other.clone(),
    }
}

/// A scenario argument as `compat_base_value()` makes it: `compat_post`, `compat_fake_post`, `compat_user`,
/// `compat_query` and setup.php's `compat_object`/`compat_stringable`.
pub fn base_value(posts: &LoopPosts, value: &serde_json::Value) -> Option<PhpValue> {
    if let serde_json::Value::Object(map) = value
        && map.len() == 1
    {
        let (key, inner) = map.iter().next().unwrap();
        match key.as_str() {
            "compat_post" => return Some(posts.get_post_of(&arg(inner))),
            "compat_fake_post" => {
                let PhpValue::Array(fields) = base_value(posts, inner)? else {
                    return None;
                };
                return Some(wp_post_from(&fields));
            }
            "compat_user" => {
                return Some(wp_user(speedyspec_php_serialize::semantics::to_php_int(
                    &arg(inner),
                )));
            }
            "compat_query" => return Some(marker(inner.as_str().unwrap_or("q"))),
            "compat_object" => {
                let PhpValue::Array(properties) = base_value(posts, inner)? else {
                    return None;
                };
                return Some(PhpValue::Object {
                    class: "stdClass".into(),
                    properties,
                });
            }
            "compat_stringable" => {
                return Some(super::parse::stringable(inner.as_str()?));
            }
            "compat_term"
            | "compat_permalink"
            | "compat_preview_link"
            | "compat_attachment_link"
            | "compat_home" => return None,
            _ => {}
        }
    }
    match value {
        serde_json::Value::Array(items) => Some(list(
            items
                .iter()
                .map(|v| base_value(posts, v))
                .collect::<Option<Vec<_>>>()?,
        )),
        serde_json::Value::Object(map) if !map.contains_key("array") => Some(PhpValue::Array(
            map.iter()
                .map(|(k, v)| Some((php_key(k), base_value(posts, v)?)))
                .collect::<Option<Vec<_>>>()?,
        )),
        other => Some(arg(other)),
    }
}

impl LoopPosts {
    /// `get_post( $id )`.
    fn get_post_of(&self, id: &PhpValue) -> PhpValue {
        use speedyspec_wp_query_contracts::PostObjects;
        self.get_post(id).unwrap()
    }
}

// ---- the queries ----

/// What hands a query's state to its object around a hook given `$this`, as the PHP binding does: the recorders read
/// it there.
#[derive(Default)]
struct Exposed {
    state: RefCell<Option<QueryState>>,
}

impl QueryExposure for Exposed {
    fn write(&self, state: &QueryState, _given: Option<&PhpValue>) -> Result<(), QueryError> {
        *self.state.borrow_mut() = Some(state.clone());
        Ok(())
    }

    fn read(
        &self,
        state: &mut QueryState,
        _given: Option<&mut PhpValue>,
    ) -> Result<(), QueryError> {
        if let Some(object) = self.state.borrow_mut().take() {
            *state = object;
        }
        Ok(())
    }
}

/// What a recorder kept of one hook.
#[derive(Clone, Debug)]
enum SeenArg {
    /// A query given the hook, with its state at that moment.
    Query(String, Option<Box<QueryState>>),
    /// Any other argument, compact.
    Value(PhpValue),
}

/// What the recorders and the helpers' twins kept of one hook.
#[derive(Clone, Debug)]
enum Seen {
    Hook(String, Vec<SeenArg>),
    /// A helper's own entry (`compat_loop_the_post_pages`).
    Helper(PhpValue),
}

/// A helper's Rust twin: the hook arguments in, the filtered value out.
type Twin = dyn Fn(&[HookValue]) -> Result<HookValue, HookError>;

/// One scenario's queries and recorders.
struct Replayer<'a> {
    world: CursorWorld,
    baselines: &'a Baselines,
    /// The Rust state of `"q"` and `"main"`.
    states: BTreeMap<String, QueryState>,
    exposed: BTreeMap<String, Rc<Exposed>>,
    /// Whether the step's query is also `$wp_the_query`.
    q_is_main: bool,
    /// The last state diff the recording reported of each query.
    last_state: BTreeMap<String, PhpValue>,
    /// The last cursor line the recording reported of each query.
    last_cursor: BTreeMap<String, String>,
    /// The last globals line.
    last_globals: Option<String>,
    seen: Rc<RefCell<Vec<Seen>>>,
}

/// The hook value of a query's marker.
fn owner(which: &str) -> HookValue {
    to_hook_value(&marker(which))
}

impl<'a> Replayer<'a> {
    fn new(baselines: &'a Baselines) -> Self {
        let mut exposed = BTreeMap::new();
        exposed.insert("q".to_owned(), Rc::new(Exposed::default()));
        exposed.insert("main".to_owned(), Rc::new(Exposed::default()));
        let mut states = BTreeMap::new();
        states.insert("main".to_owned(), QueryState::default());
        let world = CursorWorld::new();
        world
            .globals
            .write_global("wp_the_query", marker("main"))
            .unwrap();
        world
            .globals
            .write_global("wp_query", marker("main"))
            .unwrap();
        Replayer {
            world,
            baselines,
            states,
            exposed,
            q_is_main: false,
            last_state: BTreeMap::new(),
            last_cursor: BTreeMap::new(),
            last_globals: None,
            seen: Rc::default(),
        }
    }

    /// The query a name stands for now: `"main"` is the step's query while it is also `$wp_the_query`.
    fn resolve(&self, which: &str) -> String {
        if which == "main" && self.q_is_main {
            "q".to_owned()
        } else {
            which.to_owned()
        }
    }

    /// A recorded diff, `=previous` resolved for `which`, remembered as its last with its cursor line.
    fn recorded_state(
        &mut self,
        which: &str,
        value: &PhpValue,
        cursor: Option<String>,
    ) -> PhpValue {
        if let Some(cursor) = cursor {
            self.last_cursor.insert(which.to_owned(), cursor);
        }
        if *value == s("=previous") {
            return self
                .last_state
                .get(which)
                .cloned()
                .unwrap_or_else(|| panic!("=previous of {which} with none before"));
        }
        self.last_state.insert(which.to_owned(), value.clone());
        value.clone()
    }

    /// The recorded state's properties, every one, in declaration order.
    fn rebuilt(&self, diff: &PhpValue) -> Vec<(String, PhpValue)> {
        self.baselines.state(&expanded(diff))
    }

    /// `state` overlaid with what a recorded report holds of it: the run's properties, the flags and `query_vars`
    /// from `diff`, and the cursor from `cursor`.
    fn overlay(&self, state: &mut QueryState, diff: &PhpValue, cursor: Option<&str>) {
        let props = self.rebuilt(diff);
        let posts = &self.world.posts;
        for (name, _) in slots(&QueryState::default()) {
            if !(RUN_NAMES.contains(&name) || name.starts_with("is_") || name == "query_vars") {
                continue;
            }
            match props.iter().find(|(n, _)| n == name) {
                Some((_, value)) => {
                    let listed = matches!(name, "posts" | "comments");
                    set_prop(state, name, materialize(posts, value, listed));
                }
                None => unset(state, name),
            }
        }
        if let Some(cursor) = cursor {
            let line = parse_line(cursor);
            for name in [
                "current_post",
                "in_the_loop",
                "before_loop",
                "post",
                "current_comment",
                "comment",
            ] {
                let value = line_value(&line, name);
                if *value == s("{unset}") {
                    unset(state, name);
                } else {
                    set_prop(state, name, materialize(posts, value, false));
                }
            }
        }
    }

    /// The globals set as a line reports them.
    fn overlay_globals(&self, line: &str) {
        let globals = &self.world.globals;
        for (name, value) in parse_line(line) {
            if value == s("{unset}") {
                globals.unset_global(&name).unwrap();
            } else if matches!(name.as_str(), "wp_query" | "wp_the_query") {
                let held = match &value {
                    PhpValue::Str(w) => marker(&self.resolve(&String::from_utf8_lossy(w))),
                    other => other.clone(),
                };
                globals.write_global(&name, held).unwrap();
            } else {
                globals
                    .write_global(&name, materialize(&self.world.posts, &value, false))
                    .unwrap();
            }
        }
    }

    /// The recorders on `hooks`, at `PHP_INT_MIN`.
    fn record(&self, hooks: &[String]) {
        for hook in hooks {
            let (seen, name) = (self.seen.clone(), hook.clone());
            let exposed = self.exposed.clone();
            self.world
                .hooks
                .add_filter(
                    &HookName::from(hook.as_str()),
                    Callback::rust("compat_base_hook", move |args: &[HookValue]| {
                        let mut kept = Vec::new();
                        for a in args {
                            let value = php(a);
                            kept.push(match which_of(&value) {
                                Some(which) => SeenArg::Query(
                                    which.clone(),
                                    exposed[&which].state.borrow().clone().map(Box::new),
                                ),
                                None => SeenArg::Value(base_plain(&value)),
                            });
                        }
                        seen.borrow_mut().push(Seen::Hook(name.clone(), kept));
                        Ok(args.first().cloned().unwrap_or(HookValue::Null))
                    }),
                    &HookValue::Int(i64::MIN),
                    4,
                )
                .unwrap();
        }
    }

    /// The step's filters through their Rust twins; `Err` names one only PHP can run here.
    fn filters(&self, filters: &[serde_json::Value]) -> Result<(), &'static str> {
        for filter in filters {
            let hook = filter[0].as_str().unwrap();
            let callback = filter[1].as_str().unwrap();
            let twin: Box<Twin> = match callback {
                "compat_loop_pagination_string" => {
                    Box::new(|_| Ok(HookValue::Str("one page".into())))
                }
                "compat_loop_pagination_array" => {
                    Box::new(|_| Ok(to_hook_value(&list(vec![s("a"), s("b"), s("c")]))))
                }
                "compat_loop_pagination_object" => Box::new(|_| {
                    Ok(to_hook_value(&object(
                        "stdClass",
                        vec![("a", PhpValue::Int(1))],
                    )))
                }),
                "compat_loop_pagination_empty" => Box::new(|_| Ok(to_hook_value(&list(vec![])))),
                "compat_loop_pagination_int" => Box::new(|_| Ok(HookValue::Int(3))),
                "compat_loop_default_feed_atom" => Box::new(|_| Ok(HookValue::Str("atom".into()))),
                "compat_loop_the_post_pages" => {
                    let (seen, globals) = (self.seen.clone(), self.world.globals.clone());
                    Box::new(move |_| {
                        let pages = globals
                            .read_global("pages")
                            .unwrap()
                            .map_or(s("{unset}"), |p| base_plain(&p));
                        seen.borrow_mut().push(Seen::Helper(super::assoc(vec![
                            ("hook", s("the_post")),
                            ("pages", pages),
                        ])));
                        Ok(HookValue::Null)
                    })
                }
                // The run side's filters fire only inside query(), which no replayed call runs.
                "compat_loop_fields_custom"
                | "compat_loop_the_posts_clone"
                | "compat_loop_pre_query_12345"
                | "compat_loop_the_posts_post_7"
                | "__return_true"
                | "__return_false"
                | "__return_empty_string"
                | "compat_filter_one" => continue,
                "compat_global_mark"
                | "compat_loop_global_reader"
                | "compat_filter_gettext_global" => {
                    return Err("a PHP global reader (Task 8)");
                }
                _ => return Err("a filter with no Rust twin"),
            };
            let priority = filter.get(2).and_then(|p| p.as_i64()).unwrap_or(10);
            self.world
                .hooks
                .add_filter(
                    &HookName::from(hook),
                    Callback::rust(callback, twin),
                    &HookValue::Int(priority),
                    4,
                )
                .unwrap();
        }
        Ok(())
    }

    /// The `$this` of `which`, its state written to its object around each hook.
    fn this(&self, which: &str) -> speedyspec_wp_query::NativeQuery<'_> {
        self.world
            .api
            .native(owner(which))
            .exposed(&*self.exposed[which])
    }

    /// The query the global `$wp_query` holds, after the function's `global $wp_query;`: `None` where it is null.
    fn global_query(&self) -> Option<String> {
        let held = self.world.globals.read_global("wp_query").unwrap();
        if held.is_none() {
            self.world
                .globals
                .write_global("wp_query", PhpValue::Null)
                .unwrap();
        }
        held.as_ref().and_then(which_of)
    }
}

/// `unset( $q->$name )`.
pub fn unset(state: &mut QueryState, name: &str) {
    let f = &mut state.flags;
    let slot = match name {
        "query" => &mut state.query,
        "query_vars" => &mut state.query_vars,
        "tax_query" => &mut state.tax_query,
        "meta_query" => &mut state.meta_query,
        "date_query" => &mut state.date_query,
        "queried_object" => &mut state.queried_object,
        "queried_object_id" => &mut state.queried_object_id,
        "request" => &mut state.request,
        "posts" => &mut state.posts,
        "post_count" => &mut state.post_count,
        "current_post" => &mut state.current_post,
        "before_loop" => &mut state.before_loop,
        "in_the_loop" => &mut state.in_the_loop,
        "post" => &mut state.post,
        "comments" => &mut state.comments,
        "comment_count" => &mut state.comment_count,
        "current_comment" => &mut state.current_comment,
        "comment" => &mut state.comment,
        "found_posts" => &mut state.found_posts,
        "max_num_pages" => &mut state.max_num_pages,
        "max_num_comment_pages" => &mut state.max_num_comment_pages,
        "thumbnails_cached" => &mut state.thumbnails_cached,
        "query_vars_hash" => &mut state.query_vars_hash,
        "query_vars_changed" => &mut state.query_vars_changed,
        "query_cache_key" => &mut state.query_cache_key,
        "is_sitemap" => {
            f.is_sitemap = None;
            return;
        }
        "is_random" => {
            f.is_random = None;
            return;
        }
        flag => match flag {
            "is_single" => &mut f.is_single,
            "is_preview" => &mut f.is_preview,
            "is_page" => &mut f.is_page,
            "is_archive" => &mut f.is_archive,
            "is_date" => &mut f.is_date,
            "is_year" => &mut f.is_year,
            "is_month" => &mut f.is_month,
            "is_day" => &mut f.is_day,
            "is_time" => &mut f.is_time,
            "is_author" => &mut f.is_author,
            "is_category" => &mut f.is_category,
            "is_tag" => &mut f.is_tag,
            "is_tax" => &mut f.is_tax,
            "is_search" => &mut f.is_search,
            "is_feed" => &mut f.is_feed,
            "is_comment_feed" => &mut f.is_comment_feed,
            "is_trackback" => &mut f.is_trackback,
            "is_home" => &mut f.is_home,
            "is_privacy_policy" => &mut f.is_privacy_policy,
            "is_404" => &mut f.is_404,
            "is_embed" => &mut f.is_embed,
            "is_paged" => &mut f.is_paged,
            "is_admin" => &mut f.is_admin,
            "is_attachment" => &mut f.is_attachment,
            "is_singular" => &mut f.is_singular,
            "is_robots" => &mut f.is_robots,
            "is_favicon" => &mut f.is_favicon,
            "is_posts_page" => &mut f.is_posts_page,
            "is_post_type_archive" => &mut f.is_post_type_archive,
            other => panic!("WP_Query declares no {other}"),
        },
    };
    *slot = None;
}

/// A property as `slots()` reads it.
fn slot(state: &QueryState, name: &str) -> Option<PhpValue> {
    slots(state)
        .into_iter()
        .find(|(n, _)| *n == name)
        .and_then(|(_, v)| v)
}

/// The group of an op.
fn group(op: &str) -> Group {
    let name = op.strip_prefix("fn:").unwrap_or(op);
    match name {
        "setup_postdata" | "generate_postdata" | "reset_postdata" | "wp_reset_postdata" => {
            Group::Postdata
        }
        "next_comment" | "the_comment" | "have_comments" | "rewind_comments" | "comment_loop" => {
            Group::Comments
        }
        n if n.starts_with("is_")
            || matches!(n, "get" | "get_queried_object" | "get_queried_object_id") =>
        {
            Group::Conditionals
        }
        _ => Group::Loop,
    }
}

/// What a call answered: its value, or what it threw.
type Answer = Result<PhpValue, QueryError>;

impl Replayer<'_> {
    /// Runs one call on the replay's queries; `Err(reason)` for one this replay leaves to another.
    fn run(&mut self, op: &str, args: &[serde_json::Value]) -> Result<Answer, &'static str> {
        if op == "go_to" {
            return Err("a request (WP::main()), not this port");
        }
        let posts = self.world.posts.clone();
        let decode = |v: &serde_json::Value| base_value(&posts, v);
        let mut decoded = Vec::new();
        for a in args {
            decoded.push(decode(a).ok_or("an argument only WordPress makes (a term, a link)")?);
        }
        let arg = |i: usize| decoded.get(i).cloned().unwrap_or(s(""));
        if let Some(name) = op.strip_prefix("fn:") {
            return self.function(name, &decoded);
        }
        if let Some(name) = op.strip_prefix("get:") {
            if !PUBLIC.contains(&name) && !name.starts_with("is_") {
                return Err("a property read through __get() (magic, Task 8)");
            }
            let state = self.states.get("q").cloned().unwrap_or_default();
            return Ok(Ok(
                slot(&state, name).map_or(PhpValue::Null, |v| base_plain(&v))
            ));
        }
        for (prefix, which) in [("set:", "q"), ("set_main:", "main")] {
            if let Some(name) = op.strip_prefix(prefix) {
                if !PUBLIC.contains(&name) && !name.starts_with("is_") {
                    return Err("a property written through __set() (magic, Task 8)");
                }
                let which = self.resolve(which);
                set_prop(self.states.get_mut(&which).unwrap(), name, arg(0));
                return Ok(Ok(PhpValue::Null));
            }
        }
        if let Some(name) = op.strip_prefix("unset:") {
            if !PUBLIC.contains(&name) && !name.starts_with("is_") {
                return Err("a property unset through __unset() (magic, Task 8)");
            }
            unset(self.states.get_mut("q").unwrap(), name);
            return Ok(Ok(PhpValue::Null));
        }
        if let Some(name) = op.strip_prefix("set_var:") {
            let Some(which) = self.global_query().filter(|w| self.exposed.contains_key(w)) else {
                return Err("a var set on no global query");
            };
            let state = self.states.get_mut(&which).unwrap();
            let mut vars = state.query_vars.clone().unwrap_or(PhpValue::Null);
            if let PhpValue::Array(items) = &mut vars {
                match items.iter_mut().find(|(k, _)| *k == php_key(name)) {
                    Some(slot) => slot.1 = arg(0),
                    None => items.push((php_key(name), arg(0))),
                }
            } else {
                return Err("a var set on query vars that are not an array");
            }
            state.query_vars = Some(vars);
            return Ok(Ok(PhpValue::Null));
        }
        if let Some(name) = op.strip_prefix("global:") {
            self.world.globals.write_global(name, arg(0)).unwrap();
            return Ok(Ok(PhpValue::Null));
        }
        if let Some(name) = op.strip_prefix("unset_global:") {
            self.world.globals.unset_global(name).unwrap();
            return Ok(Ok(PhpValue::Null));
        }
        if op.starts_with("bound:")
            || op.starts_with("isset:")
            || op.starts_with("main.")
            || op.starts_with("wp_query.")
        {
            return Err("a call through the class's scope or magic (Task 8)");
        }
        match op {
            "if_have_posts_the_post" => {
                if let Some(which) = self
                    .world
                    .globals
                    .read_global("wp_query")
                    .unwrap()
                    .as_ref()
                    .and_then(which_of)
                    && let Some(reason) = self.postdata_skip(&which, op)
                {
                    return Err(reason);
                }
                // `if ( have_posts() ) { the_post(); return true; } return false;` on the functions.
                let more = match self.function("have_posts", &[])? {
                    Ok(answer) => answer,
                    Err(e) => return Ok(Err(e)),
                };
                if more != PhpValue::Bool(true) {
                    return Ok(Ok(PhpValue::Bool(false)));
                }
                return Ok(self
                    .function("the_post", &[])?
                    .map(|_| PhpValue::Bool(true)));
            }
            "new" => return Err("a new query, whose query() is query-run's replay"),
            "go_to" => return Err("a request (WP::main()), not this port"),
            "query" | "get_posts" => return Err("the run side, query-run's replay"),
            "init_query_flags" | "parse_tax_query" | "nope" | "get_search_stopwords" => {
                return Err("a call through __call() (magic, Task 8)");
            }
            "as_global" => {
                self.world
                    .globals
                    .write_global("wp_query", marker("q"))
                    .unwrap();
                if args.first().is_some_and(|a| a.as_bool() == Some(true)) {
                    self.world
                        .globals
                        .write_global("wp_the_query", marker("q"))
                        .unwrap();
                    self.q_is_main = true;
                }
                return Ok(Ok(PhpValue::Null));
            }
            _ => {}
        }
        if let Some(reason) = self.postdata_skip("q", op) {
            return Err(reason);
        }
        Ok(self.method("q", op, &decoded))
    }

    /// Why a call that sets up postdata on `which` is not replayed: a preview, whose post `get_posts()` redated in
    /// memory (L3531) where the compact state keeps only its ID; or a global `$wp_query` holding another query that
    /// has run, which the Rust `$this` cannot dispatch on (the `GlobalQuery` Proxy's other branch is the PHP
    /// binding's).
    fn postdata_skip(&self, which: &str, op: &str) -> Option<&'static str> {
        const POSTDATA: [&str; 7] = [
            "the_post",
            "setup_postdata",
            "generate_postdata",
            "reset_postdata",
            "wp_reset_postdata",
            "loop",
            "if_have_posts_the_post",
        ];
        if !POSTDATA.contains(&op.strip_prefix("fn:").unwrap_or(op)) {
            return None;
        }
        let state = self.states.get(which).cloned().unwrap_or_default();
        if state
            .flags
            .is_preview
            .as_ref()
            .is_some_and(|p| !speedyspec_php_serialize::semantics::is_empty(p))
        {
            return Some(
                "a preview post get_posts() redated in memory (L3531), past the compact state",
            );
        }
        let global = self.world.globals.read_global("wp_query").unwrap();
        if let Some(other) = global.as_ref().and_then(which_of)
            && other != which
            && self
                .states
                .get(&other)
                .is_some_and(|s| *s != QueryState::default())
        {
            return Some(
                "postdata where $wp_query is another query that ran (the PHP binding's dispatch, Task 8)",
            );
        }
        None
    }

    /// `$q->{$op}( ...$args )`, and the step's loops over it.
    fn method(&mut self, which: &str, op: &str, args: &[PhpValue]) -> Answer {
        let api = self.world.api.clone();
        let this = self.this(which);
        let mut state = self.states.get(which).cloned().unwrap_or_default();
        let arg = |i: usize| args.get(i).cloned().unwrap_or(s(""));
        let state_ref = &mut state;
        let answer = (|| -> Answer {
            Ok(match op {
                "next_post" => base_plain(&api.next_post_with(&this, state_ref)?),
                "the_post" => {
                    api.the_post_with(&this, state_ref)?;
                    PhpValue::Null
                }
                "have_posts" => PhpValue::Bool(api.have_posts_with(&this, state_ref)?),
                "rewind_posts" => {
                    api.rewind_posts_with(&this, state_ref)?;
                    PhpValue::Null
                }
                "next_comment" => base_plain(&api.next_comment_with(&this, state_ref)?),
                "the_comment" => {
                    api.the_comment_with(&this, state_ref)?;
                    PhpValue::Null
                }
                "have_comments" => PhpValue::Bool(api.have_comments_with(&this, state_ref)?),
                "rewind_comments" => {
                    api.rewind_comments_with(&this, state_ref)?;
                    PhpValue::Null
                }
                "setup_postdata" => {
                    PhpValue::Bool(api.setup_postdata_with(&this, state_ref, &arg(0))?)
                }
                "generate_postdata" => api
                    .generate_postdata_with(&this, state_ref, &arg(0))?
                    .map_or(PhpValue::Bool(false), |d: PostData| {
                        base_plain(&d.compact())
                    }),
                "reset_postdata" => {
                    api.reset_postdata_with(&this, state_ref)?;
                    PhpValue::Null
                }
                "get_queried_object" => base_plain(
                    &api.runner()
                        .parser()
                        .get_queried_object_with(&this, state_ref)?,
                ),
                "get_queried_object_id" => base_plain(
                    &api.runner()
                        .parser()
                        .get_queried_object_id_with(&this, state_ref)?,
                ),
                "get" => base_plain(&api.runner().parser().get_with(
                    &this,
                    state_ref,
                    &arg(0),
                    &args.get(1).cloned().unwrap_or(s("")),
                )?),
                "loop" | "comment_loop" => {
                    let mut n = 0;
                    loop {
                        let more = if op == "loop" {
                            api.have_posts_with(&this, state_ref)?
                        } else {
                            api.have_comments_with(&this, state_ref)?
                        };
                        if !more || n >= 100 {
                            break;
                        }
                        if op == "loop" {
                            api.the_post_with(&this, state_ref)?;
                        } else {
                            api.the_comment_with(&this, state_ref)?;
                        }
                        n += 1;
                    }
                    PhpValue::Int(n)
                }
                name => base_plain(&api.conditional_with(&this, state_ref, name, args)?),
            })
        })();
        drop(this);
        self.states.insert(which.to_owned(), state);
        answer
    }

    /// One of query.php's functions, as RC2 dispatches it on `$wp_query` (the function itself is Task 8's).
    fn function(&mut self, name: &str, args: &[PhpValue]) -> Result<Answer, &'static str> {
        if let Some(which) = self
            .world
            .globals
            .read_global("wp_query")
            .unwrap()
            .as_ref()
            .and_then(which_of)
            && !self.exposed.contains_key(&which)
        {
            return Err("a function on a query neither the step's nor the main one");
        }
        let on_global = |this: &mut Self, method: &str, unset: PhpValue| -> Answer {
            match this.global_query() {
                Some(which) => this.method(&which, method, args),
                None => Ok(unset),
            }
        };
        if let Some(which) = self
            .world
            .globals
            .read_global("wp_query")
            .unwrap()
            .as_ref()
            .and_then(which_of)
            && let Some(reason) = self.postdata_skip(&which, name)
        {
            return Err(reason);
        }
        Ok(match name {
            "have_posts" | "have_comments" => on_global(self, name, PhpValue::Bool(false)),
            "the_post" | "rewind_posts" | "the_comment" => on_global(self, name, PhpValue::Null),
            "wp_reset_postdata" => on_global(self, "reset_postdata", PhpValue::Null),
            "setup_postdata" | "generate_postdata" => on_global(self, name, PhpValue::Bool(false)),
            "in_the_loop" => match self.global_query() {
                Some(which) => Ok(base_plain(
                    &self
                        .states
                        .get(&which)
                        .and_then(|s| s.in_the_loop.clone())
                        .unwrap_or(PhpValue::Null),
                )),
                None => Ok(PhpValue::Bool(false)),
            },
            "is_page" | "is_single" | "is_front_page" => {
                if self
                    .world
                    .globals
                    .read_global("wp_query")
                    .unwrap()
                    .as_ref()
                    .and_then(which_of)
                    .is_none()
                {
                    return Err("a conditional function's unset-global notice (Task 8)");
                }
                let which = self.global_query().unwrap();
                self.method(&which, name, args)
            }
            _ => return Err("a template or post function, not this port's"),
        })
    }

    /// What differs between the Rust call and the recorded report.
    fn compare(&mut self, answer: &Answer, report: &PhpValue, differences: &mut Vec<String>) {
        // The answer.
        match (field(report, "threw"), answer) {
            (Some(class), Err(e)) => {
                let message = text(field(report, "message").unwrap());
                let (mine_class, mine_message) = match e {
                    QueryError::Thrown { class, message } => (class.clone(), message.clone()),
                    QueryError::Type(m) => ("TypeError".to_owned(), m.clone()),
                    other => ("?".to_owned(), format!("{other:?}")),
                };
                if (text(class), message.clone()) != (mine_class.clone(), mine_message.clone()) {
                    differences.push(format!(
                        "threw {mine_class}: {mine_message}, recorded {}: {message}",
                        text(class)
                    ));
                }
            }
            (Some(class), Ok(v)) => differences.push(format!(
                "answered {v:?}, recorded a throw of {}",
                text(class)
            )),
            (None, Err(e)) => differences.push(format!("threw {e:?}")),
            (None, Ok(v)) => {
                let recorded = field(report, "answer").cloned().unwrap_or(PhpValue::Null);
                if normal(v) != normal(&recorded) {
                    differences.push(format!("answer {}, recorded {}", show(v), show(&recorded)));
                }
            }
        }
        // The hooks, with the states they recorded, in the order setup.php updated them.
        let seen = std::mem::take(&mut *self.seen.borrow_mut());
        let recorded_hooks: Vec<PhpValue> = field(report, "hooks")
            .map(|h| entries(h).iter().map(|(_, v)| v.clone()).collect())
            .unwrap_or_default();
        if seen.len() != recorded_hooks.len() {
            differences.push(format!(
                "{} hooks seen, {} recorded: {seen:?} / {recorded_hooks:?}",
                seen.len(),
                recorded_hooks.len()
            ));
        }
        for (i, (mine, theirs)) in seen.iter().zip(&recorded_hooks).enumerate() {
            match mine {
                Seen::Helper(entry) => {
                    if normal(entry) != normal(theirs) {
                        differences.push(format!(
                            "hook {i}: {}, recorded {}",
                            show(entry),
                            show(theirs)
                        ));
                    }
                }
                Seen::Hook(name, args) => {
                    if field(theirs, "hook").map(text).as_deref() != Some(name.as_str()) {
                        differences.push(format!("hook {i} is {name}, recorded {}", show(theirs)));
                        continue;
                    }
                    let their_args: Vec<PhpValue> = field(theirs, "args")
                        .map(|a| entries(a).iter().map(|(_, v)| v.clone()).collect())
                        .unwrap_or_default();
                    for (j, (a, b)) in args.iter().zip(&their_args).enumerate() {
                        match a {
                            SeenArg::Value(v) => {
                                if normal(v) != normal(b) {
                                    differences.push(format!(
                                        "hook {i} ({name}) arg {j}: {}, recorded {}",
                                        show(v),
                                        show(b)
                                    ));
                                }
                            }
                            SeenArg::Query(which, state) => {
                                let recorded_which = field(b, "query").map(text);
                                if recorded_which.as_deref().map(|w| self.resolve(w))
                                    != Some(which.clone())
                                {
                                    differences.push(format!(
                                        "hook {i} ({name}) arg {j}: query {which}, recorded {}",
                                        show(b)
                                    ));
                                    continue;
                                }
                                let cursor = field(b, "cursor").map(text);
                                let diff =
                                    self.recorded_state(which, field(b, "state").unwrap(), cursor);
                                if let Some(state) = state {
                                    self.compare_state(
                                        &format!("hook {i} ({name})"),
                                        state,
                                        &diff,
                                        field(b, "cursor").map(text).as_deref(),
                                        differences,
                                    );
                                } else {
                                    differences.push(format!(
                                        "hook {i} ({name}): the state was not written to the object"
                                    ));
                                }
                            }
                        }
                    }
                }
            }
        }
        // The step's query, and `$wp_the_query` where it is another.
        for (state_key, cursor_key, which) in [
            ("state", "cursor", "q"),
            ("main_state", "main_cursor", "main"),
        ] {
            let Some(diff) = field(report, state_key)
                .filter(|d| !matches!(d, PhpValue::Null))
                .cloned()
            else {
                continue;
            };
            let which = self.resolve(which);
            let cursor = field(report, cursor_key).map(text);
            let diff = self.recorded_state(&which, &diff, cursor.clone());
            let state = self.states.get(&which).cloned().unwrap_or_default();
            self.compare_state(
                which.as_str(),
                &state,
                &diff,
                cursor.as_deref(),
                differences,
            );
        }
        // The globals.
        if let Some(line) = field(report, "globals").map(text) {
            for (name, recorded) in parse_line(&line) {
                let mine = self.world.globals.read_global(&name).unwrap();
                let mine = match mine {
                    None => s("{unset}"),
                    Some(v) => which_of(&v).map_or_else(|| base_plain(&v), |w| s(&w)),
                };
                if normal(&mine) != normal(&recorded) {
                    differences.push(format!(
                        "global {name}: {}, recorded {}",
                        show(&mine),
                        show(&recorded)
                    ));
                }
            }
            self.last_globals = Some(line);
        }
        // The notices.
        let mine = list(std::mem::take(&mut *self.world.notices.kept.borrow_mut()));
        let recorded = field(report, "notices").cloned().unwrap_or(list(vec![]));
        if normal(&mine) != normal(&recorded) {
            differences.push(format!(
                "notices {}, recorded {}",
                show(&mine),
                show(&recorded)
            ));
        }
    }

    /// What differs between `state` and a recorded diff and cursor line.
    fn compare_state(
        &self,
        context: &str,
        state: &QueryState,
        diff: &PhpValue,
        cursor: Option<&str>,
        differences: &mut Vec<String>,
    ) {
        let props = self.rebuilt(diff);
        for (name, _) in slots(&QueryState::default()) {
            if !(RUN_NAMES.contains(&name) || name.starts_with("is_") || name == "query_vars") {
                continue;
            }
            let recorded = props
                .iter()
                .find(|(n, _)| n == name)
                .map(|(_, v)| v.clone());
            let mine = slot(state, name).map(|v| {
                if matches!(name, "posts" | "comments") {
                    run_posts(&v)
                } else {
                    compat_plain(&v)
                }
            });
            if mine.as_ref().map(normal) != recorded.as_ref().map(normal) {
                differences.push(format!(
                    "{context}: {name} {}, recorded {}",
                    show_opt(&mine),
                    show_opt(&recorded)
                ));
            }
        }
        let Some(cursor) = cursor else {
            return;
        };
        let line = parse_line(cursor);
        for name in [
            "current_post",
            "in_the_loop",
            "before_loop",
            "post",
            "post_count",
            "current_comment",
            "comment",
            "comment_count",
        ] {
            let mine = slot(state, name).map_or(s("{unset}"), |v| base_plain(&v));
            let recorded = line_value(&line, name);
            if normal(&mine) != normal(recorded) {
                differences.push(format!(
                    "{context}: cursor {name} {}, recorded {}",
                    show(&mine),
                    show(recorded)
                ));
            }
        }
    }
}

/// The ops that may move `$this->post`.
const MOVES_POST: [&str; 12] = [
    "next_post",
    "the_post",
    "rewind_posts",
    "have_posts",
    "loop",
    "if_have_posts_the_post",
    "set:post",
    "unset:post",
    "fn:the_post",
    "fn:rewind_posts",
    "fn:have_posts",
    "new",
];

/// `$this->post` as `query()` left it, before the step's first call: the cursor of the first hook given the query
/// (`loop_start` fires before `next_post()`), else the call's own cursor where the call leaves `post` alone, else
/// `get_posts()`'s rule (`reset( $this->posts )` where there are posts and `fields` asks for rows; the `ids` and
/// `id=>parent` modes return before it).
fn query_post(
    replayer: &Replayer<'_>,
    first: &PhpValue,
    op: &str,
    state: &QueryState,
) -> Option<PhpValue> {
    let posts = &replayer.world.posts;
    let from_line = |line: &str| {
        let line = parse_line(line);
        let value = line_value(&line, "post").clone();
        (value != s("{unset}")).then(|| materialize(posts, &value, false))
    };
    if let Some(hooks) = field(first, "hooks") {
        for (_, hook) in entries(hooks) {
            for (_, a) in field(hook, "args").map(entries).unwrap_or_default() {
                if field(a, "query").map(text).as_deref() == Some("q")
                    && let Some(cursor) = field(a, "cursor")
                {
                    return from_line(&text(cursor));
                }
            }
        }
    }
    if !MOVES_POST.contains(&op)
        && let Some(cursor) = field(first, "cursor").filter(|c| !matches!(c, PhpValue::Null))
    {
        return from_line(&text(cursor));
    }
    let fields = state
        .query_vars
        .as_ref()
        .and_then(|v| field(v, "fields").cloned())
        .unwrap_or(PhpValue::Null);
    if fields == s("ids") || fields == s("id=>parent") {
        return None;
    }
    match &state.posts {
        Some(PhpValue::Array(items)) if !items.is_empty() => Some(items[0].1.clone()),
        _ => None,
    }
}

/// The scenarios of compat/query-loop, in `scenarios.json` order.
pub fn loop_scenarios() -> Vec<Scenario> {
    scenarios("query-loop", false)
}

/// Replays every call of every `compat_loop` step.
pub fn replay_loop_corpus() -> Vec<CallCheck> {
    let baselines = run_baselines(&run_scenarios());
    let mut checks = Vec::new();
    for scenario in loop_scenarios() {
        let mut replayer = Replayer::new(&baselines);
        for (i, step) in scenario.steps.iter().enumerate() {
            let report = record(&scenario.recorded[i]["returned"]);
            match step["call"].as_str().unwrap() {
                "compat_loop" => {}
                "compat_change" => {
                    let args = &step["args"];
                    if args[0] == "insert_posts" {
                        for fields in args[1][0].as_array().unwrap() {
                            let PhpValue::Array(fields) = json_php(fields) else {
                                unreachable!()
                            };
                            replayer.world.posts.insert(&fields);
                        }
                    }
                    continue;
                }
                _ => continue,
            }
            replay_step(&mut replayer, &scenario.name, i, step, &report, &mut checks);
        }
    }
    checks
}

/// One `compat_loop()` step's calls.
fn replay_step(
    replayer: &mut Replayer<'_>,
    scenario: &str,
    i: usize,
    step: &serde_json::Value,
    report: &PhpValue,
    checks: &mut Vec<CallCheck>,
) {
    let args = &step["args"];
    let calls = args[1].as_array().cloned().unwrap_or_default();
    let opts = args.get(2).cloned().unwrap_or(serde_json::json!({}));
    let reports: Vec<PhpValue> = field(report, "calls")
        .map(|c| entries(c).iter().map(|(_, v)| v.clone()).collect())
        .unwrap_or_default();
    let context = |j: usize, op: &str| format!("{scenario} step {i} call {j} {op}");
    let skip_all =
        |replayer: &mut Replayer<'_>, reason: &'static str, checks: &mut Vec<CallCheck>| {
            for (j, call) in calls.iter().enumerate() {
                let op = call[0].as_str().unwrap();
                let Some(recorded) = reports.get(j) else {
                    break;
                };
                replayer.remember(recorded);
                checks.push(CallCheck {
                    context: context(j, op),
                    group: group(op),
                    outcome: Err(reason),
                    statements: field(recorded, "statements").map_or(0, |s| entries(s).len()),
                });
            }
        };
    if opts.get("override").is_some() {
        replayer.q_is_main = false;
        skip_all(
            replayer,
            "a subclass's override (Task 8's PHP replay)",
            checks,
        );
        return;
    }
    if let Some(serde_json::Value::Object(options)) = opts.get("options") {
        replayer
            .world
            .set_options(&json_php(&serde_json::Value::Object(options.clone())));
    }
    let record: Vec<String> = match opts.get("record") {
        Some(serde_json::Value::Array(names)) => names
            .iter()
            .map(|n| n.as_str().unwrap().to_owned())
            .collect(),
        _ => [
            "loop_start",
            "loop_end",
            "loop_no_results",
            "the_post",
            "comment_loop_start",
            "content_pagination",
        ]
        .iter()
        .map(|n| (*n).to_owned())
        .collect(),
    };
    let filters = opts
        .get("filters")
        .and_then(|f| f.as_array())
        .cloned()
        .unwrap_or_default();
    let fresh = opts.get("reuse").and_then(|r| r.as_bool()) != Some(true) && !args[0].is_null();
    if fresh {
        if field(report, "query")
            .and_then(|q| field(q, "threw"))
            .is_some()
        {
            skip_all(
                replayer,
                "a query whose construction threw (query-run's replay)",
                checks,
            );
            return;
        }
        let main = opts.get("main").and_then(|m| m.as_bool()) != Some(false);
        let global = opts.get("global").and_then(|g| g.as_bool()) != Some(false);
        replayer.q_is_main = main;
        let Some(first) = reports.first() else {
            return;
        };
        // The first diff the call reported of the query: a hook's given it, else the report's. setup.php's memory is
        // by name, so a new query's may be `=previous` of the last one.
        let mut given: Vec<PhpValue> = Vec::new();
        if let Some(hooks) = field(first, "hooks") {
            for (_, hook) in entries(hooks) {
                for (_, a) in field(hook, "args").map(entries).unwrap_or_default() {
                    if field(a, "query").map(text).as_deref() == Some("q")
                        && let Some(state) = field(a, "state")
                    {
                        given.push(state.clone());
                    }
                }
            }
        }
        given.extend(
            field(first, "state")
                .filter(|d| !matches!(d, PhpValue::Null))
                .cloned(),
        );
        let Some(diff) = given
            .into_iter()
            .find(|d| *d != s("=previous"))
            .or_else(|| replayer.last_state.get("q").cloned())
        else {
            return;
        };
        // The diff after the first call, which a loop call changes only in the cursor.
        let mut state = QueryState::default();
        replayer.overlay(&mut state, &diff, None);
        state.current_post = Some(PhpValue::Int(-1));
        state.in_the_loop = Some(PhpValue::Bool(false));
        state.before_loop = Some(PhpValue::Bool(true));
        state.current_comment = Some(PhpValue::Int(-1));
        // `query()` runs `init()`, which unsets `comment`, and keeps the parsed arguments in `query`; a constructor
        // given an empty query runs neither.
        let construct = opts.get("construct").and_then(|c| c.as_bool()) == Some(true);
        let given = base_value(&replayer.world.posts, &args[0]).unwrap_or(PhpValue::Null);
        if construct && speedyspec_php_serialize::semantics::is_empty(&given) {
            state.comment = Some(PhpValue::Null);
            state.query = Some(PhpValue::Null);
        } else {
            state.comment = None;
            let formatting = super::site::SiteFormatting {
                hooks: replayer.world.hooks.clone(),
            };
            state.query = Some(
                speedyspec_wp_query_contracts::Formatting::parse_args(&formatting, &given)
                    .expect("wp_parse_args() of the step's query"),
            );
        }
        state.post = query_post(
            replayer,
            first,
            calls.first().and_then(|c| c[0].as_str()).unwrap_or(""),
            &state,
        );
        // `parse_tax_query()` builds the tax query the state diff does not carry.
        {
            let this = replayer.world.api.native(owner("q"));
            let mut vars = state.query_vars.clone().unwrap_or(PhpValue::Null);
            replayer
                .world
                .api
                .runner()
                .parser()
                .parse_tax_query_with(&this, &mut state, VarsRef::Given(&mut vars))
                .expect("parse_tax_query() of the recorded vars");
        }
        replayer.states.insert("q".to_owned(), state);
        if let Some(line) = &replayer.last_globals {
            replayer.overlay_globals(&line.clone());
        }
        if main {
            replayer
                .world
                .globals
                .write_global("wp_the_query", marker("q"))
                .unwrap();
        }
        if global {
            replayer
                .world
                .globals
                .write_global("wp_query", marker("q"))
                .unwrap();
        }
    }
    if opts
        .get("props")
        .and_then(|p| p.get("posts"))
        .and_then(|p| p.as_array())
        .is_some_and(|rows| {
            rows.iter().any(|r| {
                r.get("compat_object")
                    .is_some_and(|o| o.get("ID").is_none())
            })
        })
    {
        skip_all(
            replayer,
            "a row get_post() sanitizes in place (a PHP object handle)",
            checks,
        );
        return;
    }
    if let Err(reason) = replayer.filters(&filters) {
        skip_all(replayer, reason, checks);
        return;
    }
    replayer.record(&record);
    for (j, call) in calls.iter().enumerate() {
        let op = call[0].as_str().unwrap();
        let call_args = call
            .get(1)
            .and_then(|a| a.as_array())
            .cloned()
            .unwrap_or_default();
        let Some(recorded) = reports.get(j).cloned() else {
            break;
        };
        let statements = field(&recorded, "statements").map_or(0, |s| entries(s).len());
        // `$wp_the_query` is reported apart only where it is another object than the step's query.
        let main_apart =
            field(&recorded, "main_cursor").is_some_and(|c| !matches!(c, PhpValue::Null));
        // The state before the call: the last report's.
        replayer.before(j == 0 && fresh);
        replayer.seen.borrow_mut().clear();
        replayer.world.notices.kept.borrow_mut().clear();
        let ran = replayer.run(op, &call_args);
        if main_apart {
            replayer.q_is_main = false;
        }
        let outcome = match ran {
            Ok(answer) => {
                let mut differences = Vec::new();
                replayer.compare(&answer, &recorded, &mut differences);
                Ok(differences)
            }
            Err(reason) => {
                // Keep the recording's memory as setup.php updated it.
                replayer.remember(&recorded);
                if op == "new" {
                    replayer
                        .states
                        .insert("q".to_owned(), QueryState::default());
                }
                if op == "go_to" {
                    replayer
                        .states
                        .insert("main".to_owned(), QueryState::default());
                    replayer.q_is_main = false;
                }
                Err(reason)
            }
        };
        checks.push(CallCheck {
            context: context(j, op),
            group: group(op),
            outcome,
            statements,
        });
    }
    // Remove the step's recorders and filters.
    for name in record.iter().chain(
        filters
            .iter()
            .filter_map(|f| f[0].as_str().map(str::to_owned))
            .collect::<Vec<_>>()
            .iter(),
    ) {
        replayer
            .world
            .hooks
            .remove_all_filters(&HookName::from(name.as_str()), None)
            .ok();
    }
}

impl Replayer<'_> {
    /// The queries and globals as the recording last reported them; `skip_q` leaves the step's new query as it was
    /// built.
    fn before(&mut self, skip_q: bool) {
        for which in ["q", "main"] {
            let which = self.resolve(which);
            if skip_q && which == "q" {
                continue;
            }
            let (Some(diff), Some(cursor)) = (
                self.last_state.get(&which).cloned(),
                self.last_cursor.get(&which).cloned(),
            ) else {
                continue;
            };
            let mut state = self.states.get(&which).cloned().unwrap_or_default();
            self.overlay(&mut state, &diff, Some(&cursor));
            self.states.insert(which, state);
        }
        if let Some(line) = self.last_globals.clone()
            && !skip_q
        {
            self.overlay_globals(&line);
        }
    }

    /// The memory a skipped call's report updates: the states its hooks and itself reported, and the globals.
    fn remember(&mut self, report: &PhpValue) {
        if let Some(hooks) = field(report, "hooks") {
            for (_, hook) in entries(hooks) {
                if let Some(args) = field(hook, "args") {
                    for (_, a) in entries(args) {
                        if let (Some(which), Some(state)) = (field(a, "query"), field(a, "state")) {
                            let which = self.resolve(&text(which));
                            let cursor = field(a, "cursor").map(text);
                            self.recorded_state(&which, state, cursor);
                        }
                    }
                }
            }
        }
        for (state_key, cursor_key, which) in [
            ("state", "cursor", "q"),
            ("main_state", "main_cursor", "main"),
        ] {
            if let Some(diff) = field(report, state_key)
                .filter(|d| !matches!(d, PhpValue::Null))
                .cloned()
            {
                let which = self.resolve(which);
                let cursor = field(report, cursor_key).map(text);
                self.recorded_state(&which, &diff, cursor);
            }
        }
        self.last_globals = field(report, "globals").map(text);
    }
}

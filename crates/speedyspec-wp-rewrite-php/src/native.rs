//! The native functions the facade calls. `call` runs a `WP_Rewrite` method: through the bus for the operations that
//! are use cases (so PHP can override one by binding its key), directly on the service for the rest.

use std::cell::RefCell;
use std::rc::Rc;

use speedyspec_container::Container;
use speedyspec_cqrs::{HandlerRef, QueryRef};
use speedyspec_php::ext_php_rs::builders::FunctionBuilder;
use speedyspec_php::native::{self, Args, NativeError};
use speedyspec_php_ext::{PhpObject, Value};
use speedyspec_router::wordpress::{matches_map_with, php_urlencode};
use speedyspec_routing::{EndpointMask, PermastructArgs, Rule, RulePriority};
use speedyspec_wp_rewrite::{
    AddExternalRule, AddPermastruct, AddRewriteEndpoint, AddRewriteRule, AddRewriteTag,
    EndpointQueryVar, FlushRewriteRules, GenerateAllRewriteRules, GenerateRandomRewriteRules,
    GetIis7RewriteRules, GetModRewriteRules, GetRewriteRules, IndexPermalinks, InitRewrite,
    LoopMatch, RawRule, RemovePermastruct, RemoveRewriteTag, RewriteError, RewriteService,
    RewriteState, RewriteStateSource, RuleQuery, RulesOutcome, SetCategoryBase,
    SetPermalinkStructure, SetRandomBase, SetTagBase, WpRouting,
};

use crate::adapters::{php_bytes, php_string};
use crate::values::{arg, int, items, key_text, rules_value, text, truthy};
use crate::{PhpPageByPath, PhpPcre, PhpRewriteState};
use speedyspec_php_ext::Key;
use speedyspec_router::WpSubject;
use speedyspec_routing::{QueryValue, RuleMatch};

const NATIVE: &str = "SpeedySpec\\WpRewrite\\Native\\";

pub(crate) struct Shared {
    pub(crate) container: Rc<Container>,
    pub(crate) service: Rc<RewriteService>,
    pub(crate) routing: Rc<WpRouting>,
}

thread_local! {
    static SHARED: RefCell<Option<Rc<Shared>>> = const { RefCell::new(None) };
}

pub(crate) fn install(
    container: Rc<Container>,
    service: Rc<RewriteService>,
    routing: Rc<WpRouting>,
) {
    SHARED.with(|s| {
        *s.borrow_mut() = Some(Rc::new(Shared {
            container,
            service,
            routing,
        }))
    });
}

pub(crate) fn shared() -> Result<Rc<Shared>, NativeError> {
    SHARED
        .with(|s| s.borrow().clone())
        .ok_or_else(|| NativeError::throw("RuntimeException", "the rewrite API is not available"))
}

fn fail(err: impl std::fmt::Display) -> NativeError {
    NativeError::throw("RuntimeException", err.to_string())
}

/// A PHP callback's exception is rethrown unchanged, as in WordPress; any other failure is a `RuntimeException`.
fn rewrite_error(err: RewriteError) -> NativeError {
    if let Some(exception) = err.cause.as_ref().and_then(|c| c.downcast_ref::<Value>()) {
        return NativeError::Rethrow(exception.clone());
    }
    fail(err.message)
}

fn optional(value: Option<String>) -> Value {
    value.map_or(Value::Bool(false), Value::Str)
}

fn flag(args: &[Value], i: usize, default: bool) -> bool {
    arg(args, i).map_or(default, truthy)
}

/// `add_permastruct()`'s `$args`: a non-array is `with_front`, a fourth argument is `ep_mask`, unknown keys are
/// dropped and the rest default as WordPress's `wp_parse_args()` does.
fn permastruct_args(args: &[Value]) -> PermastructArgs {
    let defaults = PermastructArgs::default();
    let mut parsed = defaults;
    match arg(args, 2) {
        Some(Value::Array(entries)) => {
            for (key, value) in entries {
                match key_text(key).as_str() {
                    "with_front" => parsed.with_front = truthy(value),
                    "ep_mask" => parsed.ep_mask = EndpointMask(int(value) as u32),
                    "paged" => parsed.paged = truthy(value),
                    "feed" => parsed.feed = truthy(value),
                    "forcomments" => parsed.forcomments = truthy(value),
                    "walk_dirs" => parsed.walk_dirs = truthy(value),
                    "endpoints" => parsed.endpoints = truthy(value),
                    _ => {}
                }
            }
        }
        Some(other) => parsed.with_front = truthy(other),
        None => {}
    }
    if let Some(mask) = arg(args, 3) {
        parsed.ep_mask = EndpointMask(int(mask) as u32);
    }
    parsed
}

/// `add_permastruct()`'s `$args` as WordPress keeps them: `array_intersect_key()` with the defaults, then
/// `wp_parse_args()`, the caller's values unchanged.
fn permastruct_given(args: &[Value]) -> Value {
    let mut entries: Vec<(Key, Value)> = [
        ("with_front", Value::Bool(true)),
        ("ep_mask", Value::Int(0)),
        ("paged", Value::Bool(true)),
        ("feed", Value::Bool(true)),
        ("forcomments", Value::Bool(false)),
        ("walk_dirs", Value::Bool(true)),
        ("endpoints", Value::Bool(true)),
    ]
    .into_iter()
    .map(|(name, value)| (Key::Str(name.into()), value))
    .collect();
    let mut set = |name: &str, value: &Value| {
        if let Some(entry) = entries.iter_mut().find(|(key, _)| key_text(key) == name) {
            entry.1 = value.clone();
        }
    };
    match arg(args, 2) {
        Some(Value::Array(given)) => {
            for (key, value) in given {
                set(&key_text(key), value);
            }
        }
        Some(other) => set("with_front", other),
        None => {}
    }
    if let Some(mask) = arg(args, 3) {
        set("ep_mask", mask);
    }
    Value::Array(entries)
}

/// The entry `add_endpoint()` appends: `array( $places, $name, $query_var )`, `true` or `null` being the name.
fn endpoint_given(args: &[Value]) -> Value {
    let name = arg(args, 0).cloned().unwrap_or(Value::Null);
    let query_var = match arg(args, 2) {
        None | Some(Value::Bool(true)) | Some(Value::Null) => name.clone(),
        Some(other) => other.clone(),
    };
    Value::Array(vec![
        (Key::Int(0), arg(args, 1).cloned().unwrap_or(Value::Null)),
        (Key::Int(1), name),
        (Key::Int(2), query_var),
    ])
}

fn rule_query(value: Option<&Value>) -> RuleQuery {
    match value {
        Some(Value::Array(entries)) => RuleQuery::Pairs(
            entries
                .iter()
                .filter(|(_, v)| !matches!(v, Value::Bool(false) | Value::Null))
                .map(|(k, v)| (key_text(k), text(v)))
                .collect(),
        ),
        Some(other) => RuleQuery::Text(text(other)),
        None => RuleQuery::Text(String::new()),
    }
}

/// `$query_var` of `add_endpoint()`: `true` or `null` is the name, any other falsy value is none.
fn endpoint_query_var(value: Option<&Value>) -> EndpointQueryVar {
    match value {
        None | Some(Value::Bool(true)) | Some(Value::Null) => EndpointQueryVar::SameAsName,
        Some(v) if !truthy(v) => EndpointQueryVar::None,
        Some(v) => EndpointQueryVar::Named(text(v)),
    }
}

fn rules_or_empty(rules: Vec<Rule>) -> Value {
    rules_value(&rules)
}

/// `using_index_permalinks()`'s result: `preg_match()`'s `1` or `0`, or `false`. An empty structure is `false` without
/// a match; an index Rust cannot answer for exactly went to PHP's own `preg_match` (the `pcre` port), so its warning
/// and its `false` are WordPress's.
fn index_permalinks(service: &RewriteService, state: &RewriteState) -> Result<Value, NativeError> {
    if !service.using_permalinks(state) {
        return Ok(Value::Bool(false));
    }
    Ok(
        match service
            .using_index_permalinks(state)
            .map_err(rewrite_error)?
        {
            IndexPermalinks::Yes => Value::Int(1),
            IndexPermalinks::No => Value::Int(0),
            IndexPermalinks::InvalidPattern => Value::Bool(false),
        },
    )
}

/// A URI index as a PHP array: URIs to IDs (pages' as integers, from `array_keys()`; attachments' as strings, from `$wpdb`), an integer-like URI becoming an integer key, as PHP makes it.
fn uri_index_value(index: &[(String, String)], string_ids: bool) -> Value {
    Value::Array(
        index
            .iter()
            .map(|(uri, id)| {
                let canonical = uri.parse::<i64>().ok().filter(|n| n.to_string() == *uri);
                let key = canonical.map_or_else(|| Key::Str(uri.clone()), Key::Int);
                let id = if string_ids {
                    Value::Str(id.clone())
                } else {
                    Value::Int(id.parse().unwrap_or(0))
                };
                (key, id)
            })
            .collect(),
    )
}

/// Runs one `WP_Rewrite` method on `object`.
fn call_method(
    shared: &Shared,
    object: PhpObject,
    method: &str,
    args: &[Value],
) -> Result<Value, NativeError> {
    let state = PhpRewriteState::new(object);
    let state = match method {
        "add_permastruct" => state.with_given_permastruct(
            arg(args, 0).map(text).unwrap_or_default(),
            permastruct_given(args),
        ),
        "add_endpoint" => state.with_given_endpoint(endpoint_given(args)),
        _ => state,
    };
    let source: Rc<dyn RewriteStateSource> = Rc::new(state);
    let c = &shared.container;
    let s = shared.service.as_ref();
    let bus = |err: speedyspec_cqrs::BusError| fail(err);
    let string = |i: usize| arg(args, i).map(text).unwrap_or_default();

    macro_rules! command {
        ($message:expr) => {{
            HandlerRef::new(c.clone())
                .call($message)
                .map_err(bus)?
                .map_err(rewrite_error)?;
            Ok(Value::Null)
        }};
    }
    macro_rules! query {
        ($message:expr) => {
            QueryRef::new(c.clone())
                .call($message)
                .map_err(bus)?
                .map_err(rewrite_error)
        };
    }
    /// Reads the state, runs `$body` on it, writes it back.
    macro_rules! direct {
        (|$state:ident| $body:expr) => {{
            #[allow(unused_mut)]
            let mut $state = source.load().map_err(rewrite_error)?;
            let before = $state.clone();
            let result = $body;
            if $state != before {
                source.store(&$state);
            }
            Ok(result)
        }};
    }

    match method {
        "init" => command!(InitRewrite { source }),
        "add_rule" => {
            let after = if string(2).is_empty() || string(2) == "bottom" {
                RulePriority::Bottom
            } else {
                RulePriority::Top
            };
            command!(AddRewriteRule {
                source,
                regex: string(0),
                query: rule_query(arg(args, 1)),
                after
            })
        }
        "add_external_rule" => command!(AddExternalRule {
            source,
            regex: string(0),
            query: string(1)
        }),
        "add_rewrite_tag" => command!(AddRewriteTag {
            source,
            tag: string(0),
            regex: string(1),
            query: string(2)
        }),
        "remove_rewrite_tag" => command!(RemoveRewriteTag {
            source,
            tag: string(0)
        }),
        "add_permastruct" => {
            command!(AddPermastruct {
                source,
                name: string(0),
                structure: string(1),
                args: permastruct_args(args)
            })
        }
        "remove_permastruct" => command!(RemovePermastruct {
            source,
            name: string(0)
        }),
        "add_endpoint" => command!(AddRewriteEndpoint {
            source,
            name: string(0),
            places: EndpointMask(arg(args, 1).map_or(0, int) as u32),
            query_var: endpoint_query_var(arg(args, 2)),
        }),
        "flush_rules" => command!(FlushRewriteRules {
            source,
            hard: flag(args, 0, true)
        }),
        "set_permalink_structure" => command!(SetPermalinkStructure {
            source,
            structure: string(0)
        }),
        "set_category_base" => command!(SetCategoryBase {
            source,
            base: string(0)
        }),
        "set_tag_base" => command!(SetTagBase {
            source,
            base: string(0)
        }),
        "set_random_base" => command!(SetRandomBase {
            source,
            base: string(0)
        }),
        "random_rewrite_rules" => query!(GenerateRandomRewriteRules { source }).map(rules_or_empty),
        "using_permalinks" => direct!(|st| Value::Bool(s.using_permalinks(&st))),
        "using_index_permalinks" => direct!(|st| index_permalinks(s, &st)?),
        "using_mod_rewrite_permalinks" => {
            direct!(|st| Value::Bool(s.using_mod_rewrite_permalinks(&st).map_err(rewrite_error)?))
        }
        "page_uri_index" => {
            let (pages, attachments) = s.page_uri_index().map_err(rewrite_error)?;
            Ok(Value::Array(vec![
                (Key::Int(0), uri_index_value(&pages, false)),
                (Key::Int(1), uri_index_value(&attachments, true)),
            ]))
        }
        "preg_index" => direct!(|st| Value::Str(s.preg_index(&st, &string(0)))),
        "get_random_base" => {
            direct!(|st| Value::Str(s.get_random_base(&st).map_err(rewrite_error)?))
        }
        "post_permalinks_share_random_base" => {
            direct!(|st| Value::Bool(s.post_permalinks_share_random_base(&st)))
        }
        "refresh_rewrite_rules" => direct!(|st| {
            s.refresh_rewrite_rules(&mut st, source.as_ref())
                .map_err(rewrite_error)?;
            Value::Null
        }),
        "wp_rewrite_rules" => {
            let rules = query!(GetRewriteRules {
                source: source.clone()
            })?;
            // Plain permalinks leave WordPress's `$this->rules` as '', which is what it returns.
            Ok(if rules.is_empty() {
                Value::Str(String::new())
            } else {
                rules_or_empty(rules)
            })
        }
        "rewrite_rules" => query!(GenerateAllRewriteRules { source }).map(rules_or_empty),
        "mod_rewrite_rules" => query!(GetModRewriteRules { source }).map(Value::Str),
        "iis7_url_rewrite_rules" => query!(GetIis7RewriteRules {
            source,
            add_parent_tags: flag(args, 0, false)
        })
        .map(Value::Str),
        "generate_rewrite_rules" => {
            let permastruct_args = PermastructArgs {
                with_front: true,
                ep_mask: EndpointMask(arg(args, 1).map_or(0, int) as u32),
                paged: flag(args, 2, true),
                feed: flag(args, 3, true),
                forcomments: flag(args, 4, false),
                walk_dirs: flag(args, 5, true),
                endpoints: flag(args, 6, true),
            };
            query!(speedyspec_wp_rewrite::GeneratePermastructRules {
                source,
                structure: string(0),
                args: permastruct_args
            })
            .map(rules_or_empty)
        }
        "generate_rewrite_rule" => {
            let permastruct_args = PermastructArgs {
                with_front: true,
                ep_mask: EndpointMask::NONE,
                paged: false,
                feed: false,
                forcomments: false,
                walk_dirs: flag(args, 1, false),
                endpoints: true,
            };
            query!(speedyspec_wp_rewrite::GeneratePermastructRules {
                source,
                structure: string(0),
                args: permastruct_args
            })
            .map(rules_or_empty)
        }
        "page_rewrite_rules" => {
            direct!(|st| rules_or_empty(s.page_rewrite_rules(&mut st).map_err(rewrite_error)?))
        }
        "get_date_permastruct" => direct!(|st| optional(s.get_date_permastruct(&mut st))),
        "get_year_permastruct" => direct!(|st| optional(s.get_year_permastruct(&mut st))),
        "get_month_permastruct" => direct!(|st| optional(s.get_month_permastruct(&mut st))),
        "get_day_permastruct" => direct!(|st| optional(s.get_day_permastruct(&mut st))),
        "get_category_permastruct" => direct!(|st| optional(s.get_category_permastruct(&st))),
        "get_tag_permastruct" => direct!(|st| optional(s.get_tag_permastruct(&st))),
        "get_extra_permastruct" => direct!(|st| optional(s.get_extra_permastruct(&st, &string(0)))),
        "get_author_permastruct" => direct!(|st| optional(s.get_author_permastruct(&mut st))),
        "get_search_permastruct" => direct!(|st| optional(s.get_search_permastruct(&mut st))),
        "get_page_permastruct" => direct!(|st| optional(s.get_page_permastruct(&mut st))),
        "get_feed_permastruct" => direct!(|st| optional(s.get_feed_permastruct(&mut st))),
        "get_comment_feed_permastruct" => {
            direct!(|st| optional(s.get_comment_feed_permastruct(&mut st)))
        }
        other => Err(fail(format!("WP_Rewrite::{other}() is not ported"))),
    }
}

fn native_call(args: &[Value]) -> Result<Value, NativeError> {
    let shared = shared()?;
    let object = args
        .first()
        .cloned()
        .and_then(PhpObject::new)
        .ok_or_else(|| fail("WP_Rewrite methods need their object"))?;
    let method = args.get(1).map(text).unwrap_or_default();
    let method_args: Vec<Value> = args
        .get(2)
        .map(|a| items(a).into_iter().map(|(_, v)| v).collect())
        .unwrap_or_default();
    call_method(&shared, object, &method, &method_args)
}

/// A PHP array of captures as a sparse index map, as PHP's array may be: a huge integer key costs one entry, not an
/// allocation up to it. A null capture is unset (`isset()` is false for it).
fn captures_of(matches: Option<&Value>) -> std::collections::HashMap<usize, String> {
    matches
        .map(items)
        .unwrap_or_default()
        .into_iter()
        .filter(|(_, value)| !matches!(value, Value::Null))
        .filter_map(|(key, value)| Some((key_text(&key).parse::<usize>().ok()?, text(&value))))
        .collect()
}

/// `WP_MatchesMapRegex::apply()`, byte for byte: a subject or capture that is not UTF-8 (a URL-decoded path) is
/// URL-encoded as PHP's `urlencode()` encodes its bytes.
fn native_matches_map(args: &[Value]) -> Result<Value, NativeError> {
    let subject = args.first().map(php_bytes).unwrap_or_default();
    let captures: std::collections::HashMap<usize, Vec<u8>> = args
        .get(1)
        .map(items)
        .unwrap_or_default()
        .into_iter()
        .filter(|(_, value)| !matches!(value, Value::Null))
        .filter_map(|(key, value)| Some((key_text(&key).parse::<usize>().ok()?, php_bytes(&value))))
        .collect();
    Ok(php_string(speedyspec_wp_rewrite::matches_map_with(
        &subject,
        |n| captures.get(&n).map(Vec::as_slice),
    )))
}

/// WordPress's default `WP_MatchesMapRegex::$_pattern`.
const MATCHES_PATTERN: &str = r"(\$matches\[[1-9]+[0-9]*\])";

/// A private property of a `WP_MatchesMapRegex`, read live from the object (`get_mangled_object_vars()` names it
/// `"\0WP_MatchesMapRegex\0name"`).
fn matches_property(object: &Value, name: &str) -> Result<Value, NativeError> {
    let vars = speedyspec_php::call(
        &Value::Str("get_mangled_object_vars".into()),
        std::slice::from_ref(object),
    )
    .map_err(fail)?;
    let mangled = format!("\0WP_MatchesMapRegex\0{name}");
    // `_pattern` is public: its name is not mangled.
    Ok(items(&vars)
        .into_iter()
        .find(|(key, _)| {
            let key = key_text(key);
            key == mangled || key == name
        })
        .map_or(Value::Null, |(_, value)| value))
}

/// `WP_MatchesMapRegex::callback( $matches )`: the URL-encoded capture the reference names, or `''`.
fn native_matches_callback(args: &[Value]) -> Result<Value, NativeError> {
    let object = args.first().cloned().unwrap_or(Value::Null);
    let reference = args
        .get(1)
        .map(items)
        .unwrap_or_default()
        .into_iter()
        .find(|(key, _)| key_text(key) == "0")
        .map(|(_, value)| text(&value))
        .unwrap_or_default();
    // `(int) substr( $matches[0], 9, -1 )`
    let bytes = reference.as_bytes();
    let inner = if bytes.len() > 9 {
        &bytes[9..bytes.len() - 1]
    } else {
        &[][..]
    };
    let index = String::from_utf8_lossy(inner).into_owned();
    let index = int(&Value::Str(index));
    let matches = matches_property(&object, "_matches")?;
    let capture = usize::try_from(index)
        .ok()
        .and_then(|i| captures_of(Some(&matches)).remove(&i));
    Ok(Value::Str(
        capture.map_or_else(String::new, |c| php_urlencode(&c)),
    ))
}

/// `WP_MatchesMapRegex::_map()`: the subject with its references substituted. A plugin may change `$_pattern`, and
/// then PCRE decides what matches, so PHP's own `preg_replace_callback()` runs.
fn native_matches_map_private(args: &[Value]) -> Result<Value, NativeError> {
    let object = args.first().cloned().unwrap_or(Value::Null);
    let pattern = matches_property(&object, "_pattern")?;
    let subject = matches_property(&object, "_subject")?;
    if let (Value::Str(p), Value::Str(subject)) = (&pattern, &subject)
        && p == MATCHES_PATTERN
    {
        let captures = captures_of(Some(&matches_property(&object, "_matches")?));
        return Ok(Value::Str(matches_map_with(subject, |n| {
            captures.get(&n).map(String::as_str)
        })));
    }
    let callback = Value::Array(vec![
        (Key::Int(0), object),
        (Key::Int(1), Value::Str("callback".into())),
    ]);
    speedyspec_php::call(
        &Value::Str("preg_replace_callback".into()),
        &[pattern, callback, subject],
    )
    .map_err(fail)
}

fn query_value(value: &QueryValue) -> Value {
    match value {
        QueryValue::Text(text) => Value::Str(text.clone()),
        QueryValue::Map(entries) => Value::Array(
            entries
                .iter()
                .map(|(k, v)| (php_key(k), query_value(v)))
                .collect(),
        ),
    }
}

/// PHP turns a decimal-integer string key into an integer key.
fn php_key(key: &str) -> Key {
    match key.parse::<i64>() {
        Ok(i) if i.to_string() == key => Key::Int(i),
        _ => Key::Str(key.to_string()),
    }
}

fn match_value(found: Option<RuleMatch>) -> Value {
    let entry = |name: &str, value: Value| (Key::Str(name.into()), value);
    match found {
        Some(m) => Value::Array(vec![
            entry("matched_rule", Value::Str(m.matched_rule)),
            entry("matched_query", Value::Str(m.matched_query)),
            entry(
                "perma_query_vars",
                Value::Array(
                    m.query_vars
                        .iter()
                        .map(|(k, v)| (php_key(k), query_value(v)))
                        .collect(),
                ),
            ),
        ]),
        None => Value::Array(vec![
            entry("matched_rule", Value::Null),
            entry("matched_query", Value::Null),
            entry("perma_query_vars", Value::Null),
        ]),
    }
}

/// `parse_str( $query, $perma_query_vars )`, by PHP itself: its nested arrays and name mangling are PHP's own.
fn php_parse_str(query: Value) -> Result<Value, NativeError> {
    let code = r#"return static function ($query) {
        parse_str($query, $perma_query_vars);
        return $perma_query_vars;
    };"#;
    speedyspec_php::eval("speedyspec://wp-rewrite-parse-str", code)
        .and_then(|parse| speedyspec_php::call(&parse, &[query]))
        .map_err(fail)
}

fn loop_match_value(found: LoopMatch) -> Result<Value, NativeError> {
    let query = php_string(found.matched_query);
    let entry = |name: &str, value: Value| (Key::Str(name.into()), value);
    Ok(Value::Array(vec![
        entry("matched_rule", php_string(found.matched_rule)),
        entry("matched_query", query.clone()),
        entry("perma_query_vars", php_parse_str(query)?),
    ]))
}

/// `$rewrite` as bytes, through PHP's `array_keys()` and `array_values()`: for an array Rust cannot take whole (a key
/// that is not UTF-8).
fn raw_rules(rewrite: &Value) -> Result<Vec<RawRule>, NativeError> {
    let array = |function: &str| {
        speedyspec_php::call(&Value::Str(function.into()), std::slice::from_ref(rewrite))
            .map(|value| crate::values::list(&value))
            .map_err(fail)
    };
    let patterns = array("array_keys")?;
    let queries = array("array_values")?;
    Ok(patterns
        .iter()
        .zip(&queries)
        .map(|(pattern, query)| RawRule {
            pattern: php_bytes(pattern),
            query: php_bytes(query),
        })
        .collect())
}

/// `speedyspec_rewrite_match( $rewrite, $requested_path, $requested_file )`: `WP::parse_request`'s rule loop, run to
/// the end in Rust (PCRE through PHP's `preg_match` for each rule no Rust engine compiles). Null when there are no
/// rules; otherwise the matched rule, query and query variables, null when nothing matched.
fn native_rewrite_match(args: &Args<'_>) -> Result<Value, NativeError> {
    let shared = shared()?;
    let subject = WpSubject {
        requested_path: text(&args.value(1)?),
        requested_file: text(&args.value(2)?),
    };
    let guard = PhpPageByPath::new();
    let outcome = match args.value(0) {
        Ok(rewrite) => {
            shared
                .routing
                .resolve_rules(crate::values::rules(&rewrite), &subject, &guard, &PhpPcre)
        }
        // A key that is not UTF-8: the rules cannot reach the router, so WordPress's loop runs from the first rule.
        Err(_) => {
            let rules = raw_rules(&args.pass(0))?;
            shared
                .routing
                .resolve_raw_rules(&rules, &subject, &guard, &PhpPcre)
        }
    }
    // The page check's own failure (a PHP exception) is what WordPress lets out, not the unanswered guard.
    .map_err(|err| rewrite_error(guard.take_failure().unwrap_or(err)))?;
    match outcome {
        RulesOutcome::NoRewrite => Ok(Value::Null),
        RulesOutcome::NoMatch => Ok(match_value(None)),
        RulesOutcome::Matched(m) => Ok(match_value(Some(m))),
        RulesOutcome::MatchedQuery(found) => loop_match_value(found),
    }
}

pub(crate) fn functions() -> Vec<FunctionBuilder<'static>> {
    vec![
        native::raw_function("speedyspec_rewrite_match", native_rewrite_match),
        native::function(&format!("{NATIVE}call"), native_call),
        native::function(&format!("{NATIVE}matches_map"), native_matches_map),
        native::function(
            &format!("{NATIVE}matches_callback"),
            native_matches_callback,
        ),
        native::function(
            &format!("{NATIVE}matches_map_private"),
            native_matches_map_private,
        ),
    ]
}

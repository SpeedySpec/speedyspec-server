//! The compat/query-parse recording as the replays read it: the scenarios, the scenario markers as values, the
//! two baselines the `defaults` scenario records, and the rebuild of a step's full state from its diff
//! (compat_query_diff() and compat_query_vars_diff() in compat/query-parse/setup.php), compared in order.

use std::cell::RefCell;
use std::rc::Rc;

use speedyspec_php_serialize::{PhpKey, PhpValue, from_hook_value, to_hook_value};
use speedyspec_wp_hooks::WpHookApi;
use speedyspec_wp_hooks_contracts::{Callback, HookError, HookName, HookValue};
use speedyspec_wp_query::QueryExposure;
use speedyspec_wp_query_contracts::{QueryError, QueryState};

use super::{Scenario, decode, php_key, s, scenarios};

/// The scenarios of compat/query-parse, in `scenarios.json` order, but `arrayAccess-*`: their query vars are a live
/// `ArrayObject`, whose offsets only PHP can run, so speedyspec-wp-query-php's parse replay (both passes) replays them.
pub fn parse_scenarios() -> Vec<Scenario> {
    let mut scenarios = scenarios("query-parse", false);
    scenarios.retain(|scenario| !scenario.name.starts_with("arrayAccess-"));
    scenarios
}

/// The scenarios of compat/query-parse-rest, in `scenarios.json` order.
pub fn rest_scenarios() -> Vec<Scenario> {
    scenarios("query-parse-rest", false)
}

/// A scenario argument as setup.php's `compat_value()` (and the driver) makes it: `{"compat_object": fields}` a
/// `stdClass`, `{"compat_stringable": text}` a `Compat_Stringable`, `{"int": "PHP_INT_MIN"}` that int, anywhere in
/// an array; everything else as [`decode`] reads it.
pub fn arg(value: &serde_json::Value) -> PhpValue {
    match value {
        serde_json::Value::Array(items) => PhpValue::Array(
            items
                .iter()
                .enumerate()
                .map(|(i, v)| (PhpKey::Int(i as i64), arg(v)))
                .collect(),
        ),
        serde_json::Value::Object(map) if map.len() == 1 && map.contains_key("compat_object") => {
            let PhpValue::Array(properties) = arg(&map["compat_object"]) else {
                panic!("an object's fields are an array");
            };
            PhpValue::Object {
                class: "stdClass".into(),
                properties,
            }
        }
        serde_json::Value::Object(map)
            if map.len() == 1 && map.contains_key("compat_stringable") =>
        {
            stringable(
                map["compat_stringable"]
                    .as_str()
                    .expect("a stringable's text"),
            )
        }
        serde_json::Value::Object(map) if map.len() == 1 && map.contains_key("int") => {
            match map["int"].as_str().expect("a named int") {
                "PHP_INT_MIN" => PhpValue::Int(i64::MIN),
                "PHP_INT_MAX" => PhpValue::Int(i64::MAX),
                other => panic!("an unrecorded int {other}"),
            }
        }
        serde_json::Value::Object(map) if map.len() == 1 && map.contains_key("bytes") => {
            PhpValue::Str(base64(map["bytes"].as_str().expect("base64 text")))
        }
        serde_json::Value::Object(map) if map.contains_key("array") => PhpValue::Array(
            map["array"]
                .as_array()
                .unwrap()
                .iter()
                .map(|pair| {
                    let key = match &pair[0] {
                        serde_json::Value::Number(n) => PhpKey::Int(n.as_i64().unwrap()),
                        serde_json::Value::String(k) => php_key(k),
                        other => panic!("an unrecorded key form {other}"),
                    };
                    (key, arg(&pair[1]))
                })
                .collect(),
        ),
        other => decode(other),
    }
}

/// The bytes of standard base64 `text` (the recorder's `{"bytes": …}` for a string that is not UTF-8).
fn base64(text: &str) -> Vec<u8> {
    let digit = |c: u8| -> u32 {
        match c {
            b'A'..=b'Z' => u32::from(c - b'A'),
            b'a'..=b'z' => u32::from(c - b'a') + 26,
            b'0'..=b'9' => u32::from(c - b'0') + 52,
            b'+' => 62,
            b'/' => 63,
            other => panic!("not base64: {}", other as char),
        }
    };
    let clean: Vec<u8> = text.bytes().filter(|b| *b != b'=').collect();
    let mut out = Vec::with_capacity(clean.len() * 3 / 4);
    for chunk in clean.chunks(4) {
        let mut n = 0u32;
        for (i, c) in chunk.iter().enumerate() {
            n |= digit(*c) << (18 - 6 * i);
        }
        let bytes = [(n >> 16) as u8, (n >> 8) as u8, n as u8];
        out.extend_from_slice(&bytes[..chunk.len() - 1]);
    }
    out
}

/// A recorded value: [`arg`]'s reading, which is the recorder's encoding plus the scenario markers.
pub fn record(value: &serde_json::Value) -> PhpValue {
    arg(value)
}

/// A `Compat_Stringable` holding `text`.
pub fn stringable(text: &str) -> PhpValue {
    PhpValue::Object {
        class: "Compat_Stringable".into(),
        properties: vec![(PhpKey::Str(b"text".to_vec()), s(text))],
    }
}

/// `$array[ $name ]` of a decoded array, for a string key; `None` when missing.
pub fn field<'a>(value: &'a PhpValue, name: &str) -> Option<&'a PhpValue> {
    let PhpValue::Array(items) = value else {
        return None;
    };
    let key = php_key(name);
    items.iter().find(|(k, _)| *k == key).map(|(_, v)| v)
}

/// The entries of a decoded array.
pub fn entries(value: &PhpValue) -> &[(PhpKey, PhpValue)] {
    match value {
        PhpValue::Array(items) => items,
        other => panic!("not an array: {other:?}"),
    }
}

/// A key as a property name.
fn name(key: &PhpKey) -> String {
    match key {
        PhpKey::Str(s) => String::from_utf8(s.clone()).expect("a property name is UTF-8"),
        PhpKey::Int(i) => i.to_string(),
    }
}

/// What the `defaults` scenario records: a fresh `new WP_Query()`'s properties in declaration order, and
/// `fill_query_vars( array() )`'s answer.
pub struct Baselines {
    pub props: Vec<(String, PhpValue)>,
    pub fill: Vec<(PhpKey, PhpValue)>,
}

impl Baselines {
    /// The baselines from the recording's `defaults` scenario.
    pub fn recorded(scenarios: &[Scenario]) -> Baselines {
        let defaults = scenarios
            .iter()
            .find(|sc| sc.name == "defaults")
            .expect("the defaults scenario");
        let recorded = record(&defaults.recorded[0]["returned"]);
        Baselines {
            props: entries(field(&recorded, "props").unwrap())
                .iter()
                .map(|(k, v)| (name(k), v.clone()))
                .collect(),
            fill: entries(field(&recorded, "fill_query_vars").unwrap()).to_vec(),
        }
    }

    /// `query_vars` rebuilt from its diff (compat_query_vars_diff()): `{value}` for a value that is not an array;
    /// else the `leading` keys, the defaults' keys neither leading nor removed, then the `added` keys not leading,
    /// each from `changed` or `added`, else the default; with `order`, in that order instead.
    pub fn query_vars(&self, diff: &PhpValue) -> PhpValue {
        if let Some(value) = field(diff, "value") {
            return value.clone();
        }
        let keys = |f: &str| -> Vec<PhpKey> {
            field(diff, f)
                .map(|v| entries(v).iter().map(|(_, k)| key_of(k)).collect())
                .unwrap_or_default()
        };
        let pairs = |f: &str| -> Vec<(PhpKey, PhpValue)> {
            field(diff, f)
                .map(|v| entries(v).to_vec())
                .unwrap_or_default()
        };
        let (leading, removed, changed, added) = (
            keys("leading"),
            keys("removed"),
            pairs("changed"),
            pairs("added"),
        );
        let mut order: Vec<PhpKey> = leading.clone();
        for (k, _) in &self.fill {
            if !leading.contains(k) && !removed.contains(k) {
                order.push(k.clone());
            }
        }
        for (k, _) in &added {
            if !leading.contains(k) {
                order.push(k.clone());
            }
        }
        if field(diff, "order").is_some() {
            order = keys("order");
        }
        let value_of = |k: &PhpKey| -> PhpValue {
            changed
                .iter()
                .chain(added.iter())
                .chain(self.fill.iter())
                .find(|(key, _)| key == k)
                .map(|(_, v)| v.clone())
                .unwrap_or_else(|| panic!("the diff gives no value for {k:?}"))
        };
        PhpValue::Array(order.iter().map(|k| (k.clone(), value_of(k))).collect())
    }

    /// A query's properties rebuilt from compat_query_diff()'s `props`, `query_vars` and `unset`: the fresh
    /// properties in order, skipping the unset ones, `query_vars` from its diff (or `array()`), any other from
    /// `props` when there, else fresh; then the `props` the fresh query lacks.
    pub fn state(&self, diff: &PhpValue) -> Vec<(String, PhpValue)> {
        let props: Vec<(String, PhpValue)> = field(diff, "props")
            .map(|p| {
                entries(p)
                    .iter()
                    .map(|(k, v)| (name(k), v.clone()))
                    .collect()
            })
            .unwrap_or_default();
        let unset: Vec<String> = field(diff, "unset")
            .map(|u| {
                entries(u)
                    .iter()
                    .map(|(_, v)| match v {
                        PhpValue::Str(s) => String::from_utf8(s.clone()).unwrap(),
                        other => panic!("an unset name {other:?}"),
                    })
                    .collect()
            })
            .unwrap_or_default();
        let mut out = Vec::new();
        for (prop, fresh) in &self.props {
            if unset.contains(prop) {
                continue;
            }
            let value = if prop == "query_vars" {
                field(diff, "query_vars")
                    .map_or(PhpValue::Array(Vec::new()), |d| self.query_vars(d))
            } else {
                props
                    .iter()
                    .find(|(n, _)| n == prop)
                    .map_or_else(|| fresh.clone(), |(_, v)| v.clone())
            };
            out.push((prop.clone(), value));
        }
        for (prop, value) in props {
            if !self.props.iter().any(|(n, _)| *n == prop) {
                out.push((prop, value));
            }
        }
        out
    }
}

/// A recorded key name (a list entry of `leading`, `removed`, `order`) as the array key PHP stores.
fn key_of(value: &PhpValue) -> PhpKey {
    match value {
        PhpValue::Int(i) => PhpKey::Int(*i),
        PhpValue::Str(s) => php_key(std::str::from_utf8(s).expect("a UTF-8 key")),
        other => panic!("a key {other:?}"),
    }
}

/// A value as setup.php's `compat_plain()` reports it: an object as its class and properties (a `WP_Tax_Query` its
/// class, `queries`, `relation` and `queried_terms`), arrays entry by entry.
pub fn plain(value: &PhpValue) -> PhpValue {
    match value {
        PhpValue::Array(items) => {
            PhpValue::Array(items.iter().map(|(k, v)| (k.clone(), plain(v))).collect())
        }
        PhpValue::Object { class, properties } if class == "WP_Tax_Query" => {
            let prop = |n: &str| {
                properties
                    .iter()
                    .find(|(k, _)| *k == PhpKey::Str(n.as_bytes().to_vec()))
                    .map_or(PhpValue::Null, |(_, v)| plain(v))
            };
            PhpValue::Array(vec![
                (php_key("class"), s(class)),
                (php_key("queries"), prop("queries")),
                (php_key("relation"), prop("relation")),
                (php_key("queried_terms"), prop("queried_terms")),
            ])
        }
        PhpValue::Object { class, properties } => PhpValue::Array(vec![
            (php_key("class"), s(class)),
            (
                php_key("props"),
                PhpValue::Array(
                    properties
                        .iter()
                        .map(|(k, v)| (k.clone(), plain(v)))
                        .collect(),
                ),
            ),
        ]),
        other => other.clone(),
    }
}

/// The properties of a [`QueryState`] by name, in `WP_Query`'s declaration order (the `defaults` scenario's).
pub fn slots(state: &QueryState) -> Vec<(&'static str, Option<PhpValue>)> {
    let f = &state.flags;
    let typed = |b: Option<bool>| b.map(PhpValue::Bool);
    vec![
        ("query", state.query.clone()),
        ("query_vars", state.query_vars.clone()),
        ("tax_query", state.tax_query.clone()),
        ("meta_query", state.meta_query.clone()),
        ("date_query", state.date_query.clone()),
        ("queried_object", state.queried_object.clone()),
        ("queried_object_id", state.queried_object_id.clone()),
        ("request", state.request.clone()),
        ("posts", state.posts.clone()),
        ("post_count", state.post_count.clone()),
        ("current_post", state.current_post.clone()),
        ("before_loop", state.before_loop.clone()),
        ("in_the_loop", state.in_the_loop.clone()),
        ("post", state.post.clone()),
        ("comments", state.comments.clone()),
        ("comment_count", state.comment_count.clone()),
        ("current_comment", state.current_comment.clone()),
        ("comment", state.comment.clone()),
        ("found_posts", state.found_posts.clone()),
        ("max_num_pages", state.max_num_pages.clone()),
        ("max_num_comment_pages", state.max_num_comment_pages.clone()),
        ("is_single", f.is_single.clone()),
        ("is_preview", f.is_preview.clone()),
        ("is_page", f.is_page.clone()),
        ("is_archive", f.is_archive.clone()),
        ("is_date", f.is_date.clone()),
        ("is_year", f.is_year.clone()),
        ("is_month", f.is_month.clone()),
        ("is_day", f.is_day.clone()),
        ("is_time", f.is_time.clone()),
        ("is_author", f.is_author.clone()),
        ("is_category", f.is_category.clone()),
        ("is_tag", f.is_tag.clone()),
        ("is_tax", f.is_tax.clone()),
        ("is_search", f.is_search.clone()),
        ("is_feed", f.is_feed.clone()),
        ("is_comment_feed", f.is_comment_feed.clone()),
        ("is_trackback", f.is_trackback.clone()),
        ("is_home", f.is_home.clone()),
        ("is_privacy_policy", f.is_privacy_policy.clone()),
        ("is_404", f.is_404.clone()),
        ("is_embed", f.is_embed.clone()),
        ("is_paged", f.is_paged.clone()),
        ("is_admin", f.is_admin.clone()),
        ("is_attachment", f.is_attachment.clone()),
        ("is_singular", f.is_singular.clone()),
        ("is_robots", f.is_robots.clone()),
        ("is_favicon", f.is_favicon.clone()),
        ("is_sitemap", typed(f.is_sitemap)),
        ("is_random", typed(f.is_random)),
        ("is_posts_page", f.is_posts_page.clone()),
        ("is_post_type_archive", f.is_post_type_archive.clone()),
        ("query_vars_hash", state.query_vars_hash.clone()),
        ("query_vars_changed", state.query_vars_changed.clone()),
        ("thumbnails_cached", state.thumbnails_cached.clone()),
        (
            "allow_query_attachment_by_filename",
            state.allow_query_attachment_by_filename.clone(),
        ),
        ("stopwords", state.stopwords.clone()),
        ("compat_fields", state.compat_fields.clone()),
        ("compat_methods", state.compat_methods.clone()),
        ("query_cache_key", state.query_cache_key.clone()),
    ]
}

/// A [`QueryState`]'s properties as a step reports them: in declaration order, the unset ones left out, each
/// value as `compat_plain()` makes it.
pub fn reported(state: &QueryState) -> Vec<(String, PhpValue)> {
    slots(state)
        .into_iter()
        .filter_map(|(n, v)| v.map(|v| (n.to_owned(), plain(&v))))
        .collect()
}

/// `$q->$name = $value` in WP_Query's scope (setup.php's `compat_query_props()`), for a declared property.
pub fn set_prop(state: &mut QueryState, prop: &str, value: PhpValue) {
    let f = &mut state.flags;
    let typed = |v: &PhpValue| match v {
        PhpValue::Bool(b) => Some(*b),
        other => panic!("{prop} is a typed bool, given {other:?}"),
    };
    let slot = match prop {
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
        "is_sitemap" => {
            f.is_sitemap = typed(&value);
            return;
        }
        "is_random" => {
            f.is_random = typed(&value);
            return;
        }
        "is_posts_page" => &mut f.is_posts_page,
        "is_post_type_archive" => &mut f.is_post_type_archive,
        "query_vars_hash" => &mut state.query_vars_hash,
        "query_vars_changed" => &mut state.query_vars_changed,
        "thumbnails_cached" => &mut state.thumbnails_cached,
        "allow_query_attachment_by_filename" => &mut state.allow_query_attachment_by_filename,
        "stopwords" => &mut state.stopwords,
        "compat_fields" => &mut state.compat_fields,
        "compat_methods" => &mut state.compat_methods,
        "query_cache_key" => &mut state.query_cache_key,
        other => panic!("WP_Query declares no {other}"),
    };
    *slot = Some(value);
}

/// The flags as setup.php's `compat_query_flags()` reports them, in declaration order.
pub fn flags(state: &QueryState) -> PhpValue {
    PhpValue::Array(
        slots(state)
            .into_iter()
            .filter(|(n, _)| n.starts_with("is_"))
            .map(|(n, v)| (php_key(n), v.unwrap_or(PhpValue::Null)))
            .collect(),
    )
}

/// One hook a recorder saw: its name, the query it was given as its properties at that moment, and the other fields
/// a helper records (`wp_parse_str`'s `array`, `sanitize_key`'s `sanitized` and `key`…), in order.
#[derive(Clone, Debug, PartialEq)]
pub struct SeenHook {
    pub hook: String,
    pub class: Option<String>,
    pub state: Option<Vec<(String, PhpValue)>>,
    pub fields: Vec<(PhpKey, PhpValue)>,
}

impl SeenHook {
    /// A hook seen with nothing but its name.
    fn named(hook: &str) -> SeenHook {
        SeenHook {
            hook: hook.to_owned(),
            class: None,
            state: None,
            fields: Vec::new(),
        }
    }
}

/// The recorded `hooks` list as [`SeenHook`]s, each state rebuilt from its diff.
pub fn recorded_hooks(baselines: &Baselines, hooks: &PhpValue) -> Vec<SeenHook> {
    entries(hooks)
        .iter()
        .map(|(_, entry)| {
            let text = |n: &str| {
                field(entry, n).map(|v| match v {
                    PhpValue::Str(s) => String::from_utf8(s.clone()).unwrap(),
                    other => panic!("{n} {other:?}"),
                })
            };
            SeenHook {
                hook: text("hook").or_else(|| text("all")).expect("a hook name"),
                class: text("class"),
                state: field(entry, "state").map(|d| baselines.state(d)),
                fields: entries(entry)
                    .iter()
                    .filter(|(k, _)| {
                        !["hook", "all", "class", "state"]
                            .iter()
                            .any(|n| *k == php_key(n))
                    })
                    .cloned()
                    .collect(),
            }
        })
        .collect()
}

/// The PHP object a replay's query stands for: [`QueryExposure`] writes the state to it before a hook given
/// `$this` and reads it back after, as the PHP binding does, so the hook recorders see the state at that moment and
/// a helper's change to it reaches the rest of the method.
#[derive(Default)]
pub struct TestObject {
    pub state: RefCell<Option<QueryState>>,
    pub seen: Rc<RefCell<Vec<SeenHook>>>,
    /// The `$GLOBALS` the helpers read (`compat_exclusion_prefix`, `compat_locale`), as `global:replace` and the
    /// search environment set them.
    pub globals: RefCell<Vec<(String, PhpValue)>>,
}

impl QueryExposure for TestObject {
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

impl TestObject {
    /// `$GLOBALS[ $name ] = $value`.
    pub fn set_global(&self, name: &str, value: PhpValue) {
        let mut globals = self.globals.borrow_mut();
        match globals.iter_mut().find(|(n, _)| n == name) {
            Some(slot) => slot.1 = value,
            None => globals.push((name.to_owned(), value)),
        }
    }

    /// `$GLOBALS[ $name ] ?? null`.
    pub fn global(&self, name: &str) -> Option<PhpValue> {
        self.globals
            .borrow()
            .iter()
            .find(|(n, _)| n == name)
            .map(|(_, v)| v.clone())
            .filter(|v| *v != PhpValue::Null)
    }

    /// A helper's record of a hook given the query: its fields, then the query's class and state as the object
    /// holds them now (`compat_filter_search_columns`).
    fn note_with_state(&self, hook: &str, fields: Vec<(&str, PhpValue)>) {
        let state = self.state.borrow().as_ref().map(reported);
        self.seen.borrow_mut().push(SeenHook {
            hook: hook.to_owned(),
            class: state.as_ref().map(|_| "WP_Query".to_owned()),
            state,
            fields: fields.into_iter().map(|(k, v)| (php_key(k), v)).collect(),
        });
    }

    /// `compat_action_record( $q )`: the hook, and the query's class and state as the object holds them now.
    fn record(&self, hook: &str) {
        let state = self.state.borrow().as_ref().map(reported);
        self.seen.borrow_mut().push(SeenHook {
            hook: hook.to_owned(),
            class: state.as_ref().map(|_| "WP_Query".to_owned()),
            state,
            fields: Vec::new(),
        });
    }

    /// A helper's own record of a hook and what it was given.
    fn note(&self, hook: &str, fields: Vec<(&str, PhpValue)>) {
        self.seen.borrow_mut().push(SeenHook {
            fields: fields.into_iter().map(|(k, v)| (php_key(k), v)).collect(),
            ..SeenHook::named(hook)
        });
    }

    /// `$q->tax_query->queries[0][ $name ] = $value` when the first clause is an array (`compat_action_tax_*`).
    fn change_first_clause(&self, name: &str, value: PhpValue) {
        let mut object = self.state.borrow_mut();
        let Some(PhpValue::Object { properties, .. }) =
            object.as_mut().and_then(|s| s.tax_query.as_mut())
        else {
            return;
        };
        let Some((_, PhpValue::Array(queries))) = properties
            .iter_mut()
            .find(|(k, _)| *k == PhpKey::Str(b"queries".to_vec()))
        else {
            return;
        };
        if let Some((_, PhpValue::Array(first))) =
            queries.iter_mut().find(|(k, _)| *k == PhpKey::Int(0))
        {
            match first.iter_mut().find(|(k, _)| *k == php_key(name)) {
                Some(slot) => slot.1 = value,
                None => first.push((php_key(name), value)),
            }
        }
    }
}

/// The owner a replay's hooks receive for its `WP_Query`.
pub fn owner() -> HookValue {
    HookValue::Str("WP_Query".into())
}

/// The hooks the options API fires, which `compat_action_record()` leaves out on `all`.
fn options_hook(hook: &str) -> bool {
    hook.starts_with("pre_option")
        || hook.starts_with("default_option_")
        || hook.starts_with("option_")
        || matches!(
            hook,
            "pre_wp_load_alloptions"
                | "wp_autoload_values_to_autoload"
                | "pre_cache_alloptions"
                | "alloptions"
                | "query"
        )
}

/// The text of a hook argument.
fn text(value: &HookValue) -> Vec<u8> {
    speedyspec_php_serialize::semantics::to_php_string(&php(value))
}

/// A helper's Rust twin: the hook arguments in, the filtered value (or the failure) out.
type Twin = dyn Fn(&[HookValue]) -> Result<HookValue, HookError>;

/// `add_action()` / `add_filter()` of one of setup.php's helpers, as its Rust twin: `compat_action_record` (on `all`,
/// each hook's name), the `compat_action_tax_*` and `compat_action_set_paged` changes to the query, the
/// `compat_filter_*` filters, and `compat_throw` (a `RuntimeException`, as the hook failure
/// `compat_throw on <hook>`). Answers false for a helper it has no twin of.
pub fn add_helper(
    hooks: &WpHookApi,
    object: &Rc<TestObject>,
    hook: &str,
    helper: &str,
    priority: i64,
    accepted_args: i64,
) -> bool {
    let object = object.clone();
    let name = hook.to_owned();
    let run: Box<Twin> = match helper {
        "compat_action_record" if hook == "all" => Box::new(move |args| {
            let fired = String::from_utf8(text(&args[0])).unwrap();
            if !options_hook(&fired) {
                object.seen.borrow_mut().push(SeenHook::named(&fired));
            }
            Ok(args[0].clone())
        }),
        "compat_action_record" => Box::new(move |args| {
            object.record(&name);
            Ok(args.first().cloned().unwrap_or(HookValue::Null))
        }),
        "compat_action_tax_include_children" | "compat_action_tax_not_in" => {
            let (key, value) = if helper == "compat_action_tax_not_in" {
                ("operator", PhpValue::Str(b"NOT IN".to_vec()))
            } else {
                ("include_children", PhpValue::Bool(false))
            };
            Box::new(move |_| {
                object.record(&name);
                object.change_first_clause(key, value.clone());
                Ok(HookValue::Null)
            })
        }
        "compat_action_set_paged" => Box::new(move |_| {
            object.record(&name);
            if let Some(state) = object.state.borrow_mut().as_mut()
                && let Some(PhpValue::Array(vars)) = state.query_vars.as_mut()
            {
                speedyspec_php_serialize::semantics::set(vars, "paged", PhpValue::Int(3));
            }
            Ok(HookValue::Null)
        }),
        "compat_filter_parse_str" => Box::new(move |args| {
            let mut array = php(&args[0]);
            object.note("wp_parse_str", vec![("array", array.clone())]);
            if let PhpValue::Array(items) = &mut array {
                speedyspec_php_serialize::semantics::set(items, "compat_parsed", s("1"));
            }
            Ok(to_hook_value(&array))
        }),
        "compat_filter_sanitize_key" => Box::new(move |args| {
            let sanitized = php(&args[0]);
            object.note(
                "sanitize_key",
                vec![
                    ("sanitized", sanitized.clone()),
                    ("key", plain(&php(&args[1]))),
                ],
            );
            let mut prefixed = b"x_".to_vec();
            prefixed.extend(text(&args[0]));
            Ok(to_hook_value(&PhpValue::Str(prefixed)))
        }),
        "compat_filter_checkdate" => Box::new(move |args| {
            object.note(
                "wp_checkdate",
                vec![("checkdate", php(&args[0])), ("date", php(&args[1]))],
            );
            Ok(HookValue::Bool(true))
        }),
        "compat_filter_sanitize_title" => Box::new(move |args| {
            object.note(
                "sanitize_title",
                vec![("title", php(&args[0])), ("context", php(&args[2]))],
            );
            let mut prefixed = b"t-".to_vec();
            prefixed.extend(text(&args[0]));
            Ok(to_hook_value(&PhpValue::Str(prefixed)))
        }),
        "compat_filter_stopwords" => Box::new(move |args| {
            let stopwords = php(&args[0]);
            object.note(
                "wp_search_stopwords",
                vec![("stopwords", stopwords.clone())],
            );
            // array_values( array_diff( $stopwords, array( 'the' ) ) ), then 'foo'.
            let mut kept: Vec<PhpValue> = super::list_values(&stopwords)
                .into_iter()
                .filter(|w| speedyspec_php_serialize::semantics::to_php_string(w) != b"the")
                .collect();
            kept.push(s("foo"));
            Ok(to_hook_value(&super::list(kept)))
        }),
        "compat_filter_stopwords_scalar" => Box::new(move |args| {
            object.note("wp_search_stopwords", vec![("stopwords", php(&args[0]))]);
            Ok(HookValue::Str("the".into()))
        }),
        "compat_filter_search_columns" => Box::new(move |args| {
            object.note_with_state(
                "post_search_columns",
                vec![("search_columns", php(&args[0])), ("search", php(&args[1]))],
            );
            Ok(to_hook_value(&super::list(vec![
                s("post_title"),
                s("post_bogus"),
            ])))
        }),
        "compat_filter_exclusion_prefix" => Box::new(move |args| {
            let prefix = php(&args[0]);
            object.note(
                "wp_query_search_exclusion_prefix",
                vec![("prefix", prefix.clone())],
            );
            Ok(to_hook_value(
                &object.global("compat_exclusion_prefix").unwrap_or(prefix),
            ))
        }),
        "compat_filter_gettext_stopwords" => Box::new(move |args| {
            let context = php(&args[2]);
            let locale = object.global("compat_locale");
            if context == s("Comma-separated list of search stopwords in your language")
                && locale
                    .as_ref()
                    .is_some_and(|l| !speedyspec_php_serialize::semantics::is_empty(l))
            {
                return Ok(to_hook_value(&s(",, f\u{fc}r ,\tdie,DER,\u{130}")));
            }
            Ok(args[0].clone())
        }),
        "compat_throw" => {
            Box::new(move |_| Err(HookError::message(format!("compat_throw on {name}"))))
        }
        _ => return false,
    };
    let callback = Callback::rust(helper, move |args: &[HookValue]| run(args));
    hooks
        .add_filter(
            &HookName::from(hook),
            callback,
            &HookValue::Int(priority),
            accepted_args,
        )
        .unwrap()
}

/// `add_action( $hook, 'compat_action_record', … )`.
pub fn add_recorder(hooks: &WpHookApi, object: &Rc<TestObject>, hook: &str, priority: i64) -> bool {
    add_helper(hooks, object, hook, "compat_action_record", priority, 1)
}

/// `remove_action()` / `remove_filter()` of a helper.
pub fn remove_helper(hooks: &WpHookApi, hook: &str, helper: &str, priority: i64) -> bool {
    hooks
        .remove_filter(
            &HookName::from(hook),
            speedyspec_wp_hooks_contracts::CallbackId(Some(helper.to_owned())),
            &HookValue::Int(priority),
        )
        .unwrap()
}

/// A decoded hook value.
pub fn php(value: &HookValue) -> PhpValue {
    from_hook_value(value).unwrap_or(PhpValue::Null)
}

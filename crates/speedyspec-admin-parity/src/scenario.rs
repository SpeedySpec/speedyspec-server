//! A parity scenario: one request to a shell route, as a signed-out visitor or a signed-in user, and what stock
//! WordPress's `wp-admin/v1` answered to it (recorded) or what the design says it answers (for routes WordPress does
//! not have). Replaying sends the same request to `ss-admin-api/v1` and compares.
//!
//! Patterns: Value Object ([`Scenario`], [`Recorded`]); Specification ([`compare`] with the scenario's ignored JSON
//! pointers decides whether two answers match).

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// The namespace stock WordPress serves the detached admin's API under.
pub const REFERENCE_NAMESPACE: &str = "wp-admin/v1";
/// The namespace SpeedySpec's admin API serves.
pub const ADMIN_NAMESPACE: &str = "ss-admin-api/v1";

/// One request and its expected answer.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Scenario {
    pub name: String,
    /// Replayed only when true. A scenario whose route needs an area SpeedySpec has not bound yet is recorded with
    /// `false`, and says why in `note`.
    #[serde(default = "enabled_default")]
    pub enabled: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    /// Where `expect` comes from.
    #[serde(default)]
    pub origin: Origin,
    /// Where `route` is mounted.
    #[serde(default)]
    pub mount: Mount,
    /// Relative to the namespace, as the inventory names it: `/screen-preferences/(?P<screen>[^/]+)`.
    pub route: String,
    pub method: String,
    /// The route's named groups, filled in.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub path_params: BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub query: Vec<(String, String)>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub headers: Vec<(String, String)>,
    /// A JSON body, or (with `form`) an object of form fields. A string `"{nonce:<action>}"` is replaced with a nonce
    /// for `<action>` of the signed-in user when recording. `<action>` holds only letters, digits, `_` and `-`; an
    /// action with `.` or `/` (the file editor's `edit-plugin_<file>`) writes them `-DOT-` and `-SLASH-`, which the
    /// recorder (`fixtures/mu-plugins/parity-recorder.php`) turns back: `{nonce:edit-theme_x_style-DOT-css}`. Any
    /// other nonce source must map them the same way.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub body: Option<Value>,
    /// Send `body` form-encoded instead of as JSON.
    #[serde(default, skip_serializing_if = "is_false")]
    pub form: bool,
    /// Files uploaded with the request: the body is then sent `multipart/form-data`, `body`'s fields as its other
    /// parts (as `form` sends them).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub files: Vec<UploadFile>,
    /// `None` signed out; else the user signed in: `administrator` (the site's administrator) or the login of another
    /// seeded user, named for its role (`editor`, `subscriber`).
    pub user: Option<String>,
    /// Options set before the request, so the request starts from a known state (`null` deletes the option). The
    /// recorder applies them before it starts watching.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub setup: Vec<(String, Value)>,
    /// Fixture plugins loaded for the request (`fixtures/plugins/<name>/<name>.php`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub plugins: Vec<String>,
    /// What else is recorded besides status and body.
    #[serde(default, skip_serializing_if = "Watch::is_empty")]
    pub watch: Watch,
    /// JSON pointers compared as present but never by value: nonces, versions, avatar hashes, `ETag`s. A segment `*`
    /// matches any key or index. Pointers are into the answer: `/status`, `/body/...`, `/headers/<Name>`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub ignore: Vec<String>,
    /// Keys the answer may carry beyond the expectation: in every object of the actual body, these keys are dropped
    /// when the expected object lacks them (a route that adds fields to a reference answer). Nothing else is relaxed:
    /// a key the expectation has is compared, and one missing from the answer still fails.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub extra_fields: Vec<String>,
    /// Parts of string values that change between runs (a timestamp inside a value), replaced in both answers before
    /// they are compared.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub mask: Vec<Mask>,
    /// The request stock WordPress is sent instead, when its counterpart is not a `wp-admin/v1` route (a classic
    /// screen: `admin.php?page=acme`, `options.php`, `admin-post.php`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reference: Option<Reference>,
    /// How both answers are reduced before they are compared.
    #[serde(default, skip_serializing_if = "Projection::is_none")]
    pub project: Projection,
    pub expect: Recorded,
}

/// One file part of a `multipart/form-data` request.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct UploadFile {
    /// The form field: `async-upload`.
    pub field: String,
    /// The file's name, as the browser sends it.
    pub name: String,
    /// Its media type: `image/png`.
    #[serde(rename = "type")]
    pub media_type: String,
    /// Its bytes, base64-encoded (standard alphabet, padded).
    pub base64: String,
}

impl UploadFile {
    /// The file's bytes.
    pub fn bytes(&self) -> Result<Vec<u8>, String> {
        decode_base64(&self.base64).ok_or_else(|| format!("{}: not base64", self.name))
    }
}

/// `text` decoded from base64 (the standard alphabet; padding and whitespace ignored), `None` when it is not.
fn decode_base64(text: &str) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    let mut buffer = 0u32;
    let mut bits = 0;
    for c in text
        .bytes()
        .filter(|c| !c.is_ascii_whitespace() && *c != b'=')
    {
        let value = match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            _ => return None,
        };
        buffer = (buffer << 6) | u32::from(value);
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((buffer >> bits) as u8);
            buffer &= (1 << bits) - 1;
        }
    }
    Some(out)
}

fn enabled_default() -> bool {
    true
}

fn is_false(value: &bool) -> bool {
    !*value
}

/// Where a scenario's expectation comes from.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Origin {
    /// Recorded against stock WordPress.
    #[default]
    Wordpress,
    /// Written from the design: the route has no stock-WordPress counterpart (the gate).
    Design,
}

/// Where a route is served.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Mount {
    /// Under the REST prefix: `/wp-json/<namespace><route>`.
    #[default]
    Rest,
    /// At the app's root: `/<namespace><route>` (the gate).
    Root,
}

/// The classic request stock WordPress is sent in place of the route.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Reference {
    /// From the site root: `/wp-admin/admin.php`.
    pub path: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub method: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub query: Vec<(String, String)>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub body: Option<Value>,
}

/// How an answer is reduced before comparing.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Projection {
    /// The whole answer.
    #[default]
    None,
    /// A rendered plugin screen: `{body, scripts, styles}`, the page callback's HTML and the enqueued handles, nonces
    /// in the HTML masked.
    Screen,
    /// A redirect: `{redirect}`, the target relative to the admin.
    Redirect,
}

impl Projection {
    fn is_none(&self) -> bool {
        *self == Projection::None
    }
}

/// A regular expression and its replacement (`$1` names a group), applied to every string in an answer.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Mask {
    pub pattern: String,
    pub replace: String,
}

/// `value` with `masks` applied to every string in it.
pub fn apply_masks(value: &mut Value, masks: &[Mask]) -> Result<(), String> {
    let compiled = masks
        .iter()
        .map(|m| {
            Regex::new(&m.pattern)
                .map(|re| (re, m.replace.as_str()))
                .map_err(|e| format!("mask {}: {e}", m.pattern))
        })
        .collect::<Result<Vec<_>, _>>()?;
    fn walk(value: &mut Value, masks: &[(Regex, &str)]) {
        match value {
            Value::String(text) => {
                for (re, replace) in masks {
                    *text = re.replace_all(text, *replace).into_owned();
                }
            }
            Value::Array(items) => items.iter_mut().for_each(|v| walk(v, masks)),
            Value::Object(fields) => fields.values_mut().for_each(|v| walk(v, masks)),
            _ => {}
        }
    }
    if !compiled.is_empty() {
        walk(value, &compiled);
    }
    Ok(())
}

/// The hooks, options, headers and table rows a scenario records besides status and body.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Watch {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub hooks: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub options: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub headers: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub rows: Vec<RowWatch>,
}

impl Watch {
    fn is_empty(&self) -> bool {
        self.hooks.is_empty()
            && self.options.is_empty()
            && self.headers.is_empty()
            && self.rows.is_empty()
    }
}

/// The columns whose values are masked when a [`RowWatch`] names none: every write sets them to the time it ran.
pub const DEFAULT_ROW_MASK: &[&str] = &["post_modified", "post_modified_gmt", "comment_date_gmt"];

/// What a masked column's value records as.
pub const MASKED: &str = "(masked)";

/// One table whose rows are recorded: the rows matching `where` (all of them without one), told apart by `key`.
/// `{"table": "posts", "key": "ID", "where": "post_type = 'post'"}`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RowWatch {
    /// Without the prefix: `posts`, `postmeta`, `comments`.
    pub table: String,
    /// The column that identifies a row: `ID`, `meta_id`, `comment_ID`.
    pub key: String,
    /// An SQL condition on the table's rows.
    #[serde(default, rename = "where", skip_serializing_if = "Option::is_none")]
    pub filter: Option<String>,
    /// The columns whose values are masked; [`DEFAULT_ROW_MASK`] when absent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mask: Option<Vec<String>>,
    /// The only columns whose changes are recorded (an inserted or deleted row is still recorded as one); every
    /// column when absent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub columns: Option<Vec<String>>,
}

impl RowWatch {
    /// Whether `column`'s value is masked.
    pub fn masks(&self, column: &str) -> bool {
        match &self.mask {
            Some(own) => own.iter().any(|c| c == column),
            None => DEFAULT_ROW_MASK.contains(&column),
        }
    }

    /// Whether `column`'s changes are recorded.
    pub fn records(&self, column: &str) -> bool {
        self.columns
            .as_ref()
            .is_none_or(|own| own.iter().any(|c| c == column))
    }
}

/// One answer: what the comparison sees.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Recorded {
    pub status: u16,
    /// The JSON body, or the body as a string when it is not JSON.
    pub body: Value,
    /// The watched headers the answer sent, in the order watched.
    #[serde(default)]
    pub headers: Vec<(String, String)>,
    /// The watched hooks that fired, in the order they first fired.
    #[serde(default)]
    pub hooks: Vec<String>,
    /// The watched options' changes, `option <name> = <JSON>` or `option <name> deleted`, as they happened; then the
    /// watched rows' changes, sorted: `row <table> <key>=<id> inserted` (and a line for each of its columns),
    /// `row <table> <key>=<id> deleted`, or `row <table> <key>=<id> <column> = <JSON>`.
    #[serde(default)]
    pub db_changes: Vec<String>,
}

/// One difference between the expected and the actual answer.
#[derive(Clone, Debug, PartialEq)]
pub struct Mismatch {
    /// A JSON pointer into the answer.
    pub pointer: String,
    pub expected: Option<Value>,
    pub actual: Option<Value>,
}

impl std::fmt::Display for Mismatch {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let show = |v: &Option<Value>| v.as_ref().map_or("(missing)".to_owned(), Value::to_string);
        write!(
            f,
            "{}: expected {}, got {}",
            self.pointer,
            show(&self.expected),
            show(&self.actual)
        )
    }
}

impl Recorded {
    /// The answer as one JSON document, so pointers address any part of it.
    pub fn to_document(&self) -> Value {
        let headers: serde_json::Map<String, Value> = self
            .headers
            .iter()
            .map(|(k, v)| (k.clone(), Value::from(v.as_str())))
            .collect();
        serde_json::json!({
            "status": self.status,
            "body": self.body,
            "headers": headers,
            "hooks": self.hooks,
            "db_changes": self.db_changes,
        })
    }
}

/// What an ignored value is stored as.
pub const IGNORED: &str = "(ignored)";

/// `recorded` as a scenario stores it: `masks` applied to every string, and each value at an `ignore` pointer replaced
/// with [`IGNORED`]. A recording keeps no generated secret, token or run-dependent value, and still compares the same:
/// masks are applied to both answers again, and an ignored value is compared for presence only.
pub fn scrubbed(
    recorded: &Recorded,
    ignore: &[String],
    masks: &[Mask],
) -> Result<Recorded, String> {
    let mut document = recorded.to_document();
    apply_masks(&mut document, masks)?;
    let ignore: Vec<Vec<&str>> = ignore.iter().map(|p| split_pointer(p)).collect();
    fn walk(value: &mut Value, path: &mut Vec<String>, ignore: &[Vec<&str>]) {
        if !path.is_empty() && ignored(path, ignore) {
            *value = Value::from(IGNORED);
            return;
        }
        match value {
            Value::Object(fields) => {
                for (key, item) in fields.iter_mut() {
                    path.push(key.clone());
                    walk(item, path, ignore);
                    path.pop();
                }
            }
            Value::Array(items) => {
                for (i, item) in items.iter_mut().enumerate() {
                    path.push(i.to_string());
                    walk(item, path, ignore);
                    path.pop();
                }
            }
            _ => {}
        }
    }
    walk(&mut document, &mut Vec::new(), &ignore);
    let strings = |key: &str| -> Vec<String> {
        document[key]
            .as_array()
            .map(|items| {
                items
                    .iter()
                    .filter_map(|v| v.as_str().map(str::to_owned))
                    .collect()
            })
            .unwrap_or_default()
    };
    Ok(Recorded {
        status: recorded.status,
        body: document["body"].clone(),
        headers: recorded
            .headers
            .iter()
            .map(|(name, _)| {
                let value = document["headers"][name.as_str()]
                    .as_str()
                    .unwrap_or_default();
                (name.clone(), value.to_owned())
            })
            .collect(),
        hooks: strings("hooks"),
        db_changes: strings("db_changes"),
    })
}

/// Every difference between `expected` and `actual`, skipping the values at `ignore`.
pub fn compare(expected: &Recorded, actual: &Recorded, ignore: &[String]) -> Vec<Mismatch> {
    compare_documents(expected.to_document(), actual.to_document(), ignore)
}

/// [`compare`] after `masks` are applied to both answers, and `extra_fields` are dropped from the actual body where
/// the expected body lacks them.
pub fn compare_masked(
    expected: &Recorded,
    actual: &Recorded,
    ignore: &[String],
    masks: &[Mask],
    extra_fields: &[String],
) -> Result<Vec<Mismatch>, String> {
    let mut expected = expected.to_document();
    let mut actual = actual.to_document();
    apply_masks(&mut expected, masks)?;
    apply_masks(&mut actual, masks)?;
    if let (Some(e), Some(a)) = (expected.get("body"), actual.get_mut("body")) {
        drop_extra_fields(e, a, extra_fields);
    }
    Ok(compare_documents(expected, actual, ignore))
}

/// Removes from `actual` the `extra` keys of every object whose counterpart in `expected` lacks them.
fn drop_extra_fields(expected: &Value, actual: &mut Value, extra: &[String]) {
    if extra.is_empty() {
        return;
    }
    match (expected, actual) {
        (Value::Object(e), Value::Object(a)) => {
            a.retain(|key, _| e.contains_key(key) || !extra.contains(key));
            for (key, value) in a.iter_mut() {
                if let Some(counterpart) = e.get(key) {
                    drop_extra_fields(counterpart, value, extra);
                }
            }
        }
        (Value::Array(e), Value::Array(a)) => {
            for (counterpart, value) in e.iter().zip(a.iter_mut()) {
                drop_extra_fields(counterpart, value, extra);
            }
        }
        _ => {}
    }
}

fn compare_documents(expected: Value, actual: Value, ignore: &[String]) -> Vec<Mismatch> {
    let ignore: Vec<Vec<&str>> = ignore.iter().map(|p| split_pointer(p)).collect();
    let mut out = Vec::new();
    diff(
        &mut Vec::new(),
        Some(&expected),
        Some(&actual),
        &ignore,
        &mut out,
    );
    out
}

fn split_pointer(pointer: &str) -> Vec<&str> {
    pointer.split('/').skip(1).collect()
}

fn escape(segment: &str) -> String {
    segment.replace('~', "~0").replace('/', "~1")
}

fn ignored(path: &[String], ignore: &[Vec<&str>]) -> bool {
    ignore.iter().any(|p| {
        p.len() == path.len()
            && p.iter().zip(path).all(|(want, got)| {
                *want == "*" || want.replace("~1", "/").replace("~0", "~") == *got
            })
    })
}

fn diff(
    path: &mut Vec<String>,
    expected: Option<&Value>,
    actual: Option<&Value>,
    ignore: &[Vec<&str>],
    out: &mut Vec<Mismatch>,
) {
    let pointer = || {
        path.iter()
            .map(|s| format!("/{}", escape(s)))
            .collect::<String>()
    };
    if ignored(path, ignore) {
        if expected.is_some() != actual.is_some() {
            out.push(Mismatch {
                pointer: pointer(),
                expected: expected.cloned(),
                actual: actual.cloned(),
            });
        }
        return;
    }
    match (expected, actual) {
        (Some(Value::Object(e)), Some(Value::Object(a))) => {
            let keys: std::collections::BTreeSet<&String> = e.keys().chain(a.keys()).collect();
            for key in keys {
                path.push(key.clone());
                diff(path, e.get(key), a.get(key), ignore, out);
                path.pop();
            }
        }
        (Some(Value::Array(e)), Some(Value::Array(a))) => {
            for i in 0..e.len().max(a.len()) {
                path.push(i.to_string());
                diff(path, e.get(i), a.get(i), ignore, out);
                path.pop();
            }
        }
        (e, a) if e == a => {}
        (e, a) => out.push(Mismatch {
            pointer: pointer(),
            expected: e.cloned(),
            actual: a.cloned(),
        }),
    }
}

/// `route` with its named groups replaced by `params`: `/x/(?P<id>[\d]+)` with `id = 3` is `/x/3`.
pub fn fill_route(route: &str, params: &BTreeMap<String, String>) -> Result<String, String> {
    static GROUP: OnceLock<Regex> = OnceLock::new();
    let group = GROUP.get_or_init(|| {
        Regex::new(r"\(\?P<(\w+)>(?:[^()\\]|\\.|\[[^\]]*\])*\)").expect("a valid pattern")
    });
    let mut missing = None;
    let filled = group.replace_all(route, |c: &regex::Captures| {
        params.get(&c[1]).cloned().unwrap_or_else(|| {
            missing = Some(c[1].to_owned());
            String::new()
        })
    });
    match missing {
        Some(name) => Err(format!("{route}: no path parameter {name}")),
        None => Ok(filled.into_owned()),
    }
}

/// A scenario file and what it holds.
pub struct ScenarioFile {
    pub path: PathBuf,
    pub scenario: Scenario,
}

/// Every `*.json` scenario in `dir`, by file name.
pub fn load_dir(dir: &Path) -> Result<Vec<ScenarioFile>, String> {
    let mut paths: Vec<PathBuf> = std::fs::read_dir(dir)
        .map_err(|e| format!("{}: {e}", dir.display()))?
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.extension().is_some_and(|x| x == "json"))
        .collect();
    paths.sort();
    paths
        .into_iter()
        .map(|path| {
            let text =
                std::fs::read_to_string(&path).map_err(|e| format!("{}: {e}", path.display()))?;
            let scenario =
                serde_json::from_str(&text).map_err(|e| format!("{}: {e}", path.display()))?;
            Ok(ScenarioFile { path, scenario })
        })
        .collect()
}

/// Writes `scenario` to `path`, pretty-printed.
pub fn save(path: &Path, scenario: &Scenario) -> Result<(), String> {
    let text = serde_json::to_string_pretty(scenario).map_err(|e| e.to_string())? + "\n";
    std::fs::write(path, text).map_err(|e| format!("{}: {e}", path.display()))
}

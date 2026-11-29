//! What the taxonomy rule tests share: PHP values from the scenario and recording JSON, the recording itself, and
//! the port fakes.
#![allow(dead_code)]

use std::cell::RefCell;
use std::collections::HashMap;

use base64::Engine;
use serde_json::Value as Json;
use speedyspec_php_serialize::semantics::{is_integer_key, to_php_string};
use speedyspec_php_serialize::{PhpKey, PhpValue};
use speedyspec_wp_taxonomy_contracts::{Formatting, TaxonomyError, Translator};

/// A string value.
pub fn s(text: &str) -> PhpValue {
    PhpValue::Str(text.as_bytes().to_vec())
}

/// A key as PHP stores it.
pub fn key(text: &[u8]) -> PhpKey {
    if is_integer_key(text)
        && let Some(i) = std::str::from_utf8(text).ok().and_then(|t| t.parse().ok())
    {
        return PhpKey::Int(i);
    }
    PhpKey::Str(text.to_vec())
}

/// An array from `(key, value)` pairs.
pub fn arr(pairs: Vec<(&str, PhpValue)>) -> PhpValue {
    PhpValue::Array(
        pairs
            .into_iter()
            .map(|(k, v)| (key(k.as_bytes()), v))
            .collect(),
    )
}

/// A list.
pub fn list(values: Vec<PhpValue>) -> PhpValue {
    PhpValue::Array(
        values
            .into_iter()
            .enumerate()
            .map(|(i, v)| (PhpKey::Int(i as i64), v))
            .collect(),
    )
}

/// Pairs from `(key, value)` pairs.
pub fn pairs(items: Vec<(&str, PhpValue)>) -> Vec<(PhpKey, PhpValue)> {
    items
        .into_iter()
        .map(|(k, v)| (key(k.as_bytes()), v))
        .collect()
}

fn bytes(b64: &Json) -> Vec<u8> {
    base64::engine::general_purpose::STANDARD
        .decode(b64.as_str().expect("base64 text"))
        .expect("base64")
}

fn number(n: &serde_json::Number) -> PhpValue {
    match n.as_i64() {
        Some(i) => PhpValue::Int(i),
        None => PhpValue::Float(n.as_f64().expect("a number")),
    }
}

/// A scenario argument as the driver decodes it (`SpeedySpecCompat::arg()`).
pub fn from_arg(json: &Json) -> PhpValue {
    match json {
        Json::Null => PhpValue::Null,
        Json::Bool(b) => PhpValue::Bool(*b),
        Json::Number(n) => number(n),
        Json::String(t) => s(t),
        Json::Array(items) => list(items.iter().map(from_arg).collect()),
        Json::Object(map) => {
            if map.len() == 1 {
                if let Some(b) = map.get("bytes") {
                    return PhpValue::Str(bytes(b));
                }
                if let Some(Json::Array(entries)) = map.get("array") {
                    return PhpValue::Array(
                        entries
                            .iter()
                            .map(|pair| {
                                let k = match &pair[0] {
                                    Json::Object(o) if o.contains_key("bytes") => {
                                        key(&bytes(&o["bytes"]))
                                    }
                                    Json::Number(n) => PhpKey::Int(n.as_i64().expect("an int key")),
                                    other => key(other.as_str().expect("a key").as_bytes()),
                                };
                                (k, from_arg(&pair[1]))
                            })
                            .collect(),
                    );
                }
            }
            PhpValue::Array(
                map.iter()
                    .map(|(k, v)| (key(k.as_bytes()), from_arg(v)))
                    .collect(),
            )
        }
    }
}

/// A recorded value as the driver reports it (`SpeedySpecCompat::normalise()`).
pub fn from_recorded(json: &Json) -> PhpValue {
    match json {
        Json::Null => PhpValue::Null,
        Json::Bool(b) => PhpValue::Bool(*b),
        Json::Number(n) => number(n),
        Json::String(t) => s(t),
        Json::Object(map) if map.len() == 1 && map.contains_key("bytes") => {
            PhpValue::Str(bytes(&map["bytes"]))
        }
        Json::Object(map) if map.len() == 1 && map.contains_key("float") => match &map["float"] {
            Json::Number(n) => PhpValue::Float(n.as_f64().expect("a float")),
            other => PhpValue::Float(other.as_str().expect("a float").parse().expect("a float")),
        },
        Json::Object(map) if map.len() == 1 && map.contains_key("array") => PhpValue::Array(
            map["array"]
                .as_array()
                .expect("pairs")
                .iter()
                .map(|pair| {
                    let k = match &pair[0] {
                        Json::Number(n) => PhpKey::Int(n.as_i64().expect("an int key")),
                        Json::Object(o) => PhpKey::Str(bytes(&o["bytes"])),
                        other => PhpKey::Str(other.as_str().expect("a key").as_bytes().to_vec()),
                    };
                    (k, from_recorded(&pair[1]))
                })
                .collect(),
        ),
        // A step that threw: `{"threw": class, "message": ..}`, and the driver's other plain reports.
        Json::Object(map) => PhpValue::Array(
            map.iter()
                .map(|(k, v)| (key(k.as_bytes()), from_recorded(v)))
                .collect(),
        ),
        Json::Array(items) => list(items.iter().map(from_recorded).collect()),
    }
}

/// A value as setup.php's `speedyspec_compat_plain()` reports it: an object as its class and properties.
pub fn plain(value: &PhpValue) -> PhpValue {
    match value {
        PhpValue::Array(items) => {
            PhpValue::Array(items.iter().map(|(k, v)| (k.clone(), plain(v))).collect())
        }
        PhpValue::Object { class, properties } => arr(vec![
            ("class", s(class)),
            ("props", plain(&PhpValue::Array(properties.clone()))),
        ]),
        other => other.clone(),
    }
}

/// An entry of an array value.
pub fn at<'a>(value: &'a PhpValue, name: &str) -> &'a PhpValue {
    match value {
        PhpValue::Array(items) => items
            .iter()
            .find(|(k, _)| match k {
                PhpKey::Str(s) => s == name.as_bytes(),
                PhpKey::Int(i) => i.to_string() == name,
            })
            .map(|(_, v)| v)
            .unwrap_or(&PhpValue::Null),
        _ => &PhpValue::Null,
    }
}

const DIR: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../compat/taxonomy-registry/"
);

/// One recorded step: the call, its arguments, and what WordPress answered.
pub struct Step {
    pub scenario: String,
    pub index: usize,
    pub call: String,
    pub args: Vec<Json>,
    pub returned: Json,
}

/// Every single-site step of `compat/taxonomy-registry`, with its answer, in order.
pub fn steps() -> Vec<Step> {
    let scenarios: Json = serde_json::from_str(
        &std::fs::read_to_string(format!("{DIR}scenarios.json")).expect("scenarios.json"),
    )
    .expect("scenarios JSON");
    let recorded: Json = serde_json::from_str(
        &std::fs::read_to_string(format!("{DIR}wordpress-7.2-RC2.json")).expect("the recording"),
    )
    .expect("recording JSON");
    let mut out = Vec::new();
    for scenario in scenarios["scenarios"].as_array().expect("scenarios") {
        // The multisite scenarios are recorded in the multisite file only.
        if scenario["multisite"].as_bool().unwrap_or(false) {
            continue;
        }
        let name = scenario["name"].as_str().expect("a name").to_string();
        let results = recorded["results"][&name]
            .as_array()
            .expect("results")
            .clone();
        for (index, step) in scenario["steps"]
            .as_array()
            .expect("steps")
            .iter()
            .enumerate()
        {
            out.push(Step {
                scenario: name.clone(),
                index,
                call: step["call"].as_str().expect("a call").to_string(),
                args: step["args"].as_array().cloned().unwrap_or_default(),
                returned: results[index]["returned"].clone(),
            });
        }
    }
    out
}

/// `__()`/`_x()` as l10n.php without translations: the text, with every call recorded.
#[derive(Default)]
pub struct Untranslated {
    pub calls: RefCell<Vec<(String, Option<String>)>>,
}

impl Translator for Untranslated {
    fn translate(&self, text: &str, context: Option<&str>) -> String {
        self.calls
            .borrow_mut()
            .push((text.to_string(), context.map(str::to_string)));
        text.to_string()
    }
}

/// The formatting port: `sanitize_title_with_dashes()` answered from a table (built from the recording, so it is
/// WordPress's own answer), falling back to lower case with dashes for ASCII; `parse_args()` as `wp_parse_args()`
/// for arrays, objects and the simple query strings the scenarios use.
#[derive(Default)]
pub struct TableFormatting {
    pub titles: HashMap<Vec<u8>, Vec<u8>>,
    pub calls: RefCell<Vec<Vec<u8>>>,
}

impl Formatting for TableFormatting {
    fn parse_args(&self, value: &PhpValue) -> Result<Vec<(PhpKey, PhpValue)>, TaxonomyError> {
        Ok(match value {
            PhpValue::Array(items) => items.clone(),
            PhpValue::Object { properties, .. } => properties.clone(),
            other => {
                let text = to_php_string(other);
                let mut out: Vec<(PhpKey, PhpValue)> = Vec::new();
                for pair in text.split(|b| *b == b'&').filter(|p| !p.is_empty()) {
                    let (k, v) = match pair.iter().position(|b| *b == b'=') {
                        Some(i) => (&pair[..i], &pair[i + 1..]),
                        None => (pair, &b""[..]),
                    };
                    let k = key(k);
                    out.retain(|(existing, _)| *existing != k);
                    out.push((k, PhpValue::Str(v.to_vec())));
                }
                out
            }
        })
    }

    fn sanitize_title_with_dashes(&self, title: &[u8]) -> Vec<u8> {
        self.calls.borrow_mut().push(title.to_vec());
        if let Some(found) = self.titles.get(title) {
            return found.clone();
        }
        let mut out = Vec::new();
        for b in title.to_ascii_lowercase() {
            match b {
                b'a'..=b'z' | b'0'..=b'9' | b'_' | b'-' => out.push(b),
                b' ' => out.push(b'-'),
                _ => {}
            }
        }
        out
    }

    fn sanitize_title(&self, title: &[u8]) -> Result<Vec<u8>, TaxonomyError> {
        Ok(self.sanitize_title_with_dashes(title))
    }
}

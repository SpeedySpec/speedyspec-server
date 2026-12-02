//! What the users rule tests share: PHP values from the scenario and recording JSON, the recording itself, and the
//! port fakes.
#![allow(dead_code)]

use std::cell::RefCell;
use std::collections::HashMap;

use base64::Engine;
use serde_json::Value as Json;
use speedyspec_php_serialize::semantics::is_integer_key;
use speedyspec_php_serialize::{PhpKey, PhpValue, from_hook_value, to_hook_value};
use speedyspec_wp_hooks_contracts::HookValue;
use speedyspec_wp_options_contracts::{Options, OptionsError};
use speedyspec_wp_users_contracts::{Sites, UserError};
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
    "/../../compat/users-capabilities/"
);

/// One recorded step: the call, its arguments, and what WordPress answered.
pub struct Step {
    pub scenario: String,
    pub multisite: bool,
    pub index: usize,
    pub call: String,
    pub args: Vec<Json>,
    pub returned: Json,
}

/// Every step of `compat/users-capabilities`, single site then multisite, with its answer, in order.
pub fn steps() -> Vec<Step> {
    let scenarios: Json = serde_json::from_str(
        &std::fs::read_to_string(format!("{DIR}scenarios.json")).expect("scenarios.json"),
    )
    .expect("scenarios JSON");
    let mut out = Vec::new();
    for (file, multisite) in [
        ("wordpress-7.2-RC2.json", false),
        ("wordpress-7.2-RC2-multisite.json", true),
    ] {
        let recorded: Json = serde_json::from_str(
            &std::fs::read_to_string(format!("{DIR}{file}")).expect("the recording"),
        )
        .expect("recording JSON");
        for scenario in scenarios["scenarios"].as_array().expect("scenarios") {
            if scenario["multisite"].as_bool().unwrap_or(false) != multisite {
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
                    multisite,
                    index,
                    call: step["call"].as_str().expect("a call").to_string(),
                    args: step["args"].as_array().cloned().unwrap_or_default(),
                    returned: results[index]["returned"].clone(),
                });
            }
        }
    }
    out
}

/// The options API as a map: `get_option()` answers the stored value or the default, and every write is recorded.
#[derive(Default)]
pub struct MapOptions {
    pub values: RefCell<HashMap<String, PhpValue>>,
    pub writes: RefCell<Vec<(String, PhpValue, HookValue)>>,
}

impl Options for MapOptions {
    fn get_option(
        &self,
        name: &str,
        default: Option<HookValue>,
    ) -> Result<HookValue, OptionsError> {
        Ok(match self.values.borrow().get(name) {
            Some(value) => to_hook_value(value),
            None => default.unwrap_or(HookValue::Bool(false)),
        })
    }

    fn add_option(
        &self,
        name: &str,
        value: HookValue,
        _: HookValue,
        autoload: HookValue,
    ) -> Result<bool, OptionsError> {
        if self.values.borrow().contains_key(name) {
            return Ok(false);
        }
        self.update_option(name, value, autoload)
    }

    fn update_option(
        &self,
        name: &str,
        value: HookValue,
        autoload: HookValue,
    ) -> Result<bool, OptionsError> {
        let value = from_hook_value(&value).expect("a plain value");
        self.writes
            .borrow_mut()
            .push((name.to_string(), value.clone(), autoload));
        self.values.borrow_mut().insert(name.to_string(), value);
        Ok(true)
    }

    fn delete_option(&self, name: &str) -> Result<bool, OptionsError> {
        Ok(self.values.borrow_mut().remove(name).is_some())
    }
}

/// A site or network: single site 1 with the `wp_` prefix, or multisite whose other sites' options are a map.
pub struct FakeSites {
    pub multisite: bool,
    pub current: u64,
    pub blog_options: RefCell<HashMap<(u64, Vec<u8>), PhpValue>>,
}

impl Default for FakeSites {
    fn default() -> Self {
        Self {
            multisite: false,
            current: 1,
            blog_options: RefCell::default(),
        }
    }
}

impl Sites for FakeSites {
    fn is_multisite(&self) -> Result<bool, UserError> {
        Ok(self.multisite)
    }

    fn current_blog_id(&self) -> Result<u64, UserError> {
        Ok(self.current)
    }

    fn blog_prefix(&self, site: u64) -> Result<Vec<u8>, UserError> {
        Ok(if site <= 1 || !self.multisite {
            b"wp_".to_vec()
        } else {
            format!("wp_{site}_").into_bytes()
        })
    }

    fn blog_option(
        &self,
        site: u64,
        name: &[u8],
        default: &PhpValue,
    ) -> Result<PhpValue, UserError> {
        Ok(self
            .blog_options
            .borrow()
            .get(&(site, name.to_vec()))
            .cloned()
            .unwrap_or_else(|| default.clone()))
    }

    fn update_blog_option(
        &self,
        site: u64,
        name: &[u8],
        value: &PhpValue,
    ) -> Result<bool, UserError> {
        self.blog_options
            .borrow_mut()
            .insert((site, name.to_vec()), value.clone());
        Ok(true)
    }
}

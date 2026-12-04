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
use speedyspec_wp_options_contracts::{NetworkOptions, Options, OptionsError};
use speedyspec_wp_users_contracts::{
    BlockContextFacts, CapabilityPosts, CapabilityTerms, Comments, Constants, FileMods, Notices,
    ObjectMeta, PostFacts, PostTypeFacts, Sites, StatusFacts, TermFacts, Translator, UserError,
    UserLookup,
};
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

/// The network options API as a map, for `get_site_option()` and friends.
#[derive(Default)]
pub struct MapNetworkOptions {
    pub values: RefCell<HashMap<String, PhpValue>>,
    pub writes: RefCell<Vec<(String, PhpValue)>>,
}

impl NetworkOptions for MapNetworkOptions {
    fn get_network_option(
        &self,
        _: Option<u64>,
        name: &str,
        default: Option<HookValue>,
    ) -> Result<HookValue, OptionsError> {
        Ok(match self.values.borrow().get(name) {
            Some(value) => to_hook_value(value),
            None => default.unwrap_or(HookValue::Bool(false)),
        })
    }

    fn add_network_option(
        &self,
        id: Option<u64>,
        name: &str,
        value: HookValue,
    ) -> Result<bool, OptionsError> {
        if self.values.borrow().contains_key(name) {
            return Ok(false);
        }
        self.update_network_option(id, name, value)
    }

    fn update_network_option(
        &self,
        _: Option<u64>,
        name: &str,
        value: HookValue,
    ) -> Result<bool, OptionsError> {
        let value = from_hook_value(&value).expect("a plain value");
        self.writes
            .borrow_mut()
            .push((name.to_string(), value.clone()));
        self.values.borrow_mut().insert(name.to_string(), value);
        Ok(true)
    }

    fn delete_network_option(&self, _: Option<u64>, name: &str) -> Result<bool, OptionsError> {
        Ok(self.values.borrow_mut().remove(name).is_some())
    }
}

/// A fixture user, as the ports see it.
#[derive(Clone, Debug, Default)]
pub struct UserFacts {
    pub login: Option<Vec<u8>>,
    pub delete_users: bool,
    pub manage_network_users: bool,
}

/// One post's facts, with what `get_post_status()` and the trash meta answer.
#[derive(Clone, Debug)]
pub struct WorldPost {
    pub facts: PostFacts,
    pub status: Option<Vec<u8>>,
    pub trash_meta_status: PhpValue,
}

/// Every port `map_meta_cap()` and the super admins read, answered from one fixture (`compat_caps_world()`'s
/// report, or one a test builds), with each notice recorded.
#[derive(Default)]
pub struct World {
    pub ids: HashMap<String, i64>,
    pub posts: HashMap<i64, WorldPost>,
    pub post_types: HashMap<Vec<u8>, PostTypeFacts>,
    pub statuses: HashMap<Vec<u8>, StatusFacts>,
    pub terms: HashMap<i64, TermFacts>,
    pub taxonomies: HashMap<Vec<u8>, Vec<(PhpKey, PhpValue)>>,
    pub comments: HashMap<i64, PhpValue>,
    pub subtypes: HashMap<(String, i64), Vec<u8>>,
    pub protected: HashMap<(String, Vec<u8>), bool>,
    pub file_mods: HashMap<String, bool>,
    pub constants: HashMap<String, bool>,
    pub users: HashMap<i64, UserFacts>,
    pub multisite: bool,
    pub meta_caps: Vec<(PhpKey, PhpValue)>,
    pub current_user: i64,
    pub options: MapOptions,
    pub network: MapNetworkOptions,
    pub sites: FakeSites,
    pub notices: RefCell<Vec<PhpValue>>,
}

/// `(int)` of a PHP value, for tests.
pub trait AsInt {
    fn as_int(&self) -> i64;
}

impl AsInt for PhpValue {
    fn as_int(&self) -> i64 {
        int_of(self)
    }
}

fn int_of(value: &PhpValue) -> i64 {
    speedyspec_php_serialize::semantics::to_php_int(value)
}

fn hv_int(value: &HookValue) -> Option<i64> {
    from_hook_value(value).ok().map(|v| int_of(&v))
}

impl World {
    /// The world `compat_caps_world()` recorded.
    pub fn from_recorded(world: &PhpValue) -> World {
        let mut out = World::default();
        let entries = |v: &PhpValue| match v {
            PhpValue::Array(items) => items.clone(),
            _ => Vec::new(),
        };
        let name = |k: &PhpKey| match k {
            PhpKey::Str(s) => s.clone(),
            PhpKey::Int(i) => i.to_string().into_bytes(),
        };
        let truthy = |v: &PhpValue| !speedyspec_php_serialize::semantics::is_empty(v);
        let string = |v: &PhpValue| speedyspec_php_serialize::semantics::to_php_string(v);
        for (k, v) in entries(at(world, "ids")) {
            out.ids
                .insert(String::from_utf8(name(&k)).expect("a label"), int_of(&v));
        }
        for (k, v) in entries(at(world, "posts")) {
            let id = int_of(&PhpValue::Str(name(&k)));
            if let PhpValue::Array(_) = v {
                out.posts.insert(
                    id,
                    WorldPost {
                        facts: PostFacts {
                            id: int_of(at(&v, "ID")),
                            post_type: string(at(&v, "post_type")),
                            post_author: at(&v, "post_author").clone(),
                            post_status: string(at(&v, "post_status")),
                            post_parent: at(&v, "post_parent").clone(),
                        },
                        status: match at(&v, "status") {
                            PhpValue::Bool(false) => None,
                            other => Some(string(other)),
                        },
                        trash_meta_status: at(&v, "trash_meta_status").clone(),
                    },
                );
                out.subtypes
                    .insert(("post".into(), id), string(at(&v, "subtype")));
            }
        }
        for (k, v) in entries(at(world, "post_types")) {
            out.post_types.insert(
                name(&k),
                PostTypeFacts {
                    map_meta_cap: truthy(at(&v, "map_meta_cap")),
                    cap: entries(at(&v, "cap")),
                },
            );
        }
        for (k, v) in entries(at(world, "statuses")) {
            out.statuses.insert(
                name(&k),
                StatusFacts {
                    public: truthy(at(&v, "public")),
                    private: truthy(at(&v, "private")),
                },
            );
        }
        for (k, v) in entries(at(world, "terms")) {
            let id = int_of(&PhpValue::Str(name(&k)));
            if let PhpValue::Array(_) = v {
                out.terms.insert(
                    id,
                    TermFacts {
                        term_id: int_of(at(&v, "term_id")),
                        taxonomy: string(at(&v, "taxonomy")),
                    },
                );
                out.subtypes
                    .insert(("term".into(), id), string(at(&v, "subtype")));
            }
        }
        for (k, v) in entries(at(world, "taxonomies")) {
            out.taxonomies.insert(name(&k), entries(&v));
        }
        for (k, v) in entries(at(world, "comments")) {
            let id = int_of(&PhpValue::Str(name(&k)));
            if let PhpValue::Array(_) = v {
                out.comments.insert(id, at(&v, "comment_post_ID").clone());
                out.subtypes
                    .insert(("comment".into(), id), string(at(&v, "subtype")));
            }
        }
        for (k, v) in entries(at(world, "users")) {
            let id = int_of(&PhpValue::Str(name(&k)));
            out.users.insert(
                id,
                UserFacts {
                    login: match at(&v, "login") {
                        PhpValue::Null => None,
                        other => Some(string(other)),
                    },
                    delete_users: truthy(at(&v, "delete_users")),
                    manage_network_users: truthy(at(&v, "manage_network_users")),
                },
            );
            out.subtypes
                .insert(("user".into(), id), string(at(&v, "subtype")));
        }
        for (k, v) in entries(at(world, "options")) {
            out.options
                .values
                .borrow_mut()
                .insert(String::from_utf8(name(&k)).unwrap(), v);
        }
        for (k, v) in entries(at(world, "site_options")) {
            if !matches!(v, PhpValue::Bool(false)) {
                out.network
                    .values
                    .borrow_mut()
                    .insert(String::from_utf8(name(&k)).unwrap(), v);
            }
        }
        for (k, v) in entries(at(world, "file_mods")) {
            out.file_mods
                .insert(String::from_utf8(name(&k)).unwrap(), truthy(&v));
        }
        for (k, v) in entries(at(world, "constants")) {
            out.constants
                .insert(String::from_utf8(name(&k)).unwrap(), truthy(&v));
        }
        for (t, keys) in entries(at(world, "protected")) {
            for (k, v) in entries(&keys) {
                out.protected
                    .insert((String::from_utf8(name(&t)).unwrap(), name(&k)), truthy(&v));
            }
        }
        out.meta_caps = entries(at(world, "meta_caps"));
        out.multisite = truthy(at(world, "multisite"));
        out.sites.multisite = out.multisite;
        out
    }

    /// A fixture label's id, or the value as given (`string:` labels as the id's string).
    pub fn resolve(&self, arg: &Json) -> PhpValue {
        if let Json::Object(map) = arg
            && map.len() == 1
            && let Some(raw) = map.get("raw")
        {
            return from_arg(raw);
        }
        if let Json::String(text) = arg {
            if let Some(id) = self.ids.get(text) {
                return PhpValue::Int(*id);
            }
            if let Some(label) = text.strip_prefix("string:")
                && let Some(id) = self.ids.get(label)
            {
                return PhpValue::Str(id.to_string().into_bytes());
            }
        }
        from_arg(arg)
    }

    fn note(&self, entry: PhpValue) {
        self.notices.borrow_mut().push(entry);
    }
}

impl CapabilityPosts for World {
    fn post(&self, post: &HookValue) -> Result<Option<PostFacts>, UserError> {
        let value = from_hook_value(post).unwrap_or(PhpValue::Null);
        if matches!(value, PhpValue::Null | PhpValue::Bool(false)) {
            return Ok(None);
        }
        Ok(self.posts.get(&int_of(&value)).map(|p| p.facts.clone()))
    }

    fn post_status(&self, post: &HookValue) -> Result<Option<Vec<u8>>, UserError> {
        Ok(hv_int(post)
            .and_then(|id| self.posts.get(&id))
            .and_then(|p| p.status.clone()))
    }

    fn status_object(&self, name: &[u8]) -> Result<Option<StatusFacts>, UserError> {
        Ok(self.statuses.get(name).copied())
    }

    fn post_type(&self, name: &[u8]) -> Result<Option<PostTypeFacts>, UserError> {
        Ok(self.post_types.get(name).cloned())
    }

    fn trash_meta_status(&self, id: i64) -> Result<PhpValue, UserError> {
        Ok(self
            .posts
            .get(&id)
            .map(|p| p.trash_meta_status.clone())
            .unwrap_or(s("")))
    }

    fn edit_post_cap_for_block_binding(&self, post_type: &[u8]) -> Result<PhpValue, UserError> {
        let cap = &self
            .post_types
            .get(post_type)
            .expect("a registered post type")
            .cap;
        Ok(speedyspec_php_serialize::semantics::get(cap, "edit_post")
            .cloned()
            .unwrap_or(PhpValue::Null))
    }

    fn block_editor_context(&self, _: &HookValue) -> Result<BlockContextFacts, UserError> {
        Ok(BlockContextFacts::default())
    }

    fn meta_cap_alias(&self, cap: &PhpValue) -> Result<Option<PhpValue>, UserError> {
        let key = speedyspec_php_serialize::semantics::to_array_key(cap);
        Ok(self
            .meta_caps
            .iter()
            .find(|(k, _)| Some(k) == key.as_ref())
            .map(|(_, v)| v.clone())
            .filter(|v| !matches!(v, PhpValue::Null)))
    }
}

impl CapabilityTerms for World {
    fn term(&self, id: i64) -> Result<Option<TermFacts>, UserError> {
        Ok(self.terms.get(&id).cloned())
    }

    fn taxonomy_cap(&self, taxonomy: &[u8], name: &[u8]) -> Result<Option<PhpValue>, UserError> {
        Ok(self.taxonomies.get(taxonomy).map(|cap| {
            cap.iter()
                .find(|(k, _)| matches!(k, PhpKey::Str(s) if s == name))
                .map(|(_, v)| v.clone())
                .unwrap_or(PhpValue::Null)
        }))
    }
}

impl Comments for World {
    fn comment_post_id(&self, id: &HookValue) -> Result<Option<PhpValue>, UserError> {
        Ok(hv_int(id).and_then(|id| self.comments.get(&id).cloned()))
    }
}

impl ObjectMeta for World {
    fn subtype(&self, object_type: &str, id: i64) -> Result<Vec<u8>, UserError> {
        Ok(self
            .subtypes
            .get(&(object_type.to_string(), id))
            .cloned()
            .unwrap_or_default())
    }

    fn is_protected(&self, key: &PhpValue, object_type: &str) -> Result<bool, UserError> {
        let key = speedyspec_php_serialize::semantics::to_php_string(key);
        Ok(
            match self.protected.get(&(object_type.to_string(), key.clone())) {
                Some(answer) => *answer,
                None => key.first() == Some(&b'_'),
            },
        )
    }
}

impl FileMods for World {
    fn allowed(&self, context: &str) -> Result<bool, UserError> {
        Ok(self.file_mods.get(context).copied().unwrap_or(true))
    }
}

impl Constants for World {
    fn is_true(&self, name: &str) -> Result<bool, UserError> {
        Ok(self.constants.get(name).copied().unwrap_or(false))
    }
}

/// `get_userdata( $user )`'s id: `get_user_by( 'id' )` refuses anything `is_numeric()` refuses (`true` included).
fn user_id_of(user: &PhpValue) -> Option<i64> {
    match user {
        PhpValue::Int(i) => Some(*i),
        PhpValue::Float(f) => Some(*f as i64),
        PhpValue::Str(s) => std::str::from_utf8(s)
            .ok()
            .and_then(|t| t.trim().parse::<f64>().ok())
            .map(|f| f as i64),
        _ => None,
    }
}

impl World {
    /// The user a lookup means: the current user for a falsy value, else `get_userdata()`'s.
    fn user_of(&self, user: &PhpValue) -> Option<&UserFacts> {
        let id = if speedyspec_php_serialize::semantics::is_empty(user) {
            Some(self.current_user)
        } else {
            user_id_of(user)
        };
        id.and_then(|id| self.users.get(&id))
    }
}

impl UserLookup for World {
    fn user_login(&self, user: &PhpValue) -> Result<Option<Vec<u8>>, UserError> {
        Ok(self.user_of(user).and_then(|u| u.login.clone()))
    }

    fn has_cap(&self, user: &PhpValue, cap: &[u8]) -> Result<bool, UserError> {
        assert_eq!(
            cap, b"delete_users",
            "the world answers has_cap( 'delete_users' ) only"
        );
        Ok(self.user_of(user).is_some_and(|u| u.delete_users))
    }

    fn user_can(&self, user_id: &PhpValue, cap: &[u8]) -> Result<bool, UserError> {
        assert_eq!(
            cap, b"manage_network_users",
            "the world answers user_can( 'manage_network_users' ) only"
        );
        // user_can() looks the user up with get_userdata(), so a falsy id is nobody here, not the current user. No
        // role has manage_network_users: only a super admin has it, so on multisite it follows site_admins as the
        // step left it.
        let Some(user) = user_id_of(user_id).and_then(|id| self.users.get(&id)) else {
            return Ok(false);
        };
        if !self.multisite {
            return Ok(user.manage_network_users);
        }
        let admins = self
            .network
            .values
            .borrow()
            .get("site_admins")
            .cloned()
            .unwrap_or_else(|| list(vec![s("admin")]));
        Ok(match (&admins, &user.login) {
            (PhpValue::Array(items), Some(login)) => items
                .iter()
                .any(|(_, v)| matches!(v, PhpValue::Str(s) if s == login)),
            _ => false,
        })
    }
}

impl Translator for World {
    fn translate(&self, text: &str, _: Option<&str>) -> Result<String, UserError> {
        Ok(text.to_string())
    }
}

impl Notices for World {
    fn doing_it_wrong(
        &self,
        function: &str,
        message: &str,
        version: &str,
    ) -> Result<(), UserError> {
        self.note(arr(vec![(
            "notice",
            list(vec![s(function), s(message), s(version)]),
        )]));
        Ok(())
    }

    fn deprecated_function(
        &self,
        function: &str,
        version: &str,
        replacement: &str,
    ) -> Result<(), UserError> {
        self.note(arr(vec![(
            "deprecated",
            list(vec![s(function), s(replacement), s(version)]),
        )]));
        Ok(())
    }

    fn deprecated_hook(
        &self,
        hook: &str,
        version: &str,
        replacement: &str,
    ) -> Result<(), UserError> {
        self.note(arr(vec![(
            "deprecated_hook",
            list(vec![
                s(hook),
                s(replacement),
                s(version),
                PhpValue::Str(Vec::new()),
            ]),
        )]));
        Ok(())
    }
}

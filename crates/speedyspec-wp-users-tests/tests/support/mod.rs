//! A rig of the read rules' ports in Rust, seeded from the recording's fixture rows, and the recording's plain form
//! of PHP values (`speedyspec_compat_plain()` then the driver's normalisation).

#![allow(dead_code)]

use std::path::PathBuf;
use std::rc::Rc;

use base64::Engine;
use serde_json::{Value as Json, json};
use speedyspec_php_serialize::{PhpKey, PhpValue, from_hook_value};
use speedyspec_wp_hooks::{IgnoreDeprecations, WpHookApi};
use speedyspec_wp_hooks_contracts::HookValue;
use speedyspec_wp_hooks_memory::MemoryHookStore;
use speedyspec_wp_kses::KsesApi;
use speedyspec_wp_meta::{MetaDeps, MetaKeyRegistry, MetadataApi, UnfilteredProtection};
use speedyspec_wp_meta_contracts::{
    Installing, MetaKey, MetaRepositories, MetaType, ObjectId, ObjectSubtypes, SerializedValue,
};
use speedyspec_wp_meta_memory::MemoryMetaRepositories;
use speedyspec_wp_object_cache::{ObjectCachePorts, WpObjectCache};
use speedyspec_wp_shortcode_contracts::TagName;
use speedyspec_wp_text::adapters::{
    FixedMimeTypes, FixedSmilies, HostLinkContext, PhpMtRand, kses_for,
};
use speedyspec_wp_text::{TextApi, TextDeps};
use speedyspec_wp_text_escape::EscapeApi;
use speedyspec_wp_text_memory::{
    EnglishTranslator, FixedLocale, FixedShortcodeTags, FixedSiteSettings, FixedTexturizeOverrides,
    RecordingDiagnostics,
};
use speedyspec_wp_users::UserReadPorts;
use speedyspec_wp_users_contracts::{
    Formatting, Microtime, Notices, Redacted, Sites, Translator, User, UserError, UserField,
    UserId, UserRepository,
};
use speedyspec_wp_users_memory::MemoryUserRepository;

/// The recording of `compat/users-read`, single site or multisite.
pub fn recording(multisite: bool) -> (Json, Json) {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../compat/users-read");
    let name = if multisite {
        "wordpress-7.2-RC2-multisite.json"
    } else {
        "wordpress-7.2-RC2.json"
    };
    let read = |p: PathBuf| -> Json {
        serde_json::from_str(&std::fs::read_to_string(p).unwrap()).unwrap()
    };
    (read(dir.join("scenarios.json")), read(dir.join(name)))
}

/// A normalised PHP array (`{"array": [[key, value], …]}`) as pairs.
pub fn pairs(value: &Json) -> Vec<(Json, Json)> {
    value["array"]
        .as_array()
        .map(|items| {
            items
                .iter()
                .map(|pair| (pair[0].clone(), pair[1].clone()))
                .collect()
        })
        .unwrap_or_default()
}

/// The value under `key` in a normalised PHP array.
pub fn field<'a>(value: &'a Json, key: &str) -> &'a Json {
    value["array"]
        .as_array()
        .and_then(|items| items.iter().find(|pair| pair[0] == key))
        .map_or(&Json::Null, |pair| &pair[1])
}

fn bytes(value: &Json) -> Vec<u8> {
    match value {
        Json::String(s) => s.as_bytes().to_vec(),
        Json::Object(o) if o.contains_key("bytes") => base64::engine::general_purpose::STANDARD
            .decode(o["bytes"].as_str().unwrap())
            .unwrap(),
        Json::Number(n) => n.to_string().into_bytes(),
        _ => Vec::new(),
    }
}

/// A recorded value back as a PHP value (the recording's plain form of a scalar or array).
pub fn php(value: &Json) -> PhpValue {
    match value {
        Json::Null => PhpValue::Null,
        Json::Bool(b) => PhpValue::Bool(*b),
        Json::Number(n) => match n.as_i64() {
            Some(i) => PhpValue::Int(i),
            None => PhpValue::Float(n.as_f64().unwrap()),
        },
        Json::String(s) => PhpValue::Str(s.as_bytes().to_vec()),
        Json::Object(o) if o.contains_key("bytes") => PhpValue::Str(bytes(value)),
        Json::Object(o) if o.contains_key("array") => PhpValue::Array(
            pairs(value)
                .into_iter()
                .map(|(k, v)| {
                    let key = match k {
                        Json::Number(n) => PhpKey::Int(n.as_i64().unwrap()),
                        other => PhpKey::Str(bytes(&other)),
                    };
                    (key, php(&v))
                })
                .collect(),
        ),
        Json::Object(o) if o.contains_key("float") => PhpValue::Float(o["float"].as_f64().unwrap()),
        // A scenario's own argument: a JSON list is a PHP list, a JSON object an associative array.
        Json::Array(items) => PhpValue::Array(
            items
                .iter()
                .enumerate()
                .map(|(i, v)| (PhpKey::Int(i as i64), php(v)))
                .collect(),
        ),
        Json::Object(o) => PhpValue::Array(
            o.iter()
                .map(|(k, v)| (PhpKey::Str(k.as_bytes().to_vec()), php(v)))
                .collect(),
        ),
    }
}

fn text(b: &[u8]) -> Json {
    match std::str::from_utf8(b) {
        Ok(s) => Json::String(s.to_owned()),
        Err(_) => json!({ "bytes": base64::engine::general_purpose::STANDARD.encode(b) }),
    }
}

fn key_json(key: &PhpKey) -> Json {
    match key {
        PhpKey::Int(i) => json!(i),
        PhpKey::Str(s) => text(s),
    }
}

/// A PHP value in the recording's plain form: an object is `['class' => …, 'props' => …]`, an array
/// `{"array": [[key, value], …]}`.
pub fn plain(value: &PhpValue) -> Json {
    match value {
        PhpValue::Null => Json::Null,
        PhpValue::Bool(b) => json!(b),
        PhpValue::Int(i) => json!(i),
        PhpValue::Float(f) => json!(f),
        PhpValue::Str(s) => text(s),
        PhpValue::Array(items) => json!({
            "array": items.iter().map(|(k, v)| json!([key_json(k), plain(v)])).collect::<Vec<_>>()
        }),
        PhpValue::Object { class, properties } => json!({
            "array": [
                ["class", class],
                ["props", plain(&PhpValue::Array(properties.clone()))],
            ]
        }),
        other => panic!("an unexpected value: {other:?}"),
    }
}

/// A hook value in the recording's plain form.
pub fn plain_hook(value: &HookValue) -> Json {
    plain(&from_hook_value(value).expect("a PHP value"))
}

/// The fixture the recording's `compat_users_read_rows` step reported.
pub struct Fixture {
    /// The labels, in insertion order, with their ids.
    pub ids: Vec<(String, i64)>,
    /// The `wp_users` rows.
    pub users: Vec<User>,
    /// The `wp_usermeta` rows: user, key, stored value.
    pub usermeta: Vec<(i64, Vec<u8>, Vec<u8>)>,
}

impl Fixture {
    /// The fixture the first scenario's first step recorded.
    pub fn from_recording(results: &Json) -> Fixture {
        let rows = &results["results"]["data_by_fields"][0]["returned"];
        let ids = pairs(field(rows, "ids"))
            .into_iter()
            .map(|(k, v)| (k.as_str().unwrap().to_owned(), v.as_i64().unwrap()))
            .collect();
        let users = pairs(field(rows, "users"))
            .into_iter()
            .map(|(_, row)| {
                let col = |name: &str| bytes(field(&row, name));
                let known = [
                    "ID",
                    "user_login",
                    "user_pass",
                    "user_nicename",
                    "user_email",
                    "user_url",
                    "user_registered",
                    "user_activation_key",
                    "user_status",
                    "display_name",
                    "spam",
                    "deleted",
                ];
                let num = |name: &str| {
                    let b = col(name);
                    String::from_utf8(b)
                        .ok()
                        .and_then(|s| s.parse::<i64>().ok())
                };
                User {
                    id: UserId(num("ID").unwrap()),
                    login: col("user_login"),
                    pass: Redacted::new(col("user_pass")),
                    nicename: col("user_nicename"),
                    email: col("user_email"),
                    url: col("user_url"),
                    registered: col("user_registered"),
                    activation_key: Redacted::new(col("user_activation_key")),
                    status: num("user_status").unwrap_or(0),
                    display_name: col("display_name"),
                    spam: num("spam"),
                    deleted: num("deleted"),
                    extra: pairs(&row)
                        .into_iter()
                        .filter(|(k, _)| !known.contains(&k.as_str().unwrap_or("")))
                        .map(|(k, v)| (bytes(&k), if v.is_null() { None } else { Some(bytes(&v)) }))
                        .collect(),
                }
            })
            .collect();
        let usermeta = pairs(field(rows, "usermeta"))
            .into_iter()
            .map(|(_, row)| {
                (
                    String::from_utf8(bytes(field(&row, "user_id")))
                        .unwrap()
                        .parse()
                        .unwrap(),
                    bytes(field(&row, "meta_key")),
                    bytes(field(&row, "meta_value")),
                )
            })
            .collect();
        Fixture {
            ids,
            users,
            usermeta,
        }
    }

    /// The id of a label (`user:ed`).
    pub fn id(&self, label: &str) -> Option<i64> {
        self.ids.iter().find(|(l, _)| l == label).map(|(_, id)| *id)
    }
}

/// `get_object_subtype( 'user', … )`.
struct UserSubtype;
impl ObjectSubtypes for UserSubtype {
    fn subtype_of(&self, _: &MetaType, _: ObjectId) -> String {
        "user".into()
    }
}

struct NotInstalling;
impl Installing for NotInstalling {
    fn installing(&self) -> bool {
        false
    }
}

/// `sanitize_user()` and the escapers over the Rust text API.
pub struct RustFormatting {
    text: Rc<TextApi>,
    escape: Rc<EscapeApi>,
}

fn text_error(e: impl std::fmt::Display) -> UserError {
    UserError::Hook(e.to_string())
}

fn string_bytes(value: &PhpValue) -> Vec<u8> {
    speedyspec_php_serialize::semantics::to_php_string(value)
}

fn back(value: HookValue) -> PhpValue {
    from_hook_value(&value).expect("a PHP value")
}

impl Formatting for RustFormatting {
    fn sanitize_title(&self, t: &PhpValue) -> Result<PhpValue, UserError> {
        Ok(t.clone())
    }
    fn is_email(&self, t: &PhpValue) -> Result<PhpValue, UserError> {
        Ok(t.clone())
    }
    fn specialchars_decode(&self, t: &PhpValue) -> Result<PhpValue, UserError> {
        Ok(t.clone())
    }
    fn sanitize_text_field(&self, t: &PhpValue) -> Result<PhpValue, UserError> {
        Ok(t.clone())
    }
    fn sanitize_user(&self, name: &PhpValue, strict: bool) -> Result<PhpValue, UserError> {
        self.text
            .sanitize_user(&string_bytes(name), strict)
            .map(back)
            .map_err(text_error)
    }
    fn esc_html(&self, t: &PhpValue) -> Result<PhpValue, UserError> {
        self.escape
            .esc_html(&string_bytes(t))
            .map(back)
            .map_err(text_error)
    }
    fn esc_attr(&self, t: &PhpValue) -> Result<PhpValue, UserError> {
        self.escape
            .esc_attr(&string_bytes(t))
            .map(back)
            .map_err(text_error)
    }
    fn esc_url(&self, t: &PhpValue) -> Result<PhpValue, UserError> {
        self.text
            .esc_url(&string_bytes(t), None, b"display")
            .map(back)
            .map_err(text_error)
    }
    fn esc_js(&self, t: &PhpValue) -> Result<PhpValue, UserError> {
        self.escape
            .esc_js(&string_bytes(t))
            .map(back)
            .map_err(text_error)
    }
}

/// The frozen clock the recording ran at.
pub struct FrozenClock;
impl Microtime for FrozenClock {
    fn microtime(&self) -> Result<Vec<u8>, UserError> {
        Ok(b"0.00000000 1767225600".to_vec())
    }
}

/// Notices raised, in order.
#[derive(Default)]
pub struct Raised(pub std::cell::RefCell<Vec<(String, String, String)>>);
impl Notices for Raised {
    fn doing_it_wrong(&self, f: &str, m: &str, v: &str) -> Result<(), UserError> {
        self.0.borrow_mut().push((f.into(), m.into(), v.into()));
        Ok(())
    }
    fn deprecated_function(&self, _: &str, _: &str, _: &str) -> Result<(), UserError> {
        Ok(())
    }
    fn deprecated_hook(&self, _: &str, _: &str, _: &str) -> Result<(), UserError> {
        Ok(())
    }
}

/// `__()` without translations.
pub struct Untranslated;
impl Translator for Untranslated {
    fn translate(&self, text: &str, _: Option<&str>) -> Result<String, UserError> {
        Ok(text.into())
    }
}

/// Site 1, with `wp_` tables.
pub struct SiteOne(pub bool);
impl Sites for SiteOne {
    fn is_multisite(&self) -> Result<bool, UserError> {
        Ok(self.0)
    }
    fn current_blog_id(&self) -> Result<u64, UserError> {
        Ok(1)
    }
    fn blog_prefix(&self, site: u64) -> Result<Vec<u8>, UserError> {
        Ok(if site <= 1 {
            b"wp_".to_vec()
        } else {
            format!("wp_{site}_").into_bytes()
        })
    }
    fn blog_option(&self, _: u64, _: &[u8], d: &PhpValue) -> Result<PhpValue, UserError> {
        Ok(d.clone())
    }
    fn update_blog_option(&self, _: u64, _: &[u8], _: &PhpValue) -> Result<bool, UserError> {
        Ok(false)
    }
}

/// The memory repository as MySQL's `utf8mb4_unicode_520_ci` compares the fixture's ASCII values: case-insensitive,
/// trailing spaces ignored. The memory repository compares bytes exactly; the collation is the SQL engine's.
pub struct Collated(pub MemoryUserRepository, pub Vec<User>);

fn fold(b: &[u8]) -> Vec<u8> {
    let end = b.iter().rposition(|c| *c != b' ').map_or(0, |e| e + 1);
    b[..end].to_ascii_lowercase()
}

impl UserRepository for Collated {
    fn insert(
        &self,
        row: &speedyspec_wp_users_contracts::UserChanges,
    ) -> Result<UserId, UserError> {
        self.0.insert(row)
    }
    fn update(
        &self,
        id: UserId,
        changes: &speedyspec_wp_users_contracts::UserChanges,
    ) -> Result<(), UserError> {
        self.0.update(id, changes)
    }
    fn delete(&self, id: UserId) -> Result<bool, UserError> {
        self.0.delete(id)
    }
    fn nicename_owner(&self, nicename: &[u8], login: &[u8]) -> Result<Option<UserId>, UserError> {
        self.0.nicename_owner(nicename, login)
    }
    fn engine(&self) -> String {
        "memory".into()
    }

    fn find_by(&self, field: UserField, value: &[u8]) -> Result<Option<User>, UserError> {
        if field == UserField::Id {
            return self.0.find_by(field, value);
        }
        Ok(self
            .1
            .iter()
            .find(|u| {
                let column = match field {
                    UserField::Login => &u.login,
                    UserField::Slug => &u.nicename,
                    _ => &u.email,
                };
                fold(column) == fold(value)
            })
            .cloned())
    }

    fn find_many(&self, ids: &[UserId]) -> Result<Vec<User>, UserError> {
        self.0.find_many(ids)
    }
}

/// The ports, owned.
pub struct Rig {
    pub hooks: Rc<WpHookApi>,
    pub cache: Rc<WpObjectCache>,
    pub meta: Rc<MetadataApi>,
    pub users: Collated,
    pub formatting: RustFormatting,
    pub notices: Raised,
    pub translator: Untranslated,
    pub clock: FrozenClock,
    pub sites: SiteOne,
}

impl Rig {
    /// A rig over `fixture`'s rows, with nothing cached.
    pub fn new(fixture: &Fixture, multisite: bool) -> Rig {
        let hooks = Rc::new(WpHookApi::new(
            Rc::new(MemoryHookStore::new()),
            Rc::new(IgnoreDeprecations),
        ));
        let cache = Rc::new(WpObjectCache::new(ObjectCachePorts::rust(), None));
        let repositories = Rc::new(MemoryMetaRepositories::new(&["user"]));
        let user = MetaType::new("user").unwrap();
        let repo = repositories.for_type(&user).unwrap();
        for (object, key, value) in &fixture.usermeta {
            repo.add(
                ObjectId(*object as u64),
                &MetaKey::new(key.clone()),
                Some(&SerializedValue::new(value.clone())),
            )
            .unwrap();
        }
        let meta = MetadataApi::new(MetaDeps {
            hooks: hooks.clone(),
            cache: cache.clone(),
            repositories,
            keys: Rc::new(MetaKeyRegistry::new()),
            subtypes: Rc::new(UserSubtype),
            protection: Rc::new(UnfilteredProtection),
            installing: Rc::new(NotInstalling),
        });
        let diagnostics = Rc::new(RecordingDiagnostics::default());
        let settings = Rc::new(FixedSiteSettings::default());
        let escape = Rc::new(EscapeApi::new(
            hooks.clone(),
            settings.clone(),
            diagnostics.clone(),
        ));
        let kses: Rc<KsesApi> = kses_for(hooks.clone(), escape.clone());
        let tags = vec![TagName::new(b"caption").unwrap()];
        let text = Rc::new(TextApi::new(TextDeps {
            hooks: hooks.clone(),
            settings,
            translator: Rc::new(EnglishTranslator),
            diagnostics,
            texturize_overrides: Rc::new(FixedTexturizeOverrides::default()),
            shortcode_tags: Rc::new(FixedShortcodeTags(tags)),
            escape: escape.clone(),
            kses: kses.clone(),
            locale: Rc::new(FixedLocale::default()),
            mime_types: Rc::new(FixedMimeTypes::wordpress()),
            random: Rc::new(PhpMtRand::seeded(1)),
            smilies: Rc::new(FixedSmilies::wordpress(
                b"http://example.org/wp-includes/",
                b"http://example.org",
            )),
            link_context: Rc::new(HostLinkContext::new(kses, b"http://example.org")),
        }));
        Rig {
            hooks,
            cache,
            meta,
            users: Collated(
                MemoryUserRepository::new(fixture.users.clone()),
                fixture.users.clone(),
            ),
            formatting: RustFormatting { text, escape },
            notices: Raised::default(),
            translator: Untranslated,
            clock: FrozenClock,
            sites: SiteOne(multisite),
        }
    }

    /// The ports, borrowed for one call.
    pub fn ports(&self) -> UserReadPorts<'_> {
        UserReadPorts {
            hooks: self.hooks.as_ref(),
            cache: self.cache.as_ref(),
            meta: self.meta.as_ref(),
            users: &self.users,
            formatting: &self.formatting,
            notices: &self.notices,
            translator: &self.translator,
            clock: &self.clock,
            sites: &self.sites,
        }
    }

    /// The recording's `cache` report: each fixture user's entries in the five groups, then `last_changed`.
    pub fn cache_report(&self, fixture: &Fixture) -> Json {
        let mut out = Vec::new();
        for (label, id) in &fixture.ids {
            if !label.starts_with("user:") {
                continue;
            }
            let user = fixture.users.iter().find(|u| u.id.0 == *id).unwrap();
            let mut entry = Vec::new();
            for (group, key) in [
                ("users", HookValue::Int(*id)),
                ("userlogins", bytes_value(&user.login)),
                ("useremail", bytes_value(&user.email)),
                ("userslugs", bytes_value(&user.nicename)),
                ("user_meta", HookValue::Int(*id)),
            ] {
                if let Some(value) = self.cache.peek(&key, &HookValue::Str(group.into())) {
                    entry.push(json!([group, plain_hook(&value)]));
                }
            }
            if !entry.is_empty() {
                out.push(json!([label, { "array": entry }]));
            }
        }
        let last = self
            .cache
            .peek(
                &HookValue::Str("last_changed".into()),
                &HookValue::Str("users".into()),
            )
            .map_or(json!(false), |v| plain_hook(&v));
        out.push(json!(["last_changed", last]));
        json!({ "array": out })
    }
}

fn bytes_value(b: &[u8]) -> HookValue {
    match std::str::from_utf8(b) {
        Ok(s) => HookValue::Str(s.to_owned()),
        Err(_) => HookValue::Bytes(b.to_vec()),
    }
}

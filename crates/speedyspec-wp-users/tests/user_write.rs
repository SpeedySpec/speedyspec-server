//! Inserting and updating users (user.php L2109-L3058 and pluggable.php's `wp_set_password()`, WordPress 7.2-RC2)
//! over memory hooks, the memory repository and fakes of the write ports: the order of hooks and meta writes, the
//! errors, slashes, character lengths, odd filter answers, updates that change little, the change mails, the
//! password action and fail-closed hashing.

mod support;

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use speedyspec_php_serialize::{PhpKey, PhpValue, from_hook_value, to_hook_value};
use speedyspec_wp_db_contracts::{Field, QueryOutcome, WpDbError, WpValue, Wpdb};
use speedyspec_wp_hooks::{IgnoreDeprecations, WpHookApi};
use speedyspec_wp_hooks_contracts::{Callback, HookError, HookName, HookValue, Key};
use speedyspec_wp_hooks_memory::MemoryHookStore;
use speedyspec_wp_meta_contracts::{
    MetaId, MetaKey, MetaType, Metadata, MetadataError, ObjectId, UpdateOutcome,
};
use speedyspec_wp_object_cache_contracts::{ObjectCache, ObjectCacheError};
use speedyspec_wp_users::{
    UserQueryRoles, UserReadPorts, UserWriteSteps, UserWritingPorts, add_magic_quotes,
    additional_user_keys, create_user, delete_user, editable_roles, email_exists, insert_user,
    mb_len, mb_prefix, new_user_email_admin_notice, register_new_user,
    register_persisted_preferences_meta, send_confirmation_on_profile_email,
    send_new_user_notifications, set_password, sprintf, update_user, username_exists,
    validate_username, wp_slash, wp_unslash,
};
use speedyspec_wp_users_contracts::conformance::sample_user;
use speedyspec_wp_users_contracts::{
    AdminNotices, AuthCookieRefresh, CacheCleaners, Constants, CurrentUser, ErrorObjects,
    Formatting, Links, Locales, Mailer, MetaRegistration, Microtime, NewUserNotification, Notices,
    Passwords, RequestValues, Translator, Urls, User, UserByField, UserById, UserError, UserField,
    UserId, UserPostTypeFacts, UserPosts, UserRepository, UserWriteError,
};
use speedyspec_wp_users_memory::MemoryUserRepository;
use support::{FakeSites, MapOptions, arr, s};

type Log = Rc<RefCell<Vec<String>>>;

fn text(value: &PhpValue) -> String {
    String::from_utf8_lossy(&speedyspec_php_serialize::semantics::to_php_string(value)).into_owned()
}

fn get<'a>(value: &'a PhpValue, name: &str) -> Option<&'a PhpValue> {
    match value {
        PhpValue::Array(items)
        | PhpValue::Object {
            properties: items, ..
        } => items
            .iter()
            .find(|(k, _)| *k == PhpKey::Str(name.as_bytes().to_vec()))
            .map(|(_, v)| v),
        _ => None,
    }
}

/// A map cache.
#[derive(Default)]
struct MapCache(RefCell<Vec<((String, String), HookValue)>>);

fn hkey(value: &HookValue) -> String {
    format!("{value:?}")
}

impl ObjectCache for MapCache {
    fn get(
        &self,
        key: &HookValue,
        group: &HookValue,
        _: bool,
    ) -> Result<Option<HookValue>, ObjectCacheError> {
        let id = (hkey(group), hkey(key));
        Ok(self
            .0
            .borrow()
            .iter()
            .find(|(k, _)| *k == id)
            .map(|(_, v)| v.clone()))
    }
    fn read_with(
        &self,
        key: &HookValue,
        group: &HookValue,
        force: bool,
        reader: &mut dyn FnMut(Option<&HookValue>),
    ) -> Result<(), ObjectCacheError> {
        let value = self.get(key, group, force)?;
        reader(value.as_ref());
        Ok(())
    }
    fn get_multiple(
        &self,
        _: &[HookValue],
        _: &HookValue,
        _: bool,
    ) -> Result<Vec<(Key, HookValue)>, ObjectCacheError> {
        Ok(Vec::new())
    }
    fn peek(&self, key: &HookValue, group: &HookValue) -> Option<HookValue> {
        self.get(key, group, false).ok().flatten()
    }
    fn add_multiple(
        &self,
        _: Vec<(Key, HookValue)>,
        _: &HookValue,
        _: i64,
    ) -> Result<Vec<(Key, bool)>, ObjectCacheError> {
        Ok(Vec::new())
    }
    fn set_multiple(
        &self,
        _: Vec<(Key, HookValue)>,
        _: &HookValue,
        _: i64,
    ) -> Result<Vec<(Key, bool)>, ObjectCacheError> {
        Ok(Vec::new())
    }
    fn delete_multiple(
        &self,
        _: &[HookValue],
        _: &HookValue,
    ) -> Result<Vec<(Key, bool)>, ObjectCacheError> {
        Ok(Vec::new())
    }
    fn add_global_groups(&self, _: &[HookValue]) {}
    fn is_persistent(&self) -> bool {
        false
    }
    fn add(
        &self,
        key: &HookValue,
        data: HookValue,
        group: &HookValue,
        expire: i64,
    ) -> Result<bool, ObjectCacheError> {
        self.set(key, data, group, expire)
    }
    fn set(
        &self,
        key: &HookValue,
        data: HookValue,
        group: &HookValue,
        _: i64,
    ) -> Result<bool, ObjectCacheError> {
        let id = (hkey(group), hkey(key));
        let mut map = self.0.borrow_mut();
        map.retain(|(k, _)| *k != id);
        map.push((id, data));
        Ok(true)
    }
    fn delete(&self, key: &HookValue, group: &HookValue) -> Result<bool, ObjectCacheError> {
        let id = (hkey(group), hkey(key));
        self.0.borrow_mut().retain(|(k, _)| *k != id);
        Ok(true)
    }
}

/// User meta as a list, every write logged as `add_meta key=value` or `update_meta key=value`.
struct FakeMeta {
    rows: RefCell<Vec<(u64, Vec<u8>, PhpValue)>>,
    log: Log,
}

impl Metadata for FakeMeta {
    fn add(
        &self,
        _: &MetaType,
        object: ObjectId,
        key: &MetaKey,
        value: PhpValue,
        _: bool,
    ) -> Result<Option<MetaId>, MetadataError> {
        self.log.borrow_mut().push(format!(
            "add_meta {}={}",
            String::from_utf8_lossy(key.as_bytes()),
            text(&value)
        ));
        self.rows
            .borrow_mut()
            .push((object.0, key.as_bytes().to_vec(), value));
        Ok(Some(MetaId(self.rows.borrow().len() as u64)))
    }
    fn update(
        &self,
        _: &MetaType,
        object: ObjectId,
        key: &MetaKey,
        value: PhpValue,
        _: Option<PhpValue>,
    ) -> Result<UpdateOutcome, MetadataError> {
        self.log.borrow_mut().push(format!(
            "update_meta {}={}",
            String::from_utf8_lossy(key.as_bytes()),
            text(&value)
        ));
        let mut rows = self.rows.borrow_mut();
        rows.retain(|(o, k, _)| !(*o == object.0 && k == key.as_bytes()));
        rows.push((object.0, key.as_bytes().to_vec(), value));
        Ok(UpdateOutcome::Updated)
    }
    fn delete(
        &self,
        _: &MetaType,
        object: ObjectId,
        key: &MetaKey,
        _: Option<PhpValue>,
        _: bool,
    ) -> Result<bool, MetadataError> {
        self.log.borrow_mut().push(format!(
            "delete_meta {}",
            String::from_utf8_lossy(key.as_bytes())
        ));
        self.rows
            .borrow_mut()
            .retain(|(o, k, _)| !(*o == object.0 && k == key.as_bytes()));
        Ok(true)
    }
    fn get(
        &self,
        _: &MetaType,
        object: ObjectId,
        key: Option<&MetaKey>,
        _: bool,
    ) -> Result<PhpValue, MetadataError> {
        Ok(self
            .rows
            .borrow()
            .iter()
            .find(|(o, k, _)| *o == object.0 && key.is_some_and(|key| k == key.as_bytes()))
            .map(|(_, _, v)| v.clone())
            .unwrap_or(PhpValue::Str(Vec::new())))
    }
    fn get_raw(
        &self,
        t: &MetaType,
        object: ObjectId,
        key: Option<&MetaKey>,
        single: bool,
    ) -> Result<Option<PhpValue>, MetadataError> {
        self.get(t, object, key, single).map(Some)
    }
    fn get_default(
        &self,
        _: &MetaType,
        _: ObjectId,
        _: &MetaKey,
        _: bool,
    ) -> Result<PhpValue, MetadataError> {
        Ok(PhpValue::Str(Vec::new()))
    }
    fn exists(&self, _: &MetaType, object: ObjectId, key: &MetaKey) -> Result<bool, MetadataError> {
        Ok(self
            .rows
            .borrow()
            .iter()
            .any(|(o, k, _)| *o == object.0 && k == key.as_bytes()))
    }
    fn get_by_mid(
        &self,
        _: &MetaType,
        _: MetaId,
    ) -> Result<Option<speedyspec_wp_meta_contracts::Meta>, MetadataError> {
        Ok(None)
    }
    fn update_by_mid(
        &self,
        _: &MetaType,
        _: MetaId,
        _: PhpValue,
        _: Option<&MetaKey>,
    ) -> Result<bool, MetadataError> {
        Ok(false)
    }
    fn delete_by_mid(&self, _: &MetaType, _: MetaId) -> Result<bool, MetadataError> {
        Ok(false)
    }
    fn update_cache(
        &self,
        _: &MetaType,
        _: &[ObjectId],
    ) -> Result<Option<PhpValue>, MetadataError> {
        Ok(None)
    }
}

/// formatting.php's functions, simplified: `sanitize_user()` keeps `[a-z0-9 _.\-@]` (strict) and trims,
/// `sanitize_title()` lowercases and turns spaces into dashes, `is_email()` wants an `@`.
struct Fmt;

impl Formatting for Fmt {
    fn sanitize_user(&self, name: &PhpValue, strict: bool) -> Result<PhpValue, UserError> {
        let raw = speedyspec_php_serialize::semantics::to_php_string(name);
        let kept: Vec<u8> = raw
            .iter()
            .copied()
            .filter(|b| !strict || b.is_ascii_alphanumeric() || b" _.-@".contains(b))
            .collect();
        let trimmed = String::from_utf8_lossy(&kept).trim().to_string();
        Ok(PhpValue::Str(trimmed.into_bytes()))
    }
    fn esc_html(&self, t: &PhpValue) -> Result<PhpValue, UserError> {
        Ok(t.clone())
    }
    fn esc_attr(&self, t: &PhpValue) -> Result<PhpValue, UserError> {
        Ok(t.clone())
    }
    fn esc_url(&self, t: &PhpValue) -> Result<PhpValue, UserError> {
        Ok(t.clone())
    }
    fn esc_js(&self, t: &PhpValue) -> Result<PhpValue, UserError> {
        Ok(t.clone())
    }
    fn sanitize_title(&self, t: &PhpValue) -> Result<PhpValue, UserError> {
        Ok(s(&text(t).to_lowercase().replace(' ', "-")))
    }
    fn is_email(&self, e: &PhpValue) -> Result<PhpValue, UserError> {
        Ok(if text(e).contains('@') {
            e.clone()
        } else {
            PhpValue::Bool(false)
        })
    }
    fn specialchars_decode(&self, t: &PhpValue) -> Result<PhpValue, UserError> {
        Ok(s(&text(t).replace("&amp;", "&").replace("&#039;", "'")))
    }
    fn sanitize_text_field(&self, t: &PhpValue) -> Result<PhpValue, UserError> {
        Ok(t.clone())
    }
}

/// A site's translations: the text a string translates to, or the string itself.
#[derive(Default)]
struct Translations(RefCell<Vec<(String, String)>>);
impl Translator for Translations {
    fn translate(&self, text: &str, _: Option<&str>) -> Result<String, UserError> {
        Ok(self
            .0
            .borrow()
            .iter()
            .find(|(from, _)| from == text)
            .map_or_else(|| text.to_string(), |(_, to)| to.clone()))
    }
}

#[derive(Default)]
struct Noted(RefCell<Vec<String>>);
impl Notices for Noted {
    fn doing_it_wrong(&self, f: &str, m: &str, _: &str) -> Result<(), UserError> {
        self.0.borrow_mut().push(format!("doing_it_wrong {f}: {m}"));
        Ok(())
    }
    fn deprecated_function(&self, _: &str, _: &str, _: &str) -> Result<(), UserError> {
        Ok(())
    }
    fn deprecated_hook(&self, _: &str, _: &str, _: &str) -> Result<(), UserError> {
        Ok(())
    }
    fn deprecated_argument(&self, _: &str, _: &str, _: &str) -> Result<(), UserError> {
        Ok(())
    }
    fn trigger_error(&self, f: &str, m: &str, level: i64) -> Result<(), UserError> {
        self.0
            .borrow_mut()
            .push(format!("trigger_error {f} {level}: {m}"));
        Ok(())
    }
}

struct Clock;
impl Microtime for Clock {
    fn microtime(&self) -> Result<Vec<u8>, UserError> {
        Ok(b"0.00000000 1767225600".to_vec())
    }
}

/// `wp_hash_password()` as `hash:<plain>`, or a failure.
struct Hasher {
    fails: bool,
}
impl Passwords for Hasher {
    fn hash(&self, p: &PhpValue) -> Result<PhpValue, UserError> {
        if self.fails {
            return Err(UserError::Hook("wp_hash_password() is not declared".into()));
        }
        Ok(s(&format!("hash:{}", text(p))))
    }
    fn generate(&self, length: i64, _: bool) -> Result<PhpValue, UserError> {
        Ok(s(&"g".repeat(length as usize)))
    }
    fn rand(&self) -> Result<PhpValue, UserError> {
        Ok(PhpValue::Int(7))
    }
}

/// Every other port, logging what it's asked: errors as numbered live objects, `$_POST`, `$_COOKIE` and globals as
/// maps, mails, notices, registrations, locales, cookies and the post and link deletions.
struct Rest {
    users: Rc<MemoryUserRepository>,
    log: Log,
    current: Cell<i64>,
    cookie: RefCell<PhpValue>,
    errors: RefCell<Vec<Vec<(String, String, PhpValue)>>>,
    post: RefCell<Vec<(String, PhpValue)>>,
    cookies: RefCell<Vec<(String, PhpValue)>>,
    globals: RefCell<Vec<(String, HookValue)>>,
    types: RefCell<Vec<UserPostTypeFacts>>,
}

/// The index a fake `WP_Error` object holds.
fn error_index(error: &HookValue) -> Option<usize> {
    match from_hook_value(error).ok()? {
        PhpValue::Object { class, properties } if class == "WP_Error" => match properties.first() {
            Some((_, PhpValue::Int(i))) => Some(*i as usize),
            _ => None,
        },
        _ => None,
    }
}

impl Rest {
    fn error_codes(&self, error: &HookValue) -> Vec<String> {
        let Some(i) = error_index(error) else {
            return Vec::new();
        };
        self.errors.borrow()[i]
            .iter()
            .map(|(c, _, _)| c.clone())
            .collect()
    }
}

impl Mailer for Rest {
    fn mail(
        &self,
        to: &PhpValue,
        subject: &PhpValue,
        message: &PhpValue,
        _: &PhpValue,
    ) -> Result<HookValue, UserError> {
        self.log.borrow_mut().push(format!(
            "mail to={} subject={} message={}",
            text(to),
            text(subject),
            text(message)
        ));
        Ok(HookValue::Bool(true))
    }
}
impl Links for Rest {
    fn delete_link(&self, id: &PhpValue) -> Result<(), UserError> {
        self.log
            .borrow_mut()
            .push(format!("delete_link {}", text(id)));
        Ok(())
    }
}
impl UserPosts for Rest {
    fn post_types(&self) -> Result<Vec<UserPostTypeFacts>, UserError> {
        Ok(self.types.borrow().clone())
    }
    fn delete_post(&self, id: &PhpValue) -> Result<(), UserError> {
        self.log
            .borrow_mut()
            .push(format!("delete_post {}", text(id)));
        Ok(())
    }
}
impl CacheCleaners for Rest {
    fn clean_post_cache(&self, id: i64) -> Result<(), UserError> {
        self.log.borrow_mut().push(format!("clean_post_cache {id}"));
        Ok(())
    }
    fn clean_bookmark_cache(&self, id: i64) -> Result<(), UserError> {
        self.log
            .borrow_mut()
            .push(format!("clean_bookmark_cache {id}"));
        Ok(())
    }
}
impl Locales for Rest {
    fn switch_to_user_locale(&self, id: i64) -> Result<bool, UserError> {
        self.log
            .borrow_mut()
            .push(format!("switch_to_user_locale {id}"));
        Ok(true)
    }
    fn restore_previous_locale(&self) -> Result<(), UserError> {
        self.log.borrow_mut().push("restore_previous_locale".into());
        Ok(())
    }
    fn available_languages(&self) -> Result<PhpValue, UserError> {
        Ok(PhpValue::Array(vec![(PhpKey::Int(0), s("de_DE"))]))
    }
}
impl Urls for Rest {
    fn home_url(&self) -> Result<PhpValue, UserError> {
        Ok(s("http://example.org"))
    }
    fn self_admin_url(&self, path: &[u8]) -> Result<PhpValue, UserError> {
        Ok(s(&format!(
            "http://example.org/wp-admin/{}",
            String::from_utf8_lossy(path)
        )))
    }
    fn login_url(&self) -> Result<PhpValue, UserError> {
        Ok(s("http://example.org/wp-login.php"))
    }
    fn nonce_url(&self, url: &PhpValue, action: &[u8]) -> Result<PhpValue, UserError> {
        Ok(s(&format!(
            "{}&_wpnonce={}",
            text(url),
            String::from_utf8_lossy(action)
        )))
    }
}
impl ErrorObjects for Rest {
    fn new_error(&self) -> Result<HookValue, UserError> {
        let mut errors = self.errors.borrow_mut();
        errors.push(Vec::new());
        Ok(to_hook_value(&PhpValue::Object {
            class: "WP_Error".into(),
            properties: vec![(
                PhpKey::Str(b"i".to_vec()),
                PhpValue::Int(errors.len() as i64 - 1),
            )],
        }))
    }
    fn add(
        &self,
        error: &HookValue,
        code: &str,
        message: &PhpValue,
        data: &PhpValue,
    ) -> Result<(), UserError> {
        let Some(i) = error_index(error) else {
            return Err(UserError::Hook("not an error".into()));
        };
        self.errors.borrow_mut()[i].push((code.into(), text(message), data.clone()));
        Ok(())
    }
    fn has_errors(&self, error: &HookValue) -> Result<bool, UserError> {
        Ok(!self.error_codes(error).is_empty())
    }
    fn is_error(&self, value: &HookValue) -> Result<bool, UserError> {
        Ok(error_index(value).is_some())
    }
}
impl RequestValues for Rest {
    fn post(&self, key: &str) -> Result<Option<PhpValue>, UserError> {
        Ok(self
            .post
            .borrow()
            .iter()
            .find(|(k, _)| k == key)
            .map(|(_, v)| v.clone()))
    }
    fn set_post(&self, key: &str, value: &PhpValue) -> Result<(), UserError> {
        let mut post = self.post.borrow_mut();
        post.retain(|(k, _)| k != key);
        post.push((key.into(), value.clone()));
        Ok(())
    }
    fn cookie(&self, key: &str) -> Result<Option<PhpValue>, UserError> {
        Ok(self
            .cookies
            .borrow()
            .iter()
            .find(|(k, _)| k == key)
            .map(|(_, v)| v.clone()))
    }
    fn global(&self, name: &str) -> Result<HookValue, UserError> {
        Ok(self
            .globals
            .borrow()
            .iter()
            .find(|(k, _)| k == name)
            .map_or(HookValue::Null, |(_, v)| v.clone()))
    }
    fn set_global(&self, name: &str, value: &HookValue) -> Result<(), UserError> {
        let mut globals = self.globals.borrow_mut();
        globals.retain(|(k, _)| k != name);
        globals.push((name.into(), value.clone()));
        Ok(())
    }
}
impl AdminNotices for Rest {
    fn admin_notice(&self, message: &PhpValue, args: &PhpValue) -> Result<(), UserError> {
        self.log.borrow_mut().push(format!(
            "admin_notice {} type={}",
            text(message),
            get(args, "type").map(text).unwrap_or_default()
        ));
        Ok(())
    }
}
impl MetaRegistration for Rest {
    fn register_meta(
        &self,
        object_type: &str,
        key: &[u8],
        args: &PhpValue,
    ) -> Result<HookValue, UserError> {
        self.log.borrow_mut().push(format!(
            "register_meta {object_type} {} {args:?}",
            String::from_utf8_lossy(key)
        ));
        Ok(HookValue::Bool(true))
    }
}
impl AuthCookieRefresh for Rest {
    fn logged_in_cookie(&self) -> Result<PhpValue, UserError> {
        Ok(self.cookie.borrow().clone())
    }
    fn clear(&self) -> Result<(), UserError> {
        self.log.borrow_mut().push("clear_auth_cookie".into());
        Ok(())
    }
    fn set(&self, id: i64, remember: bool, token: &PhpValue) -> Result<(), UserError> {
        self.log
            .borrow_mut()
            .push(format!("set_auth_cookie {id} {remember} {}", text(token)));
        Ok(())
    }
}
impl NewUserNotification for Rest {
    fn notify(&self, id: &PhpValue, notify: &PhpValue) -> Result<(), UserError> {
        self.log.borrow_mut().push(format!(
            "wp_new_user_notification {} {}",
            text(id),
            text(notify)
        ));
        Ok(())
    }
}
impl CurrentUser for Rest {
    fn current(&self) -> Result<HookValue, UserError> {
        let id = self.current.get();
        Ok(to_hook_value(&match self
            .users
            .find_by(UserField::Id, id.to_string().as_bytes())?
        {
            Some(user) => user_object(&user),
            None => PhpValue::Object {
                class: "WP_User".into(),
                properties: vec![(PhpKey::Str(b"ID".to_vec()), PhpValue::Int(id))],
            },
        }))
    }
    fn id(&self) -> Result<i64, UserError> {
        Ok(self.current.get())
    }
    fn logged_in(&self) -> Result<bool, UserError> {
        Ok(self.current.get() != 0)
    }
    fn set(&self, _: &HookValue, _: &HookValue) -> Result<HookValue, UserError> {
        Ok(HookValue::Null)
    }
    fn can(&self, _: &PhpValue, _: &[HookValue]) -> Result<bool, UserError> {
        Ok(false)
    }
    fn can_for_site(
        &self,
        _: &HookValue,
        _: &PhpValue,
        _: &[HookValue],
    ) -> Result<bool, UserError> {
        Ok(false)
    }
}
impl UserQueryRoles for Rest {
    fn names(&self, _: &PhpValue) -> Result<PhpValue, UserError> {
        Ok(PhpValue::Array(Vec::new()))
    }
    fn roles_for_site(&self, _: u64) -> Result<PhpValue, UserError> {
        Ok(PhpValue::Array(Vec::new()))
    }
}
impl Constants for Rest {
    fn is_true(&self, _: &str) -> Result<bool, UserError> {
        Ok(false)
    }
}

/// A `wpdb` that logs each statement and answers each `SELECT` with the ids its table's map gives for the user.
#[derive(Default)]
struct ScriptWpdb {
    log: Log,
    columns: RefCell<Vec<(String, Vec<&'static str>)>>,
}
impl Wpdb for ScriptWpdb {
    fn query_statement(&self, _: speedyspec_data::Statement) -> Result<QueryOutcome, WpDbError> {
        unreachable!("the rules send text")
    }
    fn query_bytes(&self, sql: &[u8]) -> Result<QueryOutcome, WpDbError> {
        let sql = String::from_utf8_lossy(sql).into_owned();
        self.log.borrow_mut().push(format!("sql {sql}"));
        let ids = self
            .columns
            .borrow()
            .iter()
            .find(|(prefix, _)| sql.starts_with(prefix.as_str()))
            .map(|(_, ids)| ids.clone())
            .unwrap_or_default();
        Ok(QueryOutcome::Rows(Rc::new(
            ids.into_iter()
                .map(|id| speedyspec_wp_db_contracts::WpRow {
                    fields: vec![("id".into(), Some(id.as_bytes().to_vec()))],
                })
                .collect(),
        )))
    }
    fn prepare(&self, query: Option<&[u8]>, args: &[WpValue]) -> Option<Vec<u8>> {
        let mut out = String::from_utf8_lossy(query?).into_owned();
        for arg in args {
            let value = match arg {
                WpValue::Int(n) => n.to_string(),
                WpValue::Str(t) => format!("'{t}'"),
                other => format!("{other:?}"),
            };
            out = out.replacen(
                if matches!(arg, WpValue::Int(_)) {
                    "%d"
                } else {
                    "%s"
                },
                &value,
                1,
            );
        }
        Some(out.into_bytes())
    }
    fn process_fields(
        &self,
        _: &str,
        _: &[(String, WpValue)],
        _: Option<&[String]>,
    ) -> Result<Vec<Field>, WpDbError> {
        Ok(Vec::new())
    }
    fn insert(
        &self,
        _: &str,
        _: &[(String, WpValue)],
        _: Option<&[String]>,
    ) -> Result<u64, WpDbError> {
        Ok(0)
    }
    fn update(
        &self,
        table: &str,
        data: &[(String, WpValue)],
        conditions: &[(String, WpValue)],
        _: Option<&[String]>,
        _: Option<&[String]>,
    ) -> Result<u64, WpDbError> {
        self.log
            .borrow_mut()
            .push(format!("update {table} {data:?} where {conditions:?}"));
        Ok(1)
    }
    fn delete(
        &self,
        _: &str,
        _: &[(String, WpValue)],
        _: Option<&[String]>,
    ) -> Result<u64, WpDbError> {
        Ok(0)
    }
    fn insert_id(&self) -> u64 {
        0
    }
    fn suppress_errors(&self, s: bool) -> bool {
        s
    }
    fn charset(&self) -> String {
        "utf8mb4".into()
    }
    fn table_name(&self, name: &str) -> String {
        format!("wp_{name}")
    }
}

/// A `WP_User` as the fake steps hold it: the row's fields and `ID`.
fn user_object(user: &User) -> PhpValue {
    PhpValue::Object {
        class: "WP_User".into(),
        properties: vec![
            (PhpKey::Str(b"ID".to_vec()), PhpValue::Int(user.id.0)),
            (
                PhpKey::Str(b"user_login".to_vec()),
                PhpValue::Str(user.login.clone()),
            ),
            (
                PhpKey::Str(b"user_pass".to_vec()),
                PhpValue::Str(user.pass.expose().to_vec()),
            ),
            (
                PhpKey::Str(b"user_nicename".to_vec()),
                PhpValue::Str(user.nicename.clone()),
            ),
            (
                PhpKey::Str(b"user_email".to_vec()),
                PhpValue::Str(user.email.clone()),
            ),
            (
                PhpKey::Str(b"user_url".to_vec()),
                PhpValue::Str(user.url.clone()),
            ),
            (
                PhpKey::Str(b"user_registered".to_vec()),
                PhpValue::Str(user.registered.clone()),
            ),
            (
                PhpKey::Str(b"user_activation_key".to_vec()),
                PhpValue::Str(user.activation_key.expose().to_vec()),
            ),
            (
                PhpKey::Str(b"user_status".to_vec()),
                PhpValue::Str(user.status.to_string().into_bytes()),
            ),
            (
                PhpKey::Str(b"display_name".to_vec()),
                PhpValue::Str(user.display_name.clone()),
            ),
        ],
    }
}

/// The steps over the repository: objects are built from the row each time; `set_prop` overrides are kept by id.
struct Steps {
    users: Rc<MemoryUserRepository>,
    log: Log,
    contact: RefCell<PhpValue>,
    overrides: RefCell<Vec<(i64, String, PhpValue)>>,
}

impl Steps {
    fn id_of(user: &HookValue) -> i64 {
        from_hook_value(user)
            .ok()
            .and_then(|u| match get(&u, "ID") {
                Some(PhpValue::Int(i)) => Some(*i),
                _ => None,
            })
            .unwrap_or(0)
    }
}

impl UserWriteSteps for Steps {
    fn user_data(&self, id: i64) -> Result<Option<HookValue>, UserError> {
        Ok(self
            .users
            .find_by(UserField::Id, id.to_string().as_bytes())?
            .map(|u| to_hook_value(&user_object(&u))))
    }
    fn new_user(&self, id: i64) -> Result<HookValue, UserError> {
        Ok(self.user_data(id)?.unwrap_or_else(|| {
            to_hook_value(&PhpValue::Object {
                class: "WP_User".into(),
                properties: vec![(PhpKey::Str(b"ID".to_vec()), PhpValue::Int(0))],
            })
        }))
    }
    fn prop(&self, user: &HookValue, name: &str) -> Result<PhpValue, UserError> {
        let id = Self::id_of(user);
        if let Some((_, _, v)) = self
            .overrides
            .borrow()
            .iter()
            .rev()
            .find(|(i, n, _)| *i == id && n == name)
        {
            return Ok(v.clone());
        }
        let user = from_hook_value(user).map_err(|e| UserError::Hook(e.to_string()))?;
        Ok(get(&user, name).cloned().unwrap_or(PhpValue::Null))
    }
    fn set_prop(&self, user: &HookValue, name: &str, value: &PhpValue) -> Result<(), UserError> {
        self.overrides
            .borrow_mut()
            .push((Self::id_of(user), name.to_string(), value.clone()));
        Ok(())
    }
    fn exists(&self, user: &HookValue) -> Result<bool, UserError> {
        Ok(Self::id_of(user) != 0)
    }
    fn to_array(&self, user: &HookValue) -> Result<PhpValue, UserError> {
        let user = from_hook_value(user).map_err(|e| UserError::Hook(e.to_string()))?;
        match user {
            PhpValue::Object { properties, .. } => Ok(PhpValue::Array(properties)),
            other => Ok(other),
        }
    }
    fn set_role(&self, user: &HookValue, role: &PhpValue) -> Result<(), UserError> {
        self.log
            .borrow_mut()
            .push(format!("set_role {} {}", Self::id_of(user), text(role)));
        Ok(())
    }
    fn contact_methods(&self, _: &HookValue) -> Result<PhpValue, UserError> {
        Ok(self.contact.borrow().clone())
    }
    fn clean_user_cache(&self, user: &HookValue) -> Result<(), UserError> {
        let id = match from_hook_value(user) {
            Ok(PhpValue::Int(i)) => i,
            _ => Self::id_of(user),
        };
        self.log.borrow_mut().push(format!("clean_user_cache {id}"));
        Ok(())
    }
    fn remove_user_from_blog(&self, id: i64, site: u64) -> Result<HookValue, UserError> {
        self.log
            .borrow_mut()
            .push(format!("remove_user_from_blog {id} {site}"));
        Ok(HookValue::Bool(true))
    }
    fn roles(&self) -> Result<HookValue, UserError> {
        Ok(to_hook_value(&arr(vec![(
            "subscriber",
            arr(vec![("name", s("Subscriber"))]),
        )])))
    }
}

/// `get_user_by()` and `get_userdata()` over the repository, byte for byte.
struct Lookup(Rc<MemoryUserRepository>);
impl UserByField for Lookup {
    fn get_user_by(&self, field: &HookValue, value: &HookValue) -> Result<HookValue, UserError> {
        let field = match from_hook_value(field).map(|f| text(&f)).as_deref() {
            Ok("login") => UserField::Login,
            Ok("email") => UserField::Email,
            Ok("slug") => UserField::Slug,
            _ => UserField::Id,
        };
        let value = from_hook_value(value)
            .map(|v| speedyspec_php_serialize::semantics::to_php_string(&v))
            .unwrap_or_default();
        if value.is_empty() {
            // WP_User::get_data_by() answers false for an empty value.
            return Ok(HookValue::Bool(false));
        }
        Ok(match self.0.find_by(field, &value)? {
            Some(u) => to_hook_value(&user_object(&u)),
            None => HookValue::Bool(false),
        })
    }
}
impl UserById for Lookup {
    fn get_userdata(&self, id: &HookValue) -> Result<HookValue, UserError> {
        self.get_user_by(&HookValue::Str("id".into()), id)
    }
}

struct World {
    hooks: WpHookApi,
    cache: MapCache,
    meta: FakeMeta,
    users: Rc<MemoryUserRepository>,
    notices: Noted,
    sites: FakeSites,
    options: MapOptions,
    passwords: Hasher,
    rest: Rest,
    wpdb: ScriptWpdb,
    steps: Steps,
    lookup: Lookup,
    translations: Translations,
    log: Log,
}

fn world() -> World {
    let log: Log = Rc::default();
    let mut ed = sample_user(2, b"ed");
    ed.email = b"ed@example.org".to_vec();
    ed.pass = speedyspec_wp_users_contracts::Redacted::new(b"hash:old".to_vec());
    let mut taken = sample_user(3, b"taken");
    taken.nicename = b"newbie".to_vec();
    let users = Rc::new(MemoryUserRepository::new(vec![
        sample_user(1, b"admin"),
        ed,
        taken,
    ]));
    let options = MapOptions::default();
    for (name, value) in [
        ("default_role", "subscriber"),
        ("blogname", "Site &amp; Co"),
        ("admin_email", "admin@example.org"),
    ] {
        options.values.borrow_mut().insert(name.into(), s(value));
    }
    let w = World {
        hooks: WpHookApi::new(Rc::new(MemoryHookStore::new()), Rc::new(IgnoreDeprecations)),
        cache: MapCache::default(),
        meta: FakeMeta {
            rows: RefCell::default(),
            log: log.clone(),
        },
        users: users.clone(),
        notices: Noted::default(),
        sites: FakeSites::default(),
        options,
        passwords: Hasher { fails: false },
        rest: Rest {
            users: users.clone(),
            log: log.clone(),
            current: Cell::new(0),
            cookie: RefCell::new(PhpValue::Bool(false)),
            errors: RefCell::default(),
            post: RefCell::default(),
            cookies: RefCell::default(),
            globals: RefCell::default(),
            types: RefCell::default(),
        },
        wpdb: ScriptWpdb {
            log: log.clone(),
            columns: RefCell::default(),
        },
        steps: Steps {
            users: users.clone(),
            log: log.clone(),
            contact: RefCell::new(PhpValue::Array(Vec::new())),
            overrides: RefCell::default(),
        },
        lookup: Lookup(users),
        translations: Translations::default(),
        log,
    };
    for hook in [
        "pre_user_login",
        "pre_user_nicename",
        "pre_user_email",
        "pre_user_url",
        "pre_user_nickname",
        "pre_user_first_name",
        "pre_user_last_name",
        "pre_user_display_name",
        "pre_user_description",
        "illegal_user_logins",
        "wp_pre_insert_user_data",
        "insert_user_meta",
        "insert_custom_user_meta",
        "wp_set_password",
        "user_register",
        "profile_update",
        "make_spam_user",
        "make_ham_user",
        "send_password_change_email",
        "send_email_change_email",
        "password_change_email",
        "email_change_email",
        "auth_cookie_expiration",
        "wp_update_user",
        "username_exists",
        "email_exists",
        "validate_username",
    ] {
        let log = w.log.clone();
        let name = hook.to_string();
        w.hooks
            .add_filter(
                &HookName::from(hook),
                Callback::rust(&format!("log_{hook}"), move |args: &[HookValue]| {
                    let shown: Vec<String> = args
                        .iter()
                        .map(|a| from_hook_value(a).map(|v| text(&v)).unwrap_or_default())
                        .collect();
                    log.borrow_mut()
                        .push(format!("{name}({})", shown.join(", ")));
                    Ok(args.first().cloned().unwrap_or(HookValue::Null))
                }),
                &HookValue::Int(i64::MIN),
                4,
            )
            .unwrap();
    }
    w
}

impl World {
    fn ports(&self) -> UserWritingPorts<'_> {
        UserWritingPorts {
            read: UserReadPorts {
                hooks: &self.hooks,
                cache: &self.cache,
                meta: &self.meta,
                users: self.users.as_ref(),
                formatting: &Fmt,
                notices: &self.notices,
                translator: &self.translations,
                clock: &Clock,
                sites: &self.sites,
            },
            options: &self.options,
            wpdb: &self.wpdb,
            constants: &self.rest,
            by_field: &self.lookup,
            by_id: &self.lookup,
            passwords: &self.passwords,
            mailer: &self.rest,
            links: &self.rest,
            user_posts: &self.rest,
            cleaners: &self.rest,
            locales: &self.rest,
            urls: &self.rest,
            errors: &self.rest,
            request: &self.rest,
            admin_notices: &self.rest,
            registration: &self.rest,
            cookies: &self.rest,
            notifier: &self.rest,
            current: &self.rest,
            roles: &self.rest,
        }
    }

    fn filter(&self, hook: &str, answer: impl Fn(&[HookValue]) -> HookValue + 'static) {
        self.hooks
            .add_filter(
                &HookName::from(hook),
                Callback::rust(&format!("answer_{hook}"), move |args: &[HookValue]| {
                    Ok(answer(args))
                }),
                &HookValue::Int(10),
                4,
            )
            .unwrap();
    }

    fn insert(&self, data: PhpValue) -> Result<i64, UserWriteError> {
        insert_user(&data, &self.steps, &self.ports()).expect("no failure")
    }

    fn row(&self, id: i64) -> User {
        self.users
            .find_by(UserField::Id, id.to_string().as_bytes())
            .unwrap()
            .expect("the row")
    }

    fn logged(&self) -> Vec<String> {
        std::mem::take(&mut *self.log.borrow_mut())
    }
}

fn data(pairs: Vec<(&str, PhpValue)>) -> PhpValue {
    arr(pairs)
}

fn code(result: Result<i64, UserWriteError>) -> String {
    match result {
        Ok(id) => format!("ok {id}"),
        Err(e) => format!("{}: {}", e.code, e.message),
    }
}

#[test]
fn insert_order() {
    let w = world();
    *w.steps.contact.borrow_mut() = arr(vec![("im", s("IM"))]);
    let id = w
        .insert(data(vec![
            ("user_login", s("ann")),
            ("user_pass", s("pw")),
            ("user_email", s("ann@example.org")),
            ("meta_input", arr(vec![("custom", s("c"))])),
            ("im", s("handle")),
        ]))
        .unwrap();
    assert_eq!(id, 4);
    let log = w.logged();
    let expected = [
        "pre_user_login(ann)",
        "username_exists(, ann)",
        "illegal_user_logins(Array)",
        "pre_user_nicename(ann)",
        "pre_user_email(ann@example.org)",
        "email_exists(, ann@example.org)",
        "pre_user_url()",
        "pre_user_nickname(ann)",
        "pre_user_first_name()",
        "pre_user_last_name()",
        "pre_user_display_name(ann)",
        "pre_user_description()",
        "wp_pre_insert_user_data(Array, , , Array)",
        "wp_set_password(pw, 4, WP_User)",
        "insert_user_meta(Array, WP_User, , Array)",
        "insert_custom_user_meta(Array, WP_User, , Array)",
        "add_meta nickname=ann",
        "add_meta first_name=",
        "add_meta last_name=",
        "add_meta description=",
        "add_meta rich_editing=true",
        "add_meta syntax_highlighting=true",
        "add_meta infinite_scrolling=true",
        "add_meta comment_shortcuts=false",
        "add_meta admin_color=modern",
        "add_meta use_ssl=0",
        "add_meta show_admin_bar_front=true",
        "add_meta locale=",
        "add_meta custom=c",
        "update_meta im=handle",
        "set_role 4 subscriber",
        "clean_user_cache 4",
        "user_register(4, Array)",
    ];
    assert_eq!(log, expected, "{log:#?}");
    let row = w.row(4);
    assert_eq!(row.pass.expose(), b"hash:pw");
    assert_eq!(row.registered, b"2026-01-01 00:00:00");
    assert_eq!(row.nicename, b"ann");
    assert_eq!(row.display_name, b"ann");
}

#[test]
fn insert_errors() {
    let w = world();
    let cases = [
        (
            data(vec![("user_login", s("")), ("user_pass", s("p"))]),
            "empty_user_login: Cannot create a user with an empty login name.",
        ),
        (
            data(vec![
                ("user_login", s(&"a".repeat(61))),
                ("user_pass", s("p")),
            ]),
            "user_login_too_long: Username may not be longer than 60 characters.",
        ),
        (
            data(vec![("user_login", s("ed")), ("user_pass", s("p"))]),
            "existing_user_login: Sorry, that username already exists!",
        ),
        (
            data(vec![
                ("user_login", s("new")),
                ("user_pass", s("p")),
                ("user_email", s("ed@example.org")),
            ]),
            "existing_user_email: Sorry, that email address is already used!",
        ),
        (
            data(vec![
                ("user_login", s("new")),
                ("user_pass", s("p")),
                ("user_nicename", s("!!!")),
            ]),
            "empty_user_nicename: Cannot create a user with an empty nicename.",
        ),
        (
            data(vec![
                ("user_login", s("new")),
                ("user_pass", s("p")),
                ("user_nicename", s(&"n".repeat(51))),
            ]),
            "user_nicename_too_long: Nicename may not be longer than 50 characters.",
        ),
        (
            data(vec![
                ("user_login", s("new")),
                ("user_pass", s("p")),
                ("user_url", s(&"u".repeat(101))),
            ]),
            "user_url_too_long: User URL may not be longer than 100 characters.",
        ),
        (
            data(vec![
                ("user_login", s("new")),
                ("user_pass", s("p")),
                ("spam", PhpValue::Bool(true)),
            ]),
            "no_spam: Sorry, marking a user as spam is only supported on Multisite.",
        ),
        (
            data(vec![("ID", PhpValue::Int(99)), ("user_login", s("x"))]),
            "invalid_user_id: Invalid user ID.",
        ),
    ];
    for (input, expected) in cases {
        assert_eq!(code(w.insert(input)), expected);
    }
    w.filter("illegal_user_logins", |_| {
        to_hook_value(&PhpValue::Array(vec![(PhpKey::Int(0), s("BAD"))]))
    });
    assert_eq!(
        code(w.insert(data(vec![("user_login", s("bad")), ("user_pass", s("p"))]))),
        "invalid_username: Sorry, that username is not allowed."
    );
    w.filter("wp_pre_insert_user_data", |_| HookValue::Bool(false));
    assert_eq!(
        code(w.insert(data(vec![("user_login", s("fine")), ("user_pass", s("p"))]))),
        "empty_data: Not enough data to create this user."
    );
    assert_eq!(
        w.users.find_many(&[UserId(4)]).unwrap().len(),
        0,
        "nothing written"
    );
    assert!(w.meta.rows.borrow().is_empty());
}

#[test]
fn empty_password_warns() {
    let w = world();
    let id = w.insert(data(vec![("user_login", s("nopass"))])).unwrap();
    assert_eq!(
        w.notices.0.borrow().as_slice(),
        [
            "trigger_error wp_insert_user 512: The user_pass field is required when creating a new user. The user will need to reset their password before logging in."
        ]
    );
    assert_eq!(w.row(id).pass.expose(), b"hash:");
}

#[test]
fn slashes_round_trip() {
    assert_eq!(wp_slash(&s("O'B \\ \"q\"")), s("O\\'B \\\\ \\\"q\\\""));
    assert_eq!(wp_unslash(&s("O\\'B \\\\ x")), s("O'B \\ x"));
    assert_eq!(
        add_magic_quotes(&arr(vec![
            ("a", s("it's")),
            ("n", PhpValue::Int(1)),
            ("l", arr(vec![("b", s("\\"))]))
        ])),
        arr(vec![
            ("a", s("it\\'s")),
            ("n", PhpValue::Int(1)),
            ("l", arr(vec![("b", s("\\\\"))]))
        ])
    );
    let w = world();
    let id = w
        .insert(data(vec![
            ("user_login", s("o\\'login")),
            ("user_pass", s("p")),
            ("display_name", s("O\\'Brien \\\\ x")),
            ("user_url", s("https://example.org/a\\'b")),
        ]))
        .unwrap();
    let row = w.row(id);
    assert_eq!(row.display_name, b"O'Brien \\ x", "unslashed");
    assert_eq!(row.url, b"https://example.org/a'b");
    assert_eq!(
        row.login, b"ologin",
        "the login is sanitized, never unslashed"
    );
    let id = create_user(
        &s("o'neil"),
        &s("pw"),
        &s("o'neil@example.org"),
        &w.steps,
        &w.ports(),
    )
    .unwrap()
    .unwrap();
    assert_eq!(w.row(id).email, b"o'neil@example.org");
    w.logged();
    update_user(
        &data(vec![("ID", PhpValue::Int(2)), ("display_name", s("Ed"))]),
        &w.steps,
        &w.ports(),
    )
    .unwrap()
    .unwrap();
    let log = w.logged();
    let profile = log
        .iter()
        .find(|l| l.starts_with("profile_update"))
        .expect("profile_update");
    assert!(profile.starts_with("profile_update(2, "), "{profile}");
    assert_eq!(
        text(
            &w.steps
                .prop(&to_hook_value(&user_object(&w.row(2))), "user_email")
                .unwrap()
        ),
        "ed@example.org"
    );
}

#[test]
fn lengths_count_characters() {
    assert_eq!(mb_len("é".repeat(60).as_bytes()), 60);
    assert_eq!(mb_len(b"\xff\xfe a"), 4);
    assert_eq!(mb_prefix("ééé".as_bytes(), 2), "éé".as_bytes());
    assert_eq!(mb_prefix(b"\xffab", 2), b"\xffa");
    let w = world();
    w.filter("pre_user_login", |_| HookValue::Str("é".repeat(60)));
    assert!(
        w.insert(data(vec![
            ("user_login", s("x")),
            ("user_pass", s("p")),
            ("user_nicename", s("multi"))
        ]))
        .is_ok()
    );
    let w = world();
    w.filter("pre_user_login", |_| HookValue::Str("é".repeat(61)));
    assert_eq!(
        code(w.insert(data(vec![("user_login", s("x")), ("user_pass", s("p"))]))),
        "user_login_too_long: Username may not be longer than 60 characters."
    );
    let w = world();
    let id = w
        .insert(data(vec![
            ("user_login", s("newbie")),
            ("user_pass", s("p")),
        ]))
        .unwrap();
    assert_eq!(w.row(id).nicename, b"newbie-2");
    let id = w
        .insert(data(vec![
            ("user_login", s("x1")),
            ("user_pass", s("p")),
            ("user_nicename", s("newbie")),
        ]))
        .unwrap();
    assert_eq!(
        w.row(id).nicename,
        b"newbie-3",
        "newbie-2 is taken by another login"
    );
    let fifty = "m".repeat(50);
    let id = w
        .insert(data(vec![
            ("user_login", s("x2")),
            ("user_pass", s("p")),
            ("user_nicename", s(&fifty)),
        ]))
        .unwrap();
    assert_eq!(w.row(id).nicename, fifty.as_bytes());
    let id = w
        .insert(data(vec![
            ("user_login", s("x3")),
            ("user_pass", s("p")),
            ("user_nicename", s(&fifty)),
        ]))
        .unwrap();
    assert_eq!(
        w.row(id).nicename,
        format!("{}-2", "m".repeat(48)).as_bytes()
    );
    assert!(
        w.insert(data(vec![
            ("user_login", s("x4")),
            ("user_pass", s("p")),
            ("user_url", s(&"u".repeat(100)))
        ]))
        .is_ok()
    );
}

#[test]
fn filters_answer_odd_types() {
    let w = world();
    w.filter("pre_user_login", |_| HookValue::Null);
    assert_eq!(
        code(w.insert(data(vec![("user_login", s("x")), ("user_pass", s("p"))]))),
        "empty_user_login: Cannot create a user with an empty login name."
    );
    let w = world();
    w.filter("pre_user_login", |_| HookValue::Int(123));
    let id = w
        .insert(data(vec![("user_login", s("x")), ("user_pass", s("p"))]))
        .unwrap();
    assert_eq!(w.row(id).login, b"123");
    let w = world();
    w.filter("illegal_user_logins", |_| HookValue::Str("Blocked".into()));
    assert!(
        w.insert(data(vec![
            ("user_login", s("blocked")),
            ("user_pass", s("p"))
        ]))
        .is_err()
    );
    let w = world();
    w.filter("insert_custom_user_meta", |_| {
        to_hook_value(&PhpValue::Array(vec![
            (PhpKey::Int(5), s("five")),
            (PhpKey::Str(b"k".to_vec()), s("v")),
        ]))
    });
    w.insert(data(vec![("user_login", s("meta")), ("user_pass", s("p"))]))
        .unwrap();
    let log = w.logged();
    assert!(
        log.contains(&"add_meta 0=five".to_string()),
        "renumbered by array_merge(): {log:?}"
    );
    assert!(log.contains(&"add_meta k=v".to_string()));
    let w = world();
    w.filter("username_exists", |_| HookValue::Str("yes".into()));
    assert_eq!(
        username_exists(&s("nobody"), &w.steps, &w.ports()).unwrap(),
        HookValue::Str("yes".into())
    );
    assert_eq!(
        code(w.insert(data(vec![
            ("user_login", s("nobody")),
            ("user_pass", s("p"))
        ]))),
        "existing_user_login: Sorry, that username already exists!"
    );
}

#[test]
fn update_edges() {
    let w = world();
    // The stored hash passed back hashes nothing and sends nothing.
    update_user(
        &data(vec![("ID", PhpValue::Int(2)), ("user_pass", s("hash:old"))]),
        &w.steps,
        &w.ports(),
    )
    .unwrap()
    .unwrap();
    let log = w.logged();
    assert!(
        !log.iter()
            .any(|l| l.starts_with("wp_set_password") || l.starts_with("mail")),
        "{log:?}"
    );
    assert_eq!(w.row(2).pass.expose(), b"hash:old");
    // An email differing only in case skips existing_user_email but clears the key and mails.
    let w = world();
    update_user(
        &data(vec![
            ("ID", PhpValue::Int(2)),
            ("user_email", s("ED@example.org")),
        ]),
        &w.steps,
        &w.ports(),
    )
    .unwrap()
    .unwrap();
    assert_eq!(w.row(2).email, b"ED@example.org");
    assert!(
        w.logged()
            .iter()
            .any(|l| l.starts_with("mail to=ed@example.org subject=[Site & Co] Email Changed"))
    );
    // The current user's password: the cookie is set again with the old token, remembered when it outlives the default.
    let w = world();
    w.rest.current.set(2);
    *w.rest.cookie.borrow_mut() = arr(vec![
        ("expiration", s(&(1767225600 + 14 * 86400).to_string())),
        ("token", s("tok")),
    ]);
    update_user(
        &data(vec![("ID", PhpValue::Int(2)), ("user_pass", s("new"))]),
        &w.steps,
        &w.ports(),
    )
    .unwrap()
    .unwrap();
    let log = w.logged();
    let tail: Vec<&String> = log
        .iter()
        .filter(|l| l.contains("auth_cookie") || l.starts_with("wp_update_user"))
        .collect();
    assert_eq!(
        tail,
        [
            "auth_cookie_expiration(172800, 2, )",
            "clear_auth_cookie",
            "set_auth_cookie 2 true tok",
            "wp_update_user(2, Array, Array)"
        ]
    );
    // Another user's password: no cookie.
    let w = world();
    w.rest.current.set(1);
    update_user(
        &data(vec![("ID", PhpValue::Int(2)), ("user_pass", s("new"))]),
        &w.steps,
        &w.ports(),
    )
    .unwrap()
    .unwrap();
    assert!(!w.logged().iter().any(|l| l.contains("cookie")));
    // No id, or a missing one.
    let w = world();
    assert_eq!(
        code(update_user(&data(vec![("display_name", s("x"))]), &w.steps, &w.ports()).unwrap()),
        "invalid_user_id: Invalid user ID."
    );
    assert_eq!(
        code(update_user(&data(vec![("ID", PhpValue::Int(99))]), &w.steps, &w.ports()).unwrap()),
        "invalid_user_id: Invalid user ID."
    );
}

#[test]
fn update_mails() {
    let w = world();
    update_user(
        &data(vec![
            ("ID", PhpValue::Int(2)),
            ("user_pass", s("new")),
            ("user_email", s("new@example.org")),
        ]),
        &w.steps,
        &w.ports(),
    )
    .unwrap()
    .unwrap();
    let log = w.logged();
    let mails: Vec<&String> = log
        .iter()
        .filter(|l| l.starts_with("mail") || l.starts_with("switch_to") || l.starts_with("restore"))
        .collect();
    assert_eq!(mails.len(), 4, "{mails:#?}");
    assert_eq!(mails[0], "switch_to_user_locale 2");
    assert_eq!(
        mails[1],
        "mail to=ed@example.org subject=[Site & Co] Password Changed message=Hi ed,\n\nThis notice confirms that your password was changed on Site & Co.\n\nIf you did not change your password, please contact the Site Administrator at\nadmin@example.org\n\nThis email has been sent to ed@example.org\n\nRegards,\nAll at Site & Co\nhttp://example.org"
    );
    assert_eq!(
        mails[2],
        "mail to=ed@example.org subject=[Site & Co] Email Changed message=Hi ed,\n\nThis notice confirms that your email address on Site & Co was changed to new@example.org.\n\nIf you did not change your email, please contact the Site Administrator at\nadmin@example.org\n\nThis email has been sent to ed@example.org\n\nRegards,\nAll at Site & Co\nhttp://example.org"
    );
    assert_eq!(mails[3], "restore_previous_locale");
}

#[test]
fn set_password_action() {
    let w = world();
    set_password(&s("plain"), &PhpValue::Int(2), &w.steps, &w.ports()).unwrap();
    let log = w.logged();
    assert_eq!(
        log,
        ["clean_user_cache 2", "wp_set_password(plain, 2, WP_User)"]
    );
    let row = w.row(2);
    assert_eq!(row.pass.expose(), b"hash:plain");
    assert_eq!(row.activation_key.expose(), b"");
    let seen: Rc<RefCell<Vec<PhpValue>>> = Rc::default();
    let keep = seen.clone();
    w.hooks
        .add_filter(
            &HookName::from("wp_set_password"),
            Callback::rust("old", move |args: &[HookValue]| {
                keep.borrow_mut().push(from_hook_value(&args[2]).unwrap());
                Ok(HookValue::Null)
            }),
            &HookValue::Int(10),
            3,
        )
        .unwrap();
    set_password(&s("again"), &PhpValue::Int(2), &w.steps, &w.ports()).unwrap();
    assert_eq!(
        get(&seen.borrow()[0], "user_pass"),
        Some(&s("hash:plain")),
        "the user as it was before"
    );
}

#[test]
fn hashing_fails_closed() {
    let mut w = world();
    w.passwords = Hasher { fails: true };
    assert!(
        insert_user(
            &data(vec![("user_login", s("x")), ("user_pass", s("p"))]),
            &w.steps,
            &w.ports()
        )
        .is_err()
    );
    assert!(w.logged().is_empty(), "nothing ran");
    assert_eq!(w.users.find_many(&[UserId(4)]).unwrap().len(), 0);
    assert!(set_password(&s("p"), &PhpValue::Int(2), &w.steps, &w.ports()).is_err());
    assert_eq!(w.row(2).pass.expose(), b"hash:old");
    assert!(
        update_user(
            &data(vec![("ID", PhpValue::Int(2)), ("user_pass", s("n"))]),
            &w.steps,
            &w.ports()
        )
        .is_err()
    );
}

#[test]
fn exists_and_validate() {
    let w = world();
    assert_eq!(
        validate_username(&PhpValue::Int(5), &w.ports()).unwrap(),
        HookValue::Bool(false)
    );
    assert_eq!(
        validate_username(&s("ed"), &w.ports()).unwrap(),
        HookValue::Bool(true)
    );
    assert_eq!(
        validate_username(&s("bad!"), &w.ports()).unwrap(),
        HookValue::Bool(false)
    );
    assert_eq!(
        validate_username(&s(""), &w.ports()).unwrap(),
        HookValue::Bool(false)
    );
    assert_eq!(
        username_exists(&s("ed"), &w.steps, &w.ports()).unwrap(),
        HookValue::Int(2)
    );
    assert_eq!(
        username_exists(&s("nobody"), &w.steps, &w.ports()).unwrap(),
        HookValue::Bool(false)
    );
    assert_eq!(
        email_exists(&s("ed@example.org"), &w.steps, &w.ports()).unwrap(),
        HookValue::Int(2)
    );
    let keys = additional_user_keys(&to_hook_value(&user_object(&w.row(2))), &w.steps).unwrap();
    assert_eq!(text(&keys), "Array");
    let _ = HookError::message("unused");
}

fn delete_world() -> World {
    let w = world();
    w.wpdb.columns.borrow_mut().extend([
        (
            "SELECT ID FROM wp_posts WHERE post_author = 2 AND".to_string(),
            vec!["10", "11"],
        ),
        (
            "SELECT ID FROM wp_posts WHERE post_author = 2".to_string(),
            vec!["10", "11", "12"],
        ),
        ("SELECT link_id FROM wp_links".to_string(), vec!["7"]),
        (
            "SELECT umeta_id FROM wp_usermeta".to_string(),
            vec!["30", "31"],
        ),
    ]);
    *w.rest.types.borrow_mut() = vec![
        UserPostTypeFacts {
            name: b"post".to_vec(),
            delete_with_user: PhpValue::Null,
            supports_author: true,
        },
        UserPostTypeFacts {
            name: b"wp_block".to_vec(),
            delete_with_user: PhpValue::Bool(false),
            supports_author: true,
        },
        UserPostTypeFacts {
            name: b"with_user".to_vec(),
            delete_with_user: PhpValue::Bool(true),
            supports_author: false,
        },
        UserPostTypeFacts {
            name: b"no_author".to_vec(),
            delete_with_user: PhpValue::Null,
            supports_author: false,
        },
    ];
    for hook in [
        "delete_user",
        "post_types_to_delete_with_user",
        "deleted_user",
    ] {
        let log = w.log.clone();
        w.hooks
            .add_filter(
                &HookName::from(hook),
                Callback::rust(&format!("log_{hook}"), move |args: &[HookValue]| {
                    let shown: Vec<String> = args
                        .iter()
                        .map(|a| {
                            from_hook_value(a)
                                .map(|v| format!("{v:?}"))
                                .unwrap_or_default()
                        })
                        .collect();
                    log.borrow_mut()
                        .push(format!("{hook}({})", shown.join(", ")));
                    Ok(args.first().cloned().unwrap_or(HookValue::Null))
                }),
                &HookValue::Int(i64::MIN),
                3,
            )
            .unwrap();
    }
    w
}

#[test]
fn delete_inputs() {
    let w = delete_world();
    for id in [
        s("2abc"),
        PhpValue::Bool(true),
        PhpValue::Object {
            class: "stdClass".into(),
            properties: Vec::new(),
        },
        PhpValue::Int(99),
    ] {
        assert!(
            !delete_user(&id, &PhpValue::Null, &w.steps, &w.ports()).unwrap(),
            "{id:?}"
        );
    }
    assert!(w.logged().is_empty());
    assert!(delete_user(&s("2"), &s("novalue"), &w.steps, &w.ports()).unwrap());
    assert!(w.logged()[0].starts_with("delete_user(Int(2), Null,"));
    let w = delete_world();
    assert!(delete_user(&PhpValue::Int(2), &s("0"), &w.steps, &w.ports()).unwrap());
    let log = w.logged();
    assert!(log[0].starts_with("delete_user(Int(2), Int(0),"), "{log:?}");
    assert!(
        log.contains(
            &"update wp_posts [(\"post_author\", Int(0))] where [(\"post_author\", Int(2))]"
                .to_string()
        ),
        "{log:?}"
    );
    let w = delete_world();
    w.filter("post_types_to_delete_with_user", |_| {
        to_hook_value(&PhpValue::Array(vec![(PhpKey::Int(0), s("po'st"))]))
    });
    delete_user(&PhpValue::Int(2), &PhpValue::Null, &w.steps, &w.ports()).unwrap();
    assert!(w.logged().iter().any(
        |l| l == "sql SELECT ID FROM wp_posts WHERE post_author = 2 AND post_type IN ('po'st')"
    ));
}

#[test]
fn delete_order() {
    let w = delete_world();
    assert!(delete_user(&PhpValue::Int(2), &PhpValue::Null, &w.steps, &w.ports()).unwrap());
    let log = w.logged();
    let expected = [
        "delete_user(Int(2), Null, Object { class: \"WP_User\"",
        "post_types_to_delete_with_user(Array([(Int(0), Str([112, 111, 115, 116])), (Int(1), Str([119, 105, 116, 104, 95, 117, 115, 101, 114]))]), Int(2))",
        "sql SELECT ID FROM wp_posts WHERE post_author = 2 AND post_type IN ('post', 'with_user')",
        "delete_post 10",
        "delete_post 11",
        "sql SELECT link_id FROM wp_links WHERE link_owner = 2",
        "delete_link 7",
        "sql SELECT umeta_id FROM wp_usermeta WHERE user_id = 2",
        "clean_user_cache 2",
        "deleted_user(Int(2), Null, Object { class: \"WP_User\"",
    ];
    assert_eq!(log.len(), expected.len(), "{log:#?}");
    for (got, want) in log.iter().zip(expected) {
        assert!(got.starts_with(want), "{got} / {want}");
    }
    assert!(
        w.users.find_by(UserField::Id, b"2").unwrap().is_none(),
        "the row is deleted"
    );
    let mut w = delete_world();
    w.sites = FakeSites {
        multisite: true,
        ..FakeSites::default()
    };
    assert!(delete_user(&PhpValue::Int(2), &PhpValue::Int(1), &w.steps, &w.ports()).unwrap());
    let log = w.logged();
    assert!(
        log.iter().any(|l| l == "remove_user_from_blog 2 1"),
        "{log:?}"
    );
    assert!(!log.iter().any(|l| l.contains("wp_usermeta")), "{log:?}");
    assert!(
        w.users.find_by(UserField::Id, b"2").unwrap().is_some(),
        "multisite keeps the row"
    );
    assert!(
        log.iter().any(|l| l == "clean_post_cache 12")
            && log.iter().any(|l| l == "clean_bookmark_cache 7"),
        "{log:?}"
    );
}

fn codes(w: &World, answer: &HookValue) -> Vec<String> {
    w.rest.error_codes(answer)
}

#[test]
fn register_errors() {
    let w = world();
    let answer = register_new_user(&s(""), &s("bad"), &w.steps, &w.ports()).unwrap();
    assert_eq!(codes(&w, &answer), ["empty_username", "invalid_email"]);
    let answer = register_new_user(&s("ed"), &s("ed@example.org"), &w.steps, &w.ports()).unwrap();
    assert_eq!(codes(&w, &answer), ["username_exists", "email_exists"]);
    let answer = register_new_user(&s("Bad Name!"), &s(""), &w.steps, &w.ports()).unwrap();
    assert_eq!(codes(&w, &answer), ["invalid_username", "empty_email"]);
    let errors = w.rest.errors.borrow();
    assert_eq!(
        errors[1][1].1,
        "<strong>Error:</strong> This email address is already registered. <a href=\"http://example.org/wp-login.php\">Log in</a> with this address or choose another one."
    );
    drop(errors);
    let w = world();
    let rest = Rc::new(());
    let _ = rest;
    w.hooks
        .add_filter(
            &HookName::from("registration_errors"),
            Callback::rust("adds", |args: &[HookValue]| Ok(args[0].clone())),
            &HookValue::Int(10),
            3,
        )
        .unwrap();
    let answer =
        register_new_user(&s("newone"), &s("n@example.org"), &w.steps, &w.ports()).unwrap();
    assert_eq!(answer, HookValue::Int(4));
    let log = w.logged();
    assert!(
        log.contains(&"update_meta default_password_nag=1".to_string()),
        "{log:?}"
    );
    let w = world();
    w.rest
        .cookies
        .borrow_mut()
        .push(("wp_lang".into(), s("de_DE")));
    let answer = register_new_user(&s("lang"), &s("l@example.org"), &w.steps, &w.ports()).unwrap();
    assert_eq!(answer, HookValue::Int(4));
    assert!(w.logged().contains(&"update_meta locale=de_DE".to_string()));
    let w = world();
    w.rest
        .cookies
        .borrow_mut()
        .push(("wp_lang".into(), s("fr_FR")));
    register_new_user(&s("lang"), &s("l@example.org"), &w.steps, &w.ports()).unwrap();
    assert!(
        !w.logged()
            .iter()
            .any(|l| l.starts_with("update_meta locale"))
    );
}

#[test]
fn profile_email() {
    let w = world();
    w.rest.current.set(2);
    w.rest.set_post("email", &s("x@example.org")).unwrap();
    assert_eq!(
        send_confirmation_on_profile_email(&PhpValue::Int(1), &w.steps, &w.ports()).unwrap(),
        PhpValue::Bool(false)
    );
    assert_eq!(
        send_confirmation_on_profile_email(&s("2"), &w.steps, &w.ports()).unwrap(),
        PhpValue::Null
    );
    let log = w.logged();
    assert!(
        log.iter().any(|l| l.starts_with("update_meta _new_email=")),
        "{log:?}"
    );
    let mail = log.iter().find(|l| l.starts_with("mail")).expect("a mail");
    assert!(mail.starts_with("mail to=x@example.org subject=[Site & Co] Email Change Request message=Howdy ed,\n\nYou recently requested"), "{mail}");
    assert!(
        mail.contains("http://example.org/wp-admin/profile.php?newuseremail="),
        "{mail}"
    );
    assert_eq!(w.rest.post("email").unwrap(), Some(s("ed@example.org")));
    w.rest.set_post("email", &s("not-an-email")).unwrap();
    send_confirmation_on_profile_email(&PhpValue::Int(2), &w.steps, &w.ports()).unwrap();
    assert_eq!(w.rest.post("email").unwrap(), Some(s("ed@example.org")));
    let errors = w.rest.global("errors").unwrap();
    assert_eq!(codes(&w, &errors), ["user_email"]);
    w.rest.set_post("email", &s("admin@example.org")).unwrap();
    send_confirmation_on_profile_email(&PhpValue::Int(2), &w.steps, &w.ports()).unwrap();
    assert!(w.logged().contains(&"delete_meta _new_email".to_string()));
    assert_eq!(codes(&w, &errors), ["user_email", "user_email"]);
}

#[test]
fn admin_notice() {
    let w = world();
    w.rest.current.set(2);
    w.meta
        .add(
            &MetaType::new("user").unwrap(),
            ObjectId(2),
            &MetaKey::new(b"_new_email".to_vec()),
            arr(vec![("hash", s("h")), ("newemail", s("new@example.org"))]),
            false,
        )
        .unwrap();
    w.logged();
    w.rest
        .set_global("pagenow", &HookValue::Str("index.php".into()))
        .unwrap();
    new_user_email_admin_notice(&w.ports()).unwrap();
    assert!(w.logged().is_empty());
    w.rest
        .set_global("pagenow", &HookValue::Str("profile.php".into()))
        .unwrap();
    new_user_email_admin_notice(&w.ports()).unwrap();
    assert_eq!(
        w.logged(),
        [
            "admin_notice Your email address has not been updated yet. Please check your inbox at <code>new@example.org</code> for a confirmation email. <a href=\"http://example.org/wp-admin/profile.php?dismiss=2_new_email&_wpnonce=dismiss-2_new_email\">Cancel request</a> type=info"
        ]
    );
}

#[test]
fn persisted_preferences_args() {
    let w = world();
    register_persisted_preferences_meta(&w.ports()).unwrap();
    let log = w.logged();
    assert_eq!(log.len(), 1);
    assert!(
        log[0].starts_with(
            "register_meta user wp_persisted_preferences Array([(Str([116, 121, 112, 101])"
        ),
        "{}",
        log[0]
    );
    assert!(
        log[0].contains("_modified")
            || log[0].contains("[95, 109, 111, 100, 105, 102, 105, 101, 100]")
    );
    let w = world();
    send_new_user_notifications(&PhpValue::Int(2), &s("admin"), &w.ports()).unwrap();
    assert_eq!(w.logged(), ["wp_new_user_notification 2 admin"]);
    let roles = editable_roles(&w.steps, &w.ports()).unwrap();
    assert_eq!(
        roles,
        to_hook_value(&arr(vec![(
            "subscriber",
            arr(vec![("name", s("Subscriber"))])
        )]))
    );
}

#[test]
fn sprintf_formats_like_php() {
    let f = |format: &str, args: &[&str]| {
        let args: Vec<&[u8]> = args.iter().map(|a| a.as_bytes()).collect();
        sprintf(format.as_bytes(), &args).map(|out| String::from_utf8(out).unwrap())
    };
    assert_eq!(f("[%s] Changed", &["Site"]).unwrap(), "[Site] Changed");
    assert_eq!(f("%s and %s", &["a", "b"]).unwrap(), "a and b");
    assert_eq!(f("[%1$s] Changed", &["Site"]).unwrap(), "[Site] Changed");
    assert_eq!(f("%2$s, %1$s", &["Ann", "Lee"]).unwrap(), "Lee, Ann");
    assert_eq!(f("%1$s %1$s", &["x"]).unwrap(), "x x");
    assert_eq!(f("100%% of %s", &["it"]).unwrap(), "100% of it");
    assert_eq!(
        f("no placeholders", &["unused"]).unwrap(),
        "no placeholders"
    );
    assert_eq!(
        f("%s says %s", &["%s", "%1$s"]).unwrap(),
        "%s says %1$s",
        "arguments aren't re-read"
    );
    let thrown = |format: &str, args: &[&str]| match f(format, args) {
        Err(UserError::Thrown { class, message }) => format!("{class}: {message}"),
        other => panic!("{other:?}"),
    };
    assert_eq!(
        thrown("%s and %s", &["a"]),
        "ArgumentCountError: 3 arguments are required, 2 given"
    );
    assert_eq!(
        thrown("[%2$s]", &["a"]),
        "ArgumentCountError: 3 arguments are required, 2 given"
    );
    assert_eq!(
        thrown("%s", &[]),
        "ArgumentCountError: 2 arguments are required, 1 given"
    );
}

#[test]
fn translated_formats() {
    let w = world();
    w.translations.0.borrow_mut().extend([
        (
            "[%s] Password Changed".to_string(),
            "[%1$s] Passwort ge\u{e4}ndert (100%%)".to_string(),
        ),
        ("%1$s %2$s".to_string(), "%2$s, %1$s".to_string()),
    ]);
    update_user(
        &data(vec![("ID", PhpValue::Int(2)), ("user_pass", s("new"))]),
        &w.steps,
        &w.ports(),
    )
    .unwrap()
    .unwrap();
    let log = w.logged();
    let mail = log.iter().find(|l| l.starts_with("mail")).unwrap();
    assert!(
        mail.starts_with(
            "mail to=ed@example.org subject=[Site & Co] Passwort ge\u{e4}ndert (100%) message="
        ),
        "{mail}"
    );
    let id = w
        .insert(data(vec![
            ("user_login", s("ann")),
            ("user_pass", s("pw")),
            ("first_name", s("Ann")),
            ("last_name", s("Lee")),
        ]))
        .unwrap();
    assert_eq!(w.row(id).display_name, b"Lee, Ann");
}

//! The session tokens (class-wp-session-tokens.php L15-L290 and class-wp-user-meta-session-tokens.php L17-L130,
//! WordPress 7.2-RC2) over the real Hook API and fakes of the user meta, the clock, `$_SERVER` and
//! `wp_generate_password()`: a new session's shape and key order, the purge on read, the verifier, the token and the
//! meta row an empty set deletes.
//!
//! Then the auth cookies (pluggable.php L788-L1253) and the cookie constants (default-constants.php L243-L341,
//! ms-default-constants.php L52-L91) over the same world, with fakes of the constants, the options, the sites, the
//! users, `wp_hash()` and `setcookie()`: the cookie's bytes against PHP's own `hash_hmac()`, the parse shapes, every
//! validation edge with its hook, the `setcookie()` calls of setting and clearing, the constants of a single site and
//! a network, and the `Set-Cookie` line.
//!
//! No assertion message, and nothing a failure prints, holds a token, a cookie value or an HMAC: they are compared
//! with `assert!` and a plain message. The keys are fixed test values (`test_salt()`), never real ones.

mod support;

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::{Rc, Weak};

use speedyspec_php_serialize::{PhpKey, PhpValue, from_hook_value, serialize, to_hook_value};
use speedyspec_wp_hooks::{IgnoreDeprecations, WpHookApi};
use speedyspec_wp_hooks_contracts::{Callback, HookName, HookValue};
use speedyspec_wp_hooks_memory::MemoryHookStore;
use speedyspec_wp_meta_contracts::{
    MetaId, MetaKey, MetaType, Metadata, MetadataError, ObjectId, UpdateOutcome,
};
use speedyspec_wp_users::constants::cookie_constants;
use speedyspec_wp_users::sessions::{
    self, SESSION_TOKENS, Session, Sessions, is_still_valid, new_session, prepare, verifier,
};
use speedyspec_wp_users::{
    AuthPorts, PlainProperties, StandIns, UserMetaSessions, cookies, hmac_hex, set_cookie_line,
};
use speedyspec_wp_users_contracts::{
    AuthCookieGenerator, AuthCookieParser, Constants, CurrentUserGetter, Die, KeyedHasher,
    Microtime, Network, Notices, Passwords, Redacted, RequestValues, ResponseCookies,
    SessionManager, SetCookie, Sites, UserByField, UserById, UserError, UserId,
};

const NOW: i64 = 1_767_225_600;

type Log = Rc<RefCell<Vec<String>>>;

fn s(text: &str) -> PhpValue {
    PhpValue::Str(text.as_bytes().to_vec())
}

fn k(text: &str) -> PhpKey {
    PhpKey::Str(text.as_bytes().to_vec())
}

fn arr(pairs: Vec<(&str, PhpValue)>) -> PhpValue {
    PhpValue::Array(pairs.into_iter().map(|(n, v)| (k(n), v)).collect())
}

fn keys(value: &PhpValue) -> Vec<String> {
    match value {
        PhpValue::Array(items) => items
            .iter()
            .map(|(key, _)| match key {
                PhpKey::Str(b) => String::from_utf8_lossy(b).into_owned(),
                PhpKey::Int(i) => i.to_string(),
            })
            .collect(),
        other => panic!("not an array: {}", other.type_name()),
    }
}

fn at<'a>(value: &'a PhpValue, name: &str) -> Option<&'a PhpValue> {
    match value {
        PhpValue::Array(items) => items
            .iter()
            .find(|(key, _)| *key == k(name))
            .map(|(_, v)| v),
        _ => None,
    }
}

trait TypeName {
    fn type_name(&self) -> &'static str;
}

impl TypeName for PhpValue {
    fn type_name(&self) -> &'static str {
        match self {
            PhpValue::Null => "null",
            PhpValue::Bool(_) => "bool",
            PhpValue::Int(_) => "int",
            PhpValue::Float(_) => "float",
            PhpValue::Str(_) => "string",
            PhpValue::Array(_) => "array",
            _ => "object",
        }
    }
}

// ---------------------------------------------------------------------------------------------------------------
// The fakes.

/// User meta as rows, every call logged as `get key`, `update key` or `delete key`.
struct FakeMeta {
    rows: RefCell<Vec<(u64, Vec<u8>, PhpValue)>>,
    log: Log,
}

impl FakeMeta {
    fn new(log: Log) -> FakeMeta {
        FakeMeta {
            rows: RefCell::new(Vec::new()),
            log,
        }
    }

    fn put(&self, user: u64, key: &str, value: PhpValue) {
        self.rows
            .borrow_mut()
            .push((user, key.as_bytes().to_vec(), value));
    }

    fn row(&self, user: u64, key: &str) -> Option<PhpValue> {
        self.rows
            .borrow()
            .iter()
            .find(|(o, name, _)| *o == user && name == key.as_bytes())
            .map(|(_, _, v)| v.clone())
    }

    fn note(&self, what: &str, meta_type: &MetaType, object: ObjectId, key: &MetaKey) {
        self.log.borrow_mut().push(format!(
            "{what} {} {} {}",
            meta_type.name(),
            object.0,
            String::from_utf8_lossy(key.as_bytes())
        ));
    }
}

impl Metadata for FakeMeta {
    fn add(
        &self,
        _: &MetaType,
        _: ObjectId,
        _: &MetaKey,
        _: PhpValue,
        _: bool,
    ) -> Result<Option<MetaId>, MetadataError> {
        panic!("the sessions never add a row");
    }
    fn update(
        &self,
        meta_type: &MetaType,
        object: ObjectId,
        key: &MetaKey,
        value: PhpValue,
        prev: Option<PhpValue>,
    ) -> Result<UpdateOutcome, MetadataError> {
        assert!(
            prev.is_none(),
            "update_user_meta() passes no previous value"
        );
        self.note("update", meta_type, object, key);
        let mut rows = self.rows.borrow_mut();
        rows.retain(|(o, name, _)| !(*o == object.0 && name == key.as_bytes()));
        rows.push((object.0, key.as_bytes().to_vec(), value));
        Ok(UpdateOutcome::Updated)
    }
    fn delete(
        &self,
        meta_type: &MetaType,
        object: ObjectId,
        key: &MetaKey,
        value: Option<PhpValue>,
        all: bool,
    ) -> Result<bool, MetadataError> {
        assert!(value.is_none(), "delete_user_meta( $id, $key )");
        assert!(
            !all || object.0 == 0,
            "delete_metadata( 'user', 0, $key, false, true )"
        );
        self.note(
            if all { "delete all" } else { "delete" },
            meta_type,
            object,
            key,
        );
        let mut rows = self.rows.borrow_mut();
        let before = rows.len();
        rows.retain(|(o, name, _)| !((all || *o == object.0) && name == key.as_bytes()));
        Ok(rows.len() != before)
    }
    fn get(
        &self,
        meta_type: &MetaType,
        object: ObjectId,
        key: Option<&MetaKey>,
        single: bool,
    ) -> Result<PhpValue, MetadataError> {
        let key = key.expect("get_user_meta() with a key");
        assert!(single, "get_user_meta( $id, $key, true )");
        self.note("get", meta_type, object, key);
        Ok(self
            .row(object.0, &String::from_utf8_lossy(key.as_bytes()))
            .unwrap_or(PhpValue::Str(Vec::new())))
    }
    fn get_raw(
        &self,
        _: &MetaType,
        _: ObjectId,
        _: Option<&MetaKey>,
        _: bool,
    ) -> Result<Option<PhpValue>, MetadataError> {
        panic!("the sessions read through get_user_meta()");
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
    fn exists(&self, _: &MetaType, _: ObjectId, _: &MetaKey) -> Result<bool, MetadataError> {
        Ok(false)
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

/// `time()` frozen at [`NOW`].
struct Clock;

impl Microtime for Clock {
    fn microtime(&self) -> Result<Vec<u8>, UserError> {
        Ok(format!("0.25000000 {NOW}").into_bytes())
    }
}

/// A clock whose `microtime()` answer has no readable seconds.
struct Garbage;

impl Microtime for Garbage {
    fn microtime(&self) -> Result<Vec<u8>, UserError> {
        Ok(b"not a time".to_vec())
    }
}

/// `$_SERVER`, `$_COOKIE`, `is_ssl()` and `$GLOBALS`; `$_POST` is unset.
#[derive(Default)]
struct Server {
    server: RefCell<HashMap<String, PhpValue>>,
    cookies: RefCell<HashMap<String, PhpValue>>,
    globals: RefCell<HashMap<String, HookValue>>,
    ssl: Cell<bool>,
}

impl RequestValues for Server {
    fn post(&self, _: &str) -> Result<Option<PhpValue>, UserError> {
        Ok(None)
    }
    fn set_post(&self, _: &str, _: &PhpValue) -> Result<(), UserError> {
        Ok(())
    }
    fn cookie(&self, key: &str) -> Result<Option<PhpValue>, UserError> {
        Ok(self.cookies.borrow().get(key).cloned())
    }
    fn global(&self, name: &str) -> Result<HookValue, UserError> {
        Ok(self
            .globals
            .borrow()
            .get(name)
            .cloned()
            .unwrap_or(HookValue::Null))
    }
    fn set_global(&self, name: &str, value: &HookValue) -> Result<(), UserError> {
        self.globals
            .borrow_mut()
            .insert(name.to_owned(), value.clone());
        Ok(())
    }
    fn server(&self, name: &str) -> Result<Option<PhpValue>, UserError> {
        Ok(self.server.borrow().get(name).cloned())
    }
    fn is_ssl(&self) -> Result<bool, UserError> {
        Ok(self.ssl.get())
    }
}

/// `wp_generate_password( $length, $special_chars )` as pluggable.php writes it: `$length` characters of
/// `[a-zA-Z0-9]` (and the specials when asked), answered through the `random_password` filter with RC2's four
/// arguments. The characters come from a fixed sequence, so the fake needs no randomness; each call is logged as
/// `generate <length> <special>`.
struct Generator {
    hooks: Rc<WpHookApi>,
    log: Log,
    seed: RefCell<u64>,
}

const ALNUM: &[u8] = b"abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789";

impl Passwords for Generator {
    fn hash(&self, _: &PhpValue) -> Result<PhpValue, UserError> {
        panic!("the sessions hash nothing");
    }
    fn generate(&self, length: i64, special: bool) -> Result<PhpValue, UserError> {
        self.log
            .borrow_mut()
            .push(format!("generate {length} {special}"));
        let mut chars = ALNUM.to_vec();
        if special {
            chars.extend_from_slice(b"!@#$%^&*()");
        }
        let mut seed = self.seed.borrow_mut();
        let password: Vec<u8> = (0..length)
            .map(|_| {
                *seed = seed
                    .wrapping_mul(6_364_136_223_846_793_005)
                    .wrapping_add(1_442_695_040_888_963_407);
                chars[((*seed >> 33) % chars.len() as u64) as usize]
            })
            .collect();
        let answer = self
            .hooks
            .apply_filters(
                &HookName::from("random_password"),
                HookValue::Bytes(password),
                vec![
                    HookValue::Int(length),
                    HookValue::Bool(special),
                    HookValue::Bool(false),
                ],
            )
            .map_err(|e| UserError::Hook(e.to_string()))?;
        Ok(from_hook_value(&answer).unwrap_or(PhpValue::Null))
    }
    fn rand(&self) -> Result<PhpValue, UserError> {
        Ok(PhpValue::Int(4))
    }
}

/// The constants, by name; `define()` adds one only when it isn't defined.
#[derive(Default)]
struct Consts(RefCell<HashMap<String, PhpValue>>);

impl Constants for Consts {
    fn is_true(&self, name: &str) -> Result<bool, UserError> {
        Ok(self
            .0
            .borrow()
            .get(name)
            .is_some_and(|v| !speedyspec_php_serialize::semantics::is_empty(v)))
    }
    fn is_defined(&self, name: &str) -> Result<bool, UserError> {
        Ok(self.0.borrow().contains_key(name))
    }
    fn value(&self, name: &str) -> Result<Option<PhpValue>, UserError> {
        Ok(self.0.borrow().get(name).cloned())
    }
    fn define(&self, name: &str, value: &PhpValue) -> Result<bool, UserError> {
        if self.0.borrow().contains_key(name) {
            return Ok(false);
        }
        self.0.borrow_mut().insert(name.to_owned(), value.clone());
        Ok(true)
    }
}

/// A single site, or a multisite network with its path, domain, cookie domain and install type.
#[derive(Default)]
struct NetSites {
    multisite: Cell<bool>,
    subdomain: Cell<bool>,
    network: RefCell<Option<Network>>,
}

impl Sites for NetSites {
    fn is_multisite(&self) -> Result<bool, UserError> {
        Ok(self.multisite.get())
    }
    fn current_blog_id(&self) -> Result<u64, UserError> {
        Ok(1)
    }
    fn blog_prefix(&self, _: u64) -> Result<Vec<u8>, UserError> {
        Ok(b"wp_".to_vec())
    }
    fn blog_option(&self, _: u64, _: &[u8], default: &PhpValue) -> Result<PhpValue, UserError> {
        Ok(default.clone())
    }
    fn update_blog_option(&self, _: u64, _: &[u8], _: &PhpValue) -> Result<bool, UserError> {
        Ok(false)
    }
    fn network(&self) -> Result<Option<Network>, UserError> {
        Ok(self.network.borrow().clone())
    }
    fn is_subdomain_install(&self) -> Result<bool, UserError> {
        Ok(self.subdomain.get())
    }
}

/// PHP's warnings, kept as `level message`.
#[derive(Default)]
struct Warnings(RefCell<Vec<String>>);

impl Notices for Warnings {
    fn doing_it_wrong(&self, _: &str, _: &str, _: &str) -> Result<(), UserError> {
        panic!("the cookie rules raise no _doing_it_wrong()");
    }
    fn deprecated_function(&self, _: &str, _: &str, _: &str) -> Result<(), UserError> {
        panic!("the cookie rules call no deprecated function");
    }
    fn deprecated_hook(&self, _: &str, _: &str, _: &str) -> Result<(), UserError> {
        panic!("the cookie rules fire no deprecated hook");
    }
    fn trigger_error(&self, _: &str, message: &str, level: i64) -> Result<(), UserError> {
        self.0.borrow_mut().push(format!("{level} {message}"));
        Ok(())
    }
}

/// `wp_doing_ajax()`; the rest of `Die` never runs here.
#[derive(Default)]
struct Ajax(Cell<bool>);

impl Die for Ajax {
    fn nonce_ays(&self, _: &HookValue) -> Result<(), UserError> {
        panic!("no nonce check");
    }
    fn wp_die(&self, _: &PhpValue, _: i64) -> Result<(), UserError> {
        panic!("no wp_die()");
    }
    fn die(&self, _: &PhpValue) -> Result<(), UserError> {
        panic!("no die");
    }
    fn doing_ajax(&self) -> Result<bool, UserError> {
        Ok(self.0.get())
    }
}

/// The fixed test keys `wp_salt()` answers here: never a real key.
fn test_salt(scheme: &[u8]) -> Vec<u8> {
    match scheme {
        b"auth" => b"test-auth-key-not-a-secrettest-auth-salt-not-a-secret".to_vec(),
        b"secure_auth" => {
            b"test-secure-auth-key-not-a-secrettest-secure-auth-salt-not-a-secret".to_vec()
        }
        b"logged_in" => b"test-logged-in-key-not-a-secrettest-logged-in-salt-not-a-secret".to_vec(),
        _ => b"test-other-key-not-a-secret".to_vec(),
    }
}

/// `wp_hash( $data, $scheme, $algo )` over [`test_salt`], each call logged as `wp_hash <scheme> <algo>`.
#[derive(Default)]
struct Hasher(RefCell<Vec<String>>);

impl KeyedHasher for Hasher {
    fn wp_hash(
        &self,
        data: &HookValue,
        scheme: &HookValue,
        algo: &HookValue,
    ) -> Result<HookValue, UserError> {
        let data = from_hook_value(data).expect("a plain value");
        let scheme = from_hook_value(scheme).expect("a plain value");
        let algo = from_hook_value(algo).expect("a plain value");
        let (PhpValue::Str(data), PhpValue::Str(scheme), PhpValue::Str(algo)) =
            (data, scheme, algo)
        else {
            panic!("wp_hash() takes strings here");
        };
        self.0.borrow_mut().push(format!(
            "wp_hash {} {}",
            String::from_utf8_lossy(&scheme),
            String::from_utf8_lossy(&algo)
        ));
        let hex = hmac_hex(&algo, &data, &test_salt(&scheme)).expect("md5");
        Ok(HookValue::Str(hex))
    }
}

/// The schemes whose key is a stand-in this request.
#[derive(Default)]
struct Flags(RefCell<Vec<Vec<u8>>>);

impl StandIns for Flags {
    fn is_stand_in(&self, scheme: &[u8]) -> bool {
        self.0.borrow().iter().any(|s| s == scheme)
    }
}

/// The users, as `WP_User`s with `ID`, `user_login` and `user_pass`. `get_user_by( 'login' )` compares logins as
/// MySQL's collation does, ignoring case.
#[derive(Default)]
struct Users(RefCell<Vec<PhpValue>>);

fn wp_user(id: i64, login: &str, pass: &str) -> PhpValue {
    PhpValue::Object {
        class: "WP_User".into(),
        properties: vec![
            (k("ID"), PhpValue::Int(id)),
            (k("user_login"), s(login)),
            (k("user_pass"), s(pass)),
        ],
    }
}

fn field<'v>(user: &'v PhpValue, name: &str) -> &'v PhpValue {
    match user {
        PhpValue::Object { properties, .. } => properties
            .iter()
            .find(|(key, _)| *key == k(name))
            .map(|(_, v)| v)
            .expect("a WP_User field"),
        _ => panic!("not a WP_User"),
    }
}

impl Users {
    fn set_pass(&self, id: i64, pass: &str) {
        for user in self.0.borrow_mut().iter_mut() {
            if *field(user, "ID") == PhpValue::Int(id)
                && let PhpValue::Object { properties, .. } = user
            {
                for (key, value) in properties.iter_mut() {
                    if *key == k("user_pass") {
                        *value = s(pass);
                    }
                }
            }
        }
    }
}

impl UserByField for Users {
    fn get_user_by(
        &self,
        field_name: &HookValue,
        value: &HookValue,
    ) -> Result<HookValue, UserError> {
        assert_eq!(
            *field_name,
            HookValue::Str("login".into()),
            "get_user_by( 'login', … )"
        );
        let value = from_hook_value(value).expect("a plain value");
        let PhpValue::Str(login) = value else {
            return Ok(HookValue::Bool(false));
        };
        Ok(self
            .0
            .borrow()
            .iter()
            .find(|u| matches!(field(u, "user_login"), PhpValue::Str(l) if l.eq_ignore_ascii_case(&login)))
            .map_or(HookValue::Bool(false), to_hook_value))
    }
}

impl UserById for Users {
    fn get_userdata(&self, user_id: &HookValue) -> Result<HookValue, UserError> {
        let id = speedyspec_php_serialize::semantics::to_php_int(
            &from_hook_value(user_id).expect("plain"),
        );
        Ok(self
            .0
            .borrow()
            .iter()
            .find(|u| *field(u, "ID") == PhpValue::Int(id))
            .map_or(HookValue::Bool(false), to_hook_value))
    }
}

/// `wp_get_current_user()`: the user with this id, or an empty `WP_User` for 0.
#[derive(Default)]
struct Current(Cell<i64>);

impl CurrentUserGetter for Current {
    fn wp_get_current_user(&self) -> Result<HookValue, UserError> {
        Ok(to_hook_value(&PhpValue::Object {
            class: "WP_User".into(),
            properties: vec![(k("ID"), PhpValue::Int(self.0.get()))],
        }))
    }
}

/// `setcookie()`, keeping each call.
#[derive(Default)]
struct Jar(RefCell<Vec<SetCookie>>);

impl ResponseCookies for Jar {
    fn set(&self, cookie: &SetCookie) -> Result<(), UserError> {
        self.0.borrow_mut().push(cookie.clone());
        Ok(())
    }
}

/// `wp_parse_auth_cookie()` and `wp_generate_auth_cookie()` as the default ports bind them: the Rust rules, over
/// the same world. Each generate is logged as `generate_auth_cookie <scheme>`.
/// The [`SessionManager`] port as the server binds it: [`UserMetaSessions`] over this world's user meta and clock,
/// built for each call (the clock can be swapped mid-test).
struct Store {
    world: Weak<World>,
}

impl Store {
    fn with<T>(&self, run: impl FnOnce(&UserMetaSessions) -> T) -> T {
        let world = self.world.upgrade().expect("the world");
        run(&UserMetaSessions::new(&world.meta, world.clock.get()))
    }
}

impl SessionManager for Store {
    fn get_sessions(&self, user: UserId) -> Result<PhpValue, UserError> {
        self.with(|store| store.get_sessions(user))
    }

    fn get_session(&self, user: UserId, verifier: &str) -> Result<Option<PhpValue>, UserError> {
        self.with(|store| store.get_session(user, verifier))
    }

    fn update_session(
        &self,
        user: UserId,
        verifier: &str,
        session: Option<PhpValue>,
    ) -> Result<(), UserError> {
        self.with(|store| store.update_session(user, verifier, session))
    }

    fn destroy_other_sessions(&self, user: UserId, verifier: &str) -> Result<(), UserError> {
        self.with(|store| store.destroy_other_sessions(user, verifier))
    }

    fn destroy_all_sessions(&self, user: UserId) -> Result<(), UserError> {
        self.with(|store| store.destroy_all_sessions(user))
    }

    fn drop_sessions(&self) -> Result<(), UserError> {
        self.with(|store| store.drop_sessions())
    }
}

/// `get_sessions()` of `user` as a [`Sessions`], through the store.
fn read(world: &World, user: &PhpValue) -> Result<Sessions, UserError> {
    UserMetaSessions::new(&world.meta, world.clock.get()).read(sessions::user_id(user))
}

/// `update_sessions( $sessions )` for `user`, through the store.
fn write(world: &World, user: &PhpValue, all: &Sessions) -> Result<(), UserError> {
    UserMetaSessions::new(&world.meta, world.clock.get()).write(sessions::user_id(user), all)
}

struct Pluggables {
    world: Weak<World>,
    log: Log,
}

impl AuthCookieParser for Pluggables {
    fn parse(&self, cookie: &HookValue, scheme: &HookValue) -> Result<PhpValue, UserError> {
        let world = self.world.upgrade().expect("the world");
        cookies::parse(&world.ports(), cookie, scheme)
    }
}

impl AuthCookieGenerator for Pluggables {
    fn generate(
        &self,
        user_id: &HookValue,
        expiration: &HookValue,
        scheme: &HookValue,
        token: &HookValue,
    ) -> Result<PhpValue, UserError> {
        let scheme_text = match from_hook_value(scheme) {
            Ok(PhpValue::Str(b)) => String::from_utf8_lossy(&b).into_owned(),
            _ => "?".into(),
        };
        self.log
            .borrow_mut()
            .push(format!("generate_auth_cookie {scheme_text}"));
        let world = self.world.upgrade().expect("the world");
        cookies::generate(&world.ports(), user_id, expiration, scheme, token)
    }
}

/// The hooks a [`World::trace`] saw, by name with their arguments, in firing order.
type Trace = Rc<RefCell<Vec<(String, Vec<HookValue>)>>>;

/// One request: the Hook API, the fakes and a shared log.
struct World {
    hooks: Rc<WpHookApi>,
    meta: FakeMeta,
    server: Server,
    passwords: Generator,
    clock: Cell<&'static dyn Microtime>,
    constants: Consts,
    sites: NetSites,
    options: support::MapOptions,
    network: support::MapNetworkOptions,
    warnings: Warnings,
    ajax: Ajax,
    hasher: Hasher,
    flags: Flags,
    users: Users,
    current: Current,
    jar: Jar,
    pluggables: Pluggables,
    store: Store,
    log: Log,
}

impl World {
    fn new() -> Rc<World> {
        Rc::new_cyclic(|me| {
            let log: Log = Rc::new(RefCell::new(Vec::new()));
            let hooks = Rc::new(WpHookApi::new(
                Rc::new(MemoryHookStore::new()),
                Rc::new(IgnoreDeprecations),
            ));
            World {
                hooks: hooks.clone(),
                meta: FakeMeta::new(log.clone()),
                server: Server::default(),
                passwords: Generator {
                    hooks,
                    log: log.clone(),
                    seed: RefCell::new(7),
                },
                clock: Cell::new(&Clock),
                constants: Consts::default(),
                sites: NetSites::default(),
                options: support::MapOptions::default(),
                network: support::MapNetworkOptions::default(),
                warnings: Warnings::default(),
                ajax: Ajax::default(),
                hasher: Hasher::default(),
                flags: Flags::default(),
                users: Users::default(),
                current: Current::default(),
                jar: Jar::default(),
                pluggables: Pluggables {
                    world: me.clone(),
                    log: log.clone(),
                },
                store: Store { world: me.clone() },
                log,
            }
        })
    }

    fn with_server(self: Rc<Self>, pairs: &[(&str, &str)]) -> Rc<World> {
        for (name, value) in pairs {
            self.server
                .server
                .borrow_mut()
                .insert((*name).to_owned(), s(value));
        }
        self
    }

    fn ports(&self) -> AuthPorts<'_> {
        AuthPorts {
            hooks: self.hooks.as_ref(),
            meta: &self.meta,
            clock: self.clock.get(),
            passwords: &self.passwords,
            request: &self.server,
            constants: &self.constants,
            sites: &self.sites,
            options: &self.options,
            network: &self.network,
            notices: &self.warnings,
            stops: &self.ajax,
            hasher: &self.hasher,
            keys: &self.flags,
            users: &self.users,
            userdata: &self.users,
            current: &self.current,
            props: &PlainProperties,
            parser: &self.pluggables,
            generator: &self.pluggables,
            cookies: &self.jar,
            manager: &self.store,
        }
    }

    fn log(&self) -> Vec<String> {
        self.log.borrow().clone()
    }

    /// Records each call of `hook`, answering `answer` (or the value unchanged when `None`).
    fn watch(&self, hook: &str, answer: Option<PhpValue>) -> Rc<RefCell<Vec<Vec<HookValue>>>> {
        let seen = Rc::new(RefCell::new(Vec::new()));
        let calls = seen.clone();
        self.hooks
            .add_filter(
                &HookName::from(hook),
                Callback::rust("watch", move |args: &[HookValue]| {
                    calls.borrow_mut().push(args.to_vec());
                    Ok(answer
                        .as_ref()
                        .map_or_else(|| args[0].clone(), to_hook_value))
                }),
                &HookValue::Int(10),
                99,
            )
            .expect("add_filter");
        seen
    }

    /// Records the hook names in firing order, for each of `hooks`, into one list.
    fn trace(&self, hooks: &[&str]) -> Trace {
        let seen = Rc::new(RefCell::new(Vec::new()));
        for hook in hooks {
            let calls = seen.clone();
            let name = (*hook).to_owned();
            self.hooks
                .add_filter(
                    &HookName::from(*hook),
                    Callback::rust("trace", move |args: &[HookValue]| {
                        calls.borrow_mut().push((name.clone(), args.to_vec()));
                        Ok(args.first().cloned().unwrap_or(HookValue::Null))
                    }),
                    &HookValue::Int(10),
                    99,
                )
                .expect("add_filter");
        }
        seen
    }

    /// The single site the recordings use: `http://example.org`, its cookie constants defined.
    fn site(self: Rc<Self>) -> Rc<World> {
        for (name, value) in [
            ("home", "http://example.org"),
            ("siteurl", "http://example.org"),
        ] {
            self.options
                .values
                .borrow_mut()
                .insert(name.into(), s(value));
        }
        self.network
            .values
            .borrow_mut()
            .insert("siteurl".into(), s("http://example.org"));
        self.constants.0.borrow_mut().insert(
            "WP_PLUGIN_URL".into(),
            s("http://example.org/wp-content/plugins"),
        );
        let defined = cookie_constants(&self.ports()).expect("cookie constants");
        for (name, value) in defined {
            self.constants.define(name, &value).expect("define");
        }
        self
    }

    /// The fixture users: `admin` (1, a `$wp$` bcrypt hash), `phpass` (3), `md5user` (4, a raw MD5) and `bcrypt`
    /// (5, a vanilla `$2y$` hash). Fixture hashes only; none is a real password's.
    fn with_users(self: Rc<Self>) -> Rc<World> {
        self.users.0.borrow_mut().extend([
            wp_user(1, "admin", ADMIN_PASS),
            wp_user(3, "phpass", PHPASS_PASS),
            wp_user(4, "md5user", "5f4dcc3b5aa765d61d8327deb882cf99"),
            wp_user(5, "bcrypt", BCRYPT_PASS),
        ]);
        self
    }

    fn cookies(&self) -> Vec<SetCookie> {
        self.jar.0.borrow().clone()
    }
}

fn user() -> PhpValue {
    PhpValue::Int(5)
}

fn stored(world: &World) -> Option<PhpValue> {
    world.meta.row(5, SESSION_TOKENS)
}

// ---------------------------------------------------------------------------------------------------------------
// The tests.

#[test]
fn session_shape_and_order() {
    // attach_session_information's keys come first, then expiration, ip, ua and login, with the user agent unslashed.
    let world = World::new().with_server(&[
        ("REMOTE_ADDR", "203.0.113.9"),
        ("HTTP_USER_AGENT", r#"Mozilla/5.0 (\"Quoted\") O\'Reilly"#),
    ]);
    let attach = world.watch(
        "attach_session_information",
        Some(arr(vec![("device", s("phone")), ("app", PhpValue::Int(2))])),
    );
    let expiration = PhpValue::Int(NOW + 14 * 86_400);
    let (token, session) = new_session(&world.ports(), &user(), &expiration).expect("new_session");

    let calls = attach.borrow();
    assert_eq!(calls.len(), 1, "attach_session_information runs once");
    assert_eq!(
        calls[0],
        vec![HookValue::Array(Vec::new()), HookValue::Int(5)],
        "attach_session_information( array(), $user_id )"
    );
    let value = session.value();
    assert_eq!(
        keys(value),
        ["device", "app", "expiration", "ip", "ua", "login"]
    );
    assert_eq!(at(value, "expiration"), Some(&expiration));
    assert_eq!(at(value, "ip"), Some(&s("203.0.113.9")));
    assert_eq!(
        at(value, "ua"),
        Some(&s(r#"Mozilla/5.0 ("Quoted") O'Reilly"#)),
        "wp_unslash( $_SERVER['HTTP_USER_AGENT'] )"
    );
    assert_eq!(at(value, "login"), Some(&PhpValue::Int(NOW)));

    // The caller stores it as WP_Session_Tokens::update() does: the row is RC2's serialized array, byte for byte.
    let key = verifier(&token);
    let mut all = read(&world, &user()).expect("read");
    all.update(&key, Some(session.clone()));
    write(&world, &user(), &all).expect("write");
    let row = stored(&world).expect("the session_tokens row");
    let ua = r#"Mozilla/5.0 ("Quoted") O'Reilly"#;
    let expected = format!(
        "a:1:{{s:64:\"{key}\";a:6:{{s:6:\"device\";s:5:\"phone\";s:3:\"app\";i:2;s:10:\"expiration\";i:{};\
         s:2:\"ip\";s:11:\"203.0.113.9\";s:2:\"ua\";s:{}:\"{ua}\";s:5:\"login\";i:{NOW};}}}}",
        NOW + 14 * 86_400,
        ua.len()
    );
    assert_eq!(
        String::from_utf8(serialize(&row)).expect("UTF-8"),
        expected,
        "the stored meta matches RC2's serialization"
    );

    // An attach_session_information answer that already holds expiration keeps it in place.
    let world = World::new().with_server(&[("REMOTE_ADDR", "198.51.100.1")]);
    world.watch(
        "attach_session_information",
        Some(arr(vec![("expiration", s("early")), ("note", s("x"))])),
    );
    let (_, session) =
        new_session(&world.ports(), &user(), &PhpValue::Int(9)).expect("new_session");
    assert_eq!(keys(session.value()), ["expiration", "note", "ip", "login"]);
    assert_eq!(at(session.value(), "expiration"), Some(&PhpValue::Int(9)));

    // An empty REMOTE_ADDR and a user agent of "0" are both empty(), so neither key is set.
    let world = World::new().with_server(&[("REMOTE_ADDR", ""), ("HTTP_USER_AGENT", "0")]);
    let (_, session) =
        new_session(&world.ports(), &user(), &PhpValue::Int(9)).expect("new_session");
    assert_eq!(keys(session.value()), ["expiration", "login"]);

    // With no $_SERVER at all, the same.
    let world = World::new();
    let (_, session) =
        new_session(&world.ports(), &user(), &PhpValue::Int(9)).expect("new_session");
    assert_eq!(keys(session.value()), ["expiration", "login"]);
    assert!(
        world
            .log()
            .iter()
            .all(|line| !line.starts_with("update") && !line.starts_with("delete")),
        "new_session() stores nothing; the caller's update() does"
    );

    // An attach_session_information answer PHP can't index fails as PHP does.
    for (answer, class, message) in [
        (
            s("text"),
            "TypeError",
            "Cannot access offset of type string on string",
        ),
        (
            PhpValue::Int(3),
            "Error",
            "Cannot use a scalar value as an array",
        ),
        (
            PhpValue::Bool(true),
            "Error",
            "Cannot use a scalar value as an array",
        ),
    ] {
        let world = World::new();
        world.watch("attach_session_information", Some(answer));
        let error =
            new_session(&world.ports(), &user(), &PhpValue::Int(9)).expect_err("PHP throws");
        let (got_class, got_message) = match error {
            UserError::Type(m) => ("TypeError".to_owned(), m),
            UserError::Thrown { class, message } => (class, message),
            other => panic!("unexpected error kind: {other}"),
        };
        assert_eq!((got_class.as_str(), got_message.as_str()), (class, message));
    }
    // null and false become arrays, as PHP's assignment makes them.
    for answer in [PhpValue::Null, PhpValue::Bool(false)] {
        let world = World::new();
        world.watch("attach_session_information", Some(answer));
        let (_, session) =
            new_session(&world.ports(), &user(), &PhpValue::Int(9)).expect("new_session");
        assert_eq!(keys(session.value()), ["expiration", "login"]);
    }
}

#[test]
fn expired_purged_on_read() {
    let world = World::new();
    world.meta.put(
        5,
        SESSION_TOKENS,
        arr(vec![
            (
                "aa",
                arr(vec![
                    ("expiration", PhpValue::Int(NOW - 1)),
                    ("login", PhpValue::Int(1)),
                ]),
            ),
            (
                "bb",
                arr(vec![
                    ("expiration", PhpValue::Int(NOW)),
                    ("login", PhpValue::Int(2)),
                ]),
            ),
            ("cc", arr(vec![("login", PhpValue::Int(3))])),
            (
                "dd",
                arr(vec![
                    ("expiration", PhpValue::Int(NOW + 60)),
                    ("login", PhpValue::Int(4)),
                ]),
            ),
        ]),
    );
    let all = read(&world, &user()).expect("read");
    assert_eq!(
        all.len(),
        2,
        "the expired session and the one with no expiration are dropped"
    );
    assert!(all.get("aa").is_none() && all.get("cc").is_none());
    assert_eq!(
        all.get("bb").map(|s| s.value().clone()),
        Some(arr(vec![
            ("expiration", PhpValue::Int(NOW)),
            ("login", PhpValue::Int(2))
        ])),
        "a session expiring this second is still valid (>=)"
    );
    let values: Vec<PhpValue> = all.all().into_iter().map(Session::into_value).collect();
    assert_eq!(
        values
            .iter()
            .map(|v| at(v, "login").cloned())
            .collect::<Vec<_>>(),
        [Some(PhpValue::Int(2)), Some(PhpValue::Int(4))],
        "get_all() keeps the stored order"
    );
    assert_eq!(
        world.log(),
        ["get user 5 session_tokens"],
        "get_sessions() reads and never writes the purge back"
    );
    // The stored row is untouched.
    assert_eq!(
        keys(&stored(&world).expect("row")),
        ["aa", "bb", "cc", "dd"]
    );

    // No row, or a row that isn't an array, is no sessions.
    let world = World::new();
    assert!(read(&world, &user()).expect("read").is_empty());
    world.meta.put(5, SESSION_TOKENS, s("junk"));
    assert!(read(&world, &user()).expect("read").is_empty());

    // A stored string session fails as PHP's offset read does.
    let world = World::new();
    world
        .meta
        .put(5, SESSION_TOKENS, arr(vec![("aa", s("1999999999"))]));
    match read(&world, &user()) {
        Err(UserError::Type(message)) => {
            assert_eq!(message, "Cannot access offset of type string on string");
        }
        other => panic!("expected PHP's TypeError, got {}", other.is_ok()),
    }

    // `$session['expiration'] >= time()` by PHP 8's comparison (each checked against PHP 8.5).
    let at_expiration =
        |value: PhpValue| is_still_valid(&prepare(arr(vec![("expiration", value)])), NOW);
    for (value, valid) in [
        (PhpValue::Null, false),
        (PhpValue::Bool(true), true),
        (PhpValue::Bool(false), false),
        (PhpValue::Int(NOW), true),
        (PhpValue::Int(NOW - 1), false),
        (PhpValue::Float(NOW as f64), true),
        (PhpValue::Float(NOW as f64 - 0.5), false),
        (s(&NOW.to_string()), true),
        (s("abc"), true),
        (s(""), false),
        (s("2000000000x"), true),
        (s("1000000000x"), false),
        (s("  1800000000"), true),
        (s("1800000000  "), true),
        (s("1.7e9"), false),
        (PhpValue::Array(Vec::new()), true),
    ] {
        assert_eq!(at_expiration(value.clone()), valid, "{value:?} >= time()");
    }
    // A session that isn't an array has no expiration (null), so it isn't valid.
    for value in [
        PhpValue::Null,
        PhpValue::Bool(true),
        PhpValue::Float(1.0e12),
    ] {
        assert!(!is_still_valid(&prepare(value.clone()), NOW), "{value:?}");
    }
}

#[test]
fn bare_int_becomes_expiration() {
    assert_eq!(
        prepare(PhpValue::Int(NOW + 5)).value(),
        &arr(vec![("expiration", PhpValue::Int(NOW + 5))])
    );
    // Only an int: a numeric string or a float stays as it is.
    assert_eq!(prepare(s("123")).value(), &s("123"));
    assert_eq!(prepare(PhpValue::Float(2.0)).value(), &PhpValue::Float(2.0));

    let world = World::new();
    world.meta.put(
        5,
        SESSION_TOKENS,
        arr(vec![
            ("aa", PhpValue::Int(NOW + 5)),
            ("bb", PhpValue::Int(NOW - 5)),
            ("cc", arr(vec![("expiration", PhpValue::Int(NOW + 9))])),
        ]),
    );
    let all = read(&world, &user()).expect("read");
    assert_eq!(all.len(), 2);
    assert_eq!(
        all.get("aa").map(|s| s.value().clone()),
        Some(arr(vec![("expiration", PhpValue::Int(NOW + 5))]))
    );
    assert!(all.get("bb").is_none(), "an expired bare int is dropped");

    // Written back, the bare int is stored as the array.
    write(&world, &user(), &all).expect("write");
    assert_eq!(
        stored(&world),
        Some(arr(vec![
            ("aa", arr(vec![("expiration", PhpValue::Int(NOW + 5))])),
            ("cc", arr(vec![("expiration", PhpValue::Int(NOW + 9))])),
        ]))
    );
}

#[test]
fn verifier_is_sha256_hex() {
    assert_eq!(
        verifier(&Redacted::new(b"abc".to_vec())),
        "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
    );
    assert_eq!(
        verifier(&Redacted::new(Vec::new())),
        "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
    );
    let world = World::new();
    let (token, _) =
        new_session(&world.ports(), &user(), &PhpValue::Int(NOW)).expect("new_session");
    let hex = verifier(&token);
    assert_eq!(hex.len(), 64);
    assert!(
        hex.bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    );
}

#[test]
fn token_is_43_alnum_via_generate() {
    let world = World::new();
    let random = world.watch("random_password", None);
    let (token, session) =
        new_session(&world.ports(), &user(), &PhpValue::Int(NOW + 10)).expect("new_session");

    assert_eq!(
        world.log(),
        ["generate 43 false"],
        "wp_generate_password( 43, false, false ), once"
    );
    let calls = random.borrow();
    assert_eq!(calls.len(), 1, "random_password fires once");
    assert_eq!(
        calls[0][1..],
        [
            HookValue::Int(43),
            HookValue::Bool(false),
            HookValue::Bool(false)
        ],
        "random_password's length, special_chars and extra_special_chars"
    );
    let bytes = token.expose();
    assert!(bytes.len() == 43, "the token is 43 characters");
    assert!(
        bytes.iter().all(u8::is_ascii_alphanumeric),
        "the token is [a-zA-Z0-9] only"
    );
    let filtered = match &calls[0][0] {
        HookValue::Bytes(b) => b.clone(),
        HookValue::Str(t) => t.as_bytes().to_vec(),
        _ => panic!("random_password's value is a string"),
    };
    assert!(filtered == bytes, "the token is random_password's answer");
    // The token is generated after the session is built, so login is already set.
    assert_eq!(at(session.value(), "login"), Some(&PhpValue::Int(NOW)));

    // A random_password filter's answer is the token.
    let world = World::new();
    world.watch("random_password", Some(s("plugin-chosen")));
    let (token, _) =
        new_session(&world.ports(), &user(), &PhpValue::Int(NOW)).expect("new_session");
    assert!(
        token.expose() == b"plugin-chosen",
        "the filtered token is used"
    );

    // Debug never shows the token.
    let world = World::new();
    let (token, session) =
        new_session(&world.ports(), &user(), &PhpValue::Int(NOW)).expect("new_session");
    let shown = format!("{token:?} {session:?}");
    assert!(
        !shown.contains(std::str::from_utf8(token.expose()).expect("ASCII")),
        "Debug redacts the token"
    );
}

#[test]
fn empty_set_deletes_meta() {
    let world = World::new();
    world.meta.put(
        5,
        SESSION_TOKENS,
        arr(vec![
            ("aa", arr(vec![("expiration", PhpValue::Int(NOW + 5))])),
            ("bb", arr(vec![("expiration", PhpValue::Int(NOW + 6))])),
        ]),
    );

    // destroy(): unset the verifier, then update_sessions() with what is left.
    let mut all = read(&world, &user()).expect("read");
    all.update("aa", None);
    write(&world, &user(), &all).expect("write");
    assert_eq!(keys(&stored(&world).expect("row")), ["bb"]);

    // A falsy session unsets too, as update_session()'s `if ( $session )` does.
    let mut all = read(&world, &user()).expect("read");
    all.update("bb", Some(prepare(PhpValue::Array(Vec::new()))));
    assert!(all.is_empty());
    world.log.borrow_mut().clear();
    write(&world, &user(), &all).expect("write");
    assert_eq!(
        world.log(),
        ["delete user 5 session_tokens"],
        "an empty set deletes the row and updates nothing"
    );
    assert_eq!(stored(&world), None);

    // destroy_all_sessions(): update_sessions( array() ).
    world
        .meta
        .put(5, SESSION_TOKENS, arr(vec![("aa", PhpValue::Int(NOW + 5))]));
    world.log.borrow_mut().clear();
    write(&world, &user(), &Sessions::empty(SESSION_TOKENS)).expect("write");
    assert_eq!(world.log(), ["delete user 5 session_tokens"]);
    assert_eq!(stored(&world), None);

    // destroy_other_sessions(): array( $verifier => $session ).
    world.meta.put(
        5,
        SESSION_TOKENS,
        arr(vec![
            ("aa", PhpValue::Int(NOW + 5)),
            ("bb", PhpValue::Int(NOW + 6)),
            ("cc", PhpValue::Int(NOW + 7)),
        ]),
    );
    let mut all = read(&world, &user()).expect("read");
    all.keep_only("bb");
    world.log.borrow_mut().clear();
    write(&world, &user(), &all).expect("write");
    assert_eq!(world.log(), ["update user 5 session_tokens"]);
    assert_eq!(
        stored(&world),
        Some(arr(vec![(
            "bb",
            arr(vec![("expiration", PhpValue::Int(NOW + 6))])
        )]))
    );

    // A verifier that is a canonical decimal integer is stored under an int key, as PHP's array does.
    let mut all = Sessions::empty(SESSION_TOKENS);
    all.update("42", Some(prepare(PhpValue::Int(NOW + 1))));
    assert!(all.get("42").is_some());
    write(&world, &user(), &all).expect("write");
    assert_eq!(
        stored(&world),
        Some(PhpValue::Array(vec![(
            PhpKey::Int(42),
            arr(vec![("expiration", PhpValue::Int(NOW + 1))])
        )]))
    );
}

#[test]
fn unreadable_clock_fails_closed() {
    // A clock answer without readable seconds must never read as time() = 0, which would keep expired sessions.
    let world = World::new();
    world.clock.set(&Garbage);
    world.meta.put(
        5,
        SESSION_TOKENS,
        arr(vec![(
            "aa",
            arr(vec![("expiration", PhpValue::Int(NOW - 1))]),
        )]),
    );
    match read(&world, &user()) {
        Err(UserError::Hook(message)) => {
            assert_eq!(message, "microtime() answered no readable seconds");
        }
        Err(other) => panic!("unexpected error kind: {other}"),
        Ok(all) => panic!(
            "read answered {} session(s) on an unreadable clock",
            all.len()
        ),
    }

    // new_session() fails too, before it generates a token.
    let world = World::new();
    world.clock.set(&Garbage);
    assert!(new_session(&world.ports(), &user(), &PhpValue::Int(NOW)).is_err());
    assert!(
        world.log().iter().all(|line| !line.starts_with("generate")),
        "no token is generated"
    );
}

// ---------------------------------------------------------------------------------------------------------------
// The auth cookies (pluggable.php L788-L1253) and the cookie constants.
//
// The fixture token, keys and hashes are test values, never real ones. Even so, a cookie, an HMAC or a token is
// only ever compared with `assert!` and a plain message, so a failure prints none of them.

/// A fixture session token, 43 characters as `create()` draws them.
const TOKEN: &str = "Tk0123456789abcdefghijklmnopqrstuvwxyzABCDE";
/// A second fixture token, with no stored session.
const OTHER_TOKEN: &str = "Zz0123456789abcdefghijklmnopqrstuvwxyzABCDE";
/// Two days from [`NOW`], `wp_set_auth_cookie()`'s default expiration.
const EXP: i64 = NOW + 2 * 86_400;
/// A `$wp$` bcrypt hash: the last four characters are its `$pass_frag`.
const ADMIN_PASS: &str = "$wp$2y$10$abcdefghijklmnopqrstuuJUNKJUNKJUNKJUNKJUNKJUNKJUNKwxyz";
/// A phpass hash: characters 8 to 11 are its `$pass_frag`.
const PHPASS_PASS: &str = "$P$BabcdefghIJKLMNOPQRSTUVWXYZ0123";
/// A vanilla bcrypt hash: characters 8 to 11 are its `$pass_frag`.
const BCRYPT_PASS: &str = "$2y$10$abcdefghijklmnopqrstuuABCDEFGHIJKLMNOPQRSTUVWXYZ01234";

// The HMACs PHP 8.5's own hash_hmac() computes for TOKEN, EXP and the fixture users under test_salt(), as
// wp_generate_auth_cookie() does (pinned like phase 6's hash_algorithms).
const HMAC_ADMIN_AUTH: &str = "77af01f300f52537b7b42154dc9f072528166d571b74fe2bb25634aa723ce48b";
const HMAC_ADMIN_SECURE_AUTH: &str =
    "dfb50c131f7d18aa866b675a7a7b0fc1236b04e7532f43e7037b518f189fbd44";
const HMAC_ADMIN_LOGGED_IN: &str =
    "8b86d18c3031a36d4e50d061776165d82cb57f4a5c1a23210ba2fe9f19aeece0";
const HMAC_PHPASS_AUTH: &str = "b178ad0e1634cdb5dc7e4ca863ed83598c4167a91e4396e85d32f491c237356a";
const HMAC_PHPASS_SECURE_AUTH: &str =
    "30a6bd31b9ce73148572415f393481ff91df52d8022259782e5284e27b485fb6";
const HMAC_PHPASS_LOGGED_IN: &str =
    "ad95e0e6a8c1212dbc1b9c8eb9a290fe8692c24622ba339563c9ea9b004f4a02";
const HMAC_BCRYPT_AUTH: &str = "b162ba0f2c98dd29dcbb1bc06ea1f724002c10de1590f90e387caac6cd46fbbc";
const HMAC_BCRYPT_SECURE_AUTH: &str =
    "1592e717df4842799d676980a968616f86fa75be6d5e2485b20dbd4155682249";
const HMAC_BCRYPT_LOGGED_IN: &str =
    "ab58e3f19638f7e81635b9c013889343a8390b9b00f27257a0b29f52ca9b78fd";

fn hstr(text: &str) -> HookValue {
    HookValue::Str(text.to_owned())
}

/// RC2's HMAC, computed here independently of the rules: `wp_hash()` over [`test_salt`] with the `$pass_frag` rule,
/// then `hash_hmac( 'sha256', … )`.
fn sign(login: &str, pass: &str, expiration: &str, token: &str, scheme: &str) -> String {
    let p = pass.as_bytes();
    let frag = if pass.starts_with("$P$") || pass.starts_with("$2y$") {
        &p[8.min(p.len())..12.min(p.len())]
    } else {
        &p[p.len().saturating_sub(4)..]
    };
    let mut data = format!("{login}|").into_bytes();
    data.extend_from_slice(frag);
    data.extend_from_slice(format!("|{expiration}|{token}").as_bytes());
    let key = hmac_hex(b"md5", &data, &test_salt(scheme.as_bytes())).expect("md5");
    let message = format!("{login}|{expiration}|{token}");
    hmac_hex(b"sha256", message.as_bytes(), key.as_bytes()).expect("sha256")
}

/// A session for `token` on `user`, expiring in 14 days, stored as `WP_User_Meta_Session_Tokens` keeps it.
fn store_session(world: &World, user: u64, token: &str) {
    let key = verifier(&Redacted::new(token.as_bytes().to_vec()));
    let mut row = match world.meta.row(user, SESSION_TOKENS) {
        Some(PhpValue::Array(items)) => items,
        _ => Vec::new(),
    };
    row.push((
        k(&key),
        arr(vec![("expiration", PhpValue::Int(NOW + 14 * 86_400))]),
    ));
    world
        .meta
        .rows
        .borrow_mut()
        .retain(|(o, name, _)| !(*o == user && name == SESSION_TOKENS.as_bytes()));
    world.meta.put(user, SESSION_TOKENS, PhpValue::Array(row));
}

/// The five `compact()`ed elements.
fn elements(
    username: &str,
    expiration: &str,
    token: &str,
    hmac: &str,
    scheme: PhpValue,
) -> PhpValue {
    PhpValue::Array(vec![
        (k("username"), s(username)),
        (k("expiration"), s(expiration)),
        (k("token"), s(token)),
        (k("hmac"), s(hmac)),
        (k("scheme"), scheme),
    ])
}

#[test]
fn generate_matches_rc2_bytes() {
    let world = World::new().site().with_users();
    let cases = [
        ("admin", 1, "auth", HMAC_ADMIN_AUTH),
        ("admin", 1, "secure_auth", HMAC_ADMIN_SECURE_AUTH),
        ("admin", 1, "logged_in", HMAC_ADMIN_LOGGED_IN),
        ("phpass", 3, "auth", HMAC_PHPASS_AUTH),
        ("phpass", 3, "secure_auth", HMAC_PHPASS_SECURE_AUTH),
        ("phpass", 3, "logged_in", HMAC_PHPASS_LOGGED_IN),
        ("bcrypt", 5, "auth", HMAC_BCRYPT_AUTH),
        ("bcrypt", 5, "secure_auth", HMAC_BCRYPT_SECURE_AUTH),
        ("bcrypt", 5, "logged_in", HMAC_BCRYPT_LOGGED_IN),
    ];
    for (login, id, scheme, hmac) in cases {
        let cookie = cookies::generate(
            &world.ports(),
            &HookValue::Int(id),
            &HookValue::Int(EXP),
            &hstr(scheme),
            &hstr(TOKEN),
        )
        .expect("generate");
        let expected = format!("{login}|{EXP}|{TOKEN}|{hmac}");
        assert!(
            cookie == s(&expected),
            "cookie mismatch for {login} {scheme}"
        );
        // The independent oracle agrees with PHP's bytes.
        let pass = match login {
            "admin" => ADMIN_PASS,
            "phpass" => PHPASS_PASS,
            _ => BCRYPT_PASS,
        };
        assert!(
            sign(login, pass, &EXP.to_string(), TOKEN, scheme) == hmac,
            "oracle mismatch for {login} {scheme}"
        );
    }
    // wp_hash( $data, $scheme ) went through KeyedHasher, with md5, once per cookie.
    let hashes = world.hasher.0.borrow().clone();
    assert_eq!(hashes.len(), 9);
    assert_eq!(hashes[0], "wp_hash auth md5");
    assert_eq!(hashes[1], "wp_hash secure_auth md5");
    assert_eq!(hashes[2], "wp_hash logged_in md5");

    // apply_filters( 'auth_cookie', $cookie, $user_id, $expiration, $scheme, $token ), whose answer is returned.
    let seen = world.watch("auth_cookie", Some(s("filtered")));
    let cookie = cookies::generate(
        &world.ports(),
        &HookValue::Int(1),
        &HookValue::Int(EXP),
        &hstr("auth"),
        &hstr(TOKEN),
    )
    .expect("generate");
    assert!(cookie == s("filtered"), "the auth_cookie filter's answer");
    {
        let calls = seen.borrow();
        assert_eq!(calls.len(), 1);
        let expected = vec![
            hstr(&format!("admin|{EXP}|{TOKEN}|{HMAC_ADMIN_AUTH}")),
            HookValue::Int(1),
            HookValue::Int(EXP),
            hstr("auth"),
            hstr(TOKEN),
        ];
        assert!(calls[0] == expected, "auth_cookie's arguments");
    }

    // An unknown user: '' and no hook.
    let cookie = cookies::generate(
        &world.ports(),
        &HookValue::Int(99),
        &HookValue::Int(EXP),
        &hstr("auth"),
        &hstr(TOKEN),
    )
    .expect("generate");
    assert_eq!(cookie, s(""));
    assert_eq!(seen.borrow().len(), 1, "no auth_cookie for an unknown user");
}

#[test]
fn generate_creates_a_session_for_a_falsy_token() {
    // ! $token: WP_Session_Tokens::get_instance( $user_id )->create( $expiration ), whose token is signed.
    let world = World::new().site().with_users();
    let trace = world.trace(&["session_token_manager", "attach_session_information"]);
    let cookie = cookies::generate(
        &world.ports(),
        &HookValue::Int(1),
        &HookValue::Int(EXP),
        &hstr("logged_in"),
        &HookValue::Str(String::new()),
    )
    .expect("generate");
    let PhpValue::Str(cookie) = cookie else {
        panic!("generate answered a non-string");
    };
    let parts: Vec<&[u8]> = cookie.split(|b| *b == b'|').collect();
    assert_eq!(parts.len(), 4);
    assert_eq!(parts[0], b"admin");
    assert_eq!(parts[2].len(), 43, "a 43-character token");
    let key = verifier(&Redacted::new(parts[2].to_vec()));
    let all = read(&world, &PhpValue::Int(1)).expect("read");
    assert!(all.get(&key).is_some(), "the new token's session is stored");
    let token = String::from_utf8(parts[2].to_vec()).expect("ASCII");
    assert!(
        sign("admin", ADMIN_PASS, &EXP.to_string(), &token, "logged_in").as_bytes() == parts[3],
        "the new token is signed"
    );
    let names: Vec<String> = trace.borrow().iter().map(|(n, _)| n.clone()).collect();
    assert_eq!(
        names,
        ["session_token_manager", "attach_session_information"]
    );
}

#[test]
fn parse_shapes() {
    let world = World::new().site();
    let ports = world.ports();
    let parse = |cookie: HookValue, scheme: HookValue| cookies::parse(&ports, &cookie, &scheme);

    // A supplied cookie: four parts, compact()ed in order, with the scheme as passed (even '').
    assert_eq!(
        parse(hstr("admin|123|tok|mac"), hstr("auth")).expect("parse"),
        elements("admin", "123", "tok", "mac", s("auth"))
    );
    assert_eq!(
        parse(hstr("admin|123|tok|mac"), hstr("")).expect("parse"),
        elements("admin", "123", "tok", "mac", s(""))
    );
    assert_eq!(
        parse(hstr("a||c|"), HookValue::Null).expect("parse"),
        elements("a", "", "c", "", PhpValue::Null)
    );
    // Not exactly four parts.
    for bad in ["admin|123|tok", "admin|123|tok|mac|extra", "nopipes"] {
        assert_eq!(
            parse(hstr(bad), hstr("auth")).expect("parse"),
            PhpValue::Bool(false),
            "{bad}"
        );
    }
    // A non-empty int is explode()d as its string.
    assert_eq!(
        parse(HookValue::Int(5), hstr("auth")).expect("parse"),
        PhpValue::Bool(false)
    );
    // An array is explode()'s TypeError.
    match parse(to_hook_value(&arr(vec![("a", s("b"))])), hstr("auth")) {
        Err(UserError::Type(message)) => assert_eq!(
            message,
            "explode(): Argument #2 ($string) must be of type string, array given"
        ),
        other => panic!("not a TypeError: {other:?}"),
    }

    // An empty cookie is read from $_COOKIE under the scheme's constant.
    let hash = "dab521de65f9250b4cca7383feef67dc";
    let jar = &world.server.cookies;
    jar.borrow_mut()
        .insert(format!("wordpress_{hash}"), s("u|1|t|h"));
    jar.borrow_mut()
        .insert(format!("wordpress_sec_{hash}"), s("u|2|t|h"));
    jar.borrow_mut()
        .insert(format!("wordpress_logged_in_{hash}"), s("u|3|t|h"));
    assert_eq!(
        parse(hstr(""), hstr("auth")).expect("parse"),
        elements("u", "1", "t", "h", s("auth"))
    );
    assert_eq!(
        parse(HookValue::Null, hstr("secure_auth")).expect("parse"),
        elements("u", "2", "t", "h", s("secure_auth"))
    );
    assert_eq!(
        parse(HookValue::Int(0), hstr("logged_in")).expect("parse"),
        elements("u", "3", "t", "h", s("logged_in"))
    );
    // switch compares loosely: true == 'auth'.
    assert_eq!(
        parse(hstr(""), HookValue::Bool(true)).expect("parse"),
        elements("u", "1", "t", "h", PhpValue::Bool(true))
    );
    // Any other scheme: is_ssl() picks the cookie and rewrites the scheme.
    assert_eq!(
        parse(hstr(""), hstr("")).expect("parse"),
        elements("u", "1", "t", "h", s("auth"))
    );
    assert_eq!(
        parse(hstr(""), hstr("nonce")).expect("parse"),
        elements("u", "1", "t", "h", s("auth"))
    );
    world.server.ssl.set(true);
    assert_eq!(
        parse(hstr(""), hstr("")).expect("parse"),
        elements("u", "2", "t", "h", s("secure_auth"))
    );
    world.server.ssl.set(false);
    // An empty() $_COOKIE value, or none: false.
    jar.borrow_mut().insert(format!("wordpress_{hash}"), s("0"));
    assert_eq!(
        parse(hstr(""), hstr("auth")).expect("parse"),
        PhpValue::Bool(false)
    );
    jar.borrow_mut().clear();
    assert_eq!(
        parse(hstr(""), hstr("logged_in")).expect("parse"),
        PhpValue::Bool(false)
    );
}

/// The six hooks `wp_validate_auth_cookie()` can end with.
const VALIDATE_HOOKS: [&str; 6] = [
    "auth_cookie_malformed",
    "auth_cookie_expired",
    "auth_cookie_bad_username",
    "auth_cookie_bad_hash",
    "auth_cookie_bad_session_token",
    "auth_cookie_valid",
];

/// One `wp_validate_auth_cookie()` edge: the cookie, the request, and what RC2 answers and fires.
struct Edge {
    name: &'static str,
    cookie: String,
    method: Option<&'static str>,
    ajax: bool,
    result: PhpValue,
    hook: &'static str,
    grace: bool,
}

fn cookie_for(
    login: &str,
    hash_login: &str,
    pass: &str,
    expiration: i64,
    token: &str,
    scheme: &str,
) -> String {
    let exp = expiration.to_string();
    format!(
        "{login}|{exp}|{token}|{}",
        sign(hash_login, pass, &exp, token, scheme)
    )
}

#[test]
fn validate_edges() {
    // Review Focus 2, as Task 2 recorded each case from RC2 (validate_edges_*): each is refused, or accepted, with
    // its hook and that hook's arguments.
    let world = World::new().site().with_users();
    for id in [1, 3, 4, 5] {
        store_session(&world, id, TOKEN);
    }
    let good = |login: &str, pass: &str| cookie_for(login, login, pass, EXP, TOKEN, "auth");
    let mut tampered = good("admin", ADMIN_PASS);
    let last = tampered.pop().expect("a character");
    tampered.push(if last == '0' { '1' } else { '0' });
    let get = Some("GET");
    let post = Some("POST");
    let edges = vec![
        Edge {
            name: "valid",
            cookie: good("admin", ADMIN_PASS),
            method: get,
            ajax: false,
            result: PhpValue::Int(1),
            hook: "auth_cookie_valid",
            grace: false,
        },
        Edge {
            name: "three parts",
            cookie: format!("admin|{EXP}|{TOKEN}"),
            method: get,
            ajax: false,
            result: PhpValue::Bool(false),
            hook: "auth_cookie_malformed",
            grace: false,
        },
        Edge {
            name: "five parts",
            cookie: format!("{}|x", good("admin", ADMIN_PASS)),
            method: get,
            ajax: false,
            result: PhpValue::Bool(false),
            hook: "auth_cookie_malformed",
            grace: false,
        },
        // get_user_by( 'login' ) ignores case, so a cookie signed for "Admin" is good, as RC2 records...
        Edge {
            name: "other case, signed for it",
            cookie: cookie_for("Admin", "Admin", ADMIN_PASS, EXP, TOKEN, "auth"),
            method: get,
            ajax: false,
            result: PhpValue::Int(1),
            hook: "auth_cookie_valid",
            grace: false,
        },
        // ...and a cookie for "admin" with its username's case changed is refused.
        Edge {
            name: "other case",
            cookie: cookie_for("Admin", "admin", ADMIN_PASS, EXP, TOKEN, "auth"),
            method: get,
            ajax: false,
            result: PhpValue::Bool(false),
            hook: "auth_cookie_bad_hash",
            grace: false,
        },
        Edge {
            name: "unknown user",
            cookie: good("nobody", ADMIN_PASS),
            method: get,
            ajax: false,
            result: PhpValue::Bool(false),
            hook: "auth_cookie_bad_username",
            grace: false,
        },
        Edge {
            name: "one second past",
            cookie: cookie_for("admin", "admin", ADMIN_PASS, NOW - 1, TOKEN, "auth"),
            method: get,
            ajax: false,
            result: PhpValue::Bool(false),
            hook: "auth_cookie_expired",
            grace: false,
        },
        Edge {
            name: "one second past, POST",
            cookie: cookie_for("admin", "admin", ADMIN_PASS, NOW - 1, TOKEN, "auth"),
            method: post,
            ajax: false,
            result: PhpValue::Int(1),
            hook: "auth_cookie_valid",
            grace: true,
        },
        Edge {
            name: "HMAC off by one character",
            cookie: tampered,
            method: get,
            ajax: false,
            result: PhpValue::Bool(false),
            hook: "auth_cookie_bad_hash",
            grace: false,
        },
        Edge {
            name: "destroyed session",
            cookie: cookie_for("admin", "admin", ADMIN_PASS, EXP, OTHER_TOKEN, "auth"),
            method: get,
            ajax: false,
            result: PhpValue::Bool(false),
            hook: "auth_cookie_bad_session_token",
            grace: false,
        },
        Edge {
            name: "phpass pass_frag",
            cookie: good("phpass", PHPASS_PASS),
            method: get,
            ajax: false,
            result: PhpValue::Int(3),
            hook: "auth_cookie_valid",
            grace: false,
        },
        Edge {
            name: "phpass with the last four",
            cookie: format!(
                "phpass|{EXP}|{TOKEN}|{}",
                sign("phpass", "xxxxxxxx0123", &EXP.to_string(), TOKEN, "auth")
            ),
            method: get,
            ajax: false,
            result: PhpValue::Bool(false),
            hook: "auth_cookie_bad_hash",
            grace: false,
        },
        Edge {
            name: "bcrypt pass_frag",
            cookie: good("bcrypt", BCRYPT_PASS),
            method: get,
            ajax: false,
            result: PhpValue::Int(5),
            hook: "auth_cookie_valid",
            grace: false,
        },
        Edge {
            name: "bcrypt with the last four",
            cookie: format!(
                "bcrypt|{EXP}|{TOKEN}|{}",
                sign("bcrypt", "xxxxxxxx1234", &EXP.to_string(), TOKEN, "auth")
            ),
            method: get,
            ajax: false,
            result: PhpValue::Bool(false),
            hook: "auth_cookie_bad_hash",
            grace: false,
        },
        Edge {
            name: "md5 pass_frag",
            cookie: good("md5user", "5f4dcc3b5aa765d61d8327deb882cf99"),
            method: get,
            ajax: false,
            result: PhpValue::Int(4),
            hook: "auth_cookie_valid",
            grace: false,
        },
        Edge {
            name: "59 minutes past, GET",
            cookie: cookie_for("admin", "admin", ADMIN_PASS, NOW - 3_540, TOKEN, "auth"),
            method: get,
            ajax: false,
            result: PhpValue::Bool(false),
            hook: "auth_cookie_expired",
            grace: false,
        },
        Edge {
            name: "59 minutes past, POST",
            cookie: cookie_for("admin", "admin", ADMIN_PASS, NOW - 3_540, TOKEN, "auth"),
            method: post,
            ajax: false,
            result: PhpValue::Int(1),
            hook: "auth_cookie_valid",
            grace: true,
        },
        Edge {
            name: "59 minutes past, Ajax",
            cookie: cookie_for("admin", "admin", ADMIN_PASS, NOW - 3_540, TOKEN, "auth"),
            method: get,
            ajax: true,
            result: PhpValue::Int(1),
            hook: "auth_cookie_valid",
            grace: true,
        },
        Edge {
            name: "an hour and a second past, POST",
            cookie: cookie_for("admin", "admin", ADMIN_PASS, NOW - 3_601, TOKEN, "auth"),
            method: post,
            ajax: false,
            result: PhpValue::Bool(false),
            hook: "auth_cookie_expired",
            grace: false,
        },
        Edge {
            name: "no REQUEST_METHOD",
            cookie: good("admin", ADMIN_PASS),
            method: None,
            ajax: false,
            result: PhpValue::Int(1),
            hook: "auth_cookie_valid",
            grace: false,
        },
    ];

    let trace = world.trace(&VALIDATE_HOOKS);
    for edge in edges {
        trace.borrow_mut().clear();
        world.server.globals.borrow_mut().clear();
        world.ajax.0.set(edge.ajax);
        let mut server = world.server.server.borrow_mut();
        server.remove("REQUEST_METHOD");
        if let Some(method) = edge.method {
            server.insert("REQUEST_METHOD".into(), s(method));
        }
        drop(server);

        let cookie = hstr(&edge.cookie);
        let answer = cookies::validate(&world.ports(), &cookie, &hstr("auth")).expect(edge.name);
        assert_eq!(answer, edge.result, "{}: the answer", edge.name);

        let fired = trace.borrow();
        assert_eq!(fired.len(), 1, "{}: one hook", edge.name);
        assert_eq!(fired[0].0, edge.hook, "{}: the hook", edge.name);
        let args = &fired[0].1;
        if edge.hook == "auth_cookie_malformed" {
            assert!(
                args == &vec![cookie.clone(), hstr("auth")],
                "{}: ( $cookie, $scheme )",
                edge.name
            );
        } else {
            let parts: Vec<&str> = edge.cookie.split('|').collect();
            let expected = elements(parts[0], parts[1], parts[2], parts[3], s("auth"));
            assert!(
                args[0] == to_hook_value(&expected),
                "{}: the cookie elements",
                edge.name
            );
            if edge.hook == "auth_cookie_valid" {
                assert_eq!(args.len(), 2, "{}: ( $cookie_elements, $user )", edge.name);
                let user = from_hook_value(&args[1]).expect("a plain user");
                assert_eq!(*field(&user, "ID"), edge.result, "{}: the user", edge.name);
            } else {
                assert_eq!(args.len(), 1, "{}: ( $cookie_elements )", edge.name);
            }
        }
        drop(fired);
        let grace = world
            .server
            .globals
            .borrow()
            .get("login_grace_period")
            .cloned();
        assert_eq!(
            grace,
            edge.grace.then_some(HookValue::Int(1)),
            "{}: login_grace_period",
            edge.name
        );
    }

    // A cookie made before the user's password changed is refused.
    world
        .server
        .server
        .borrow_mut()
        .insert("REQUEST_METHOD".into(), s("GET"));
    let before = hstr(&good("admin", ADMIN_PASS));
    world.users.set_pass(
        1,
        "$wp$2y$10$abcdefghijklmnopqrstuuCHANGEDCHANGEDCHANGEDCHANGEDnew4",
    );
    trace.borrow_mut().clear();
    let answer = cookies::validate(&world.ports(), &before, &hstr("auth")).expect("validate");
    assert_eq!(answer, PhpValue::Bool(false));
    assert_eq!(trace.borrow()[0].0, "auth_cookie_bad_hash");

    // The session check ran through session_token_manager and the user meta, as WP_Session_Tokens::verify() does.
    world.users.set_pass(1, ADMIN_PASS);
    let managers = world.watch("session_token_manager", None);
    cookies::validate(
        &world.ports(),
        &hstr(&good("admin", ADMIN_PASS)),
        &hstr("auth"),
    )
    .expect("validate");
    assert_eq!(managers.borrow().len(), 1);
    assert!(
        world
            .log()
            .contains(&"get user 1 session_tokens".to_owned())
    );

    // wp_validate_auth_cookie() reaches wp_parse_auth_cookie() for an empty cookie, which reads $_COOKIE.
    let logged_in = cookie_for("admin", "admin", ADMIN_PASS, EXP, TOKEN, "logged_in");
    world.server.cookies.borrow_mut().insert(
        "wordpress_logged_in_dab521de65f9250b4cca7383feef67dc".into(),
        s(&logged_in),
    );
    let answer =
        cookies::validate(&world.ports(), &hstr(""), &hstr("logged_in")).expect("validate");
    assert_eq!(answer, PhpValue::Int(1));
}

#[test]
fn validate_refuses_stand_in_key() {
    // Fail closed: when this request's key for the scheme is a phase 6 stand-in, a cookie whose HMAC matches is
    // still refused, with the bad-hash hook a plain mismatch fires.
    let world = World::new().site().with_users();
    store_session(&world, 1, TOKEN);
    world
        .server
        .server
        .borrow_mut()
        .insert("REQUEST_METHOD".into(), s("GET"));
    world.flags.0.borrow_mut().push(b"auth".to_vec());
    let trace = world.trace(&VALIDATE_HOOKS);

    let auth = hstr(&cookie_for(
        "admin", "admin", ADMIN_PASS, EXP, TOKEN, "auth",
    ));
    let answer = cookies::validate(&world.ports(), &auth, &hstr("auth")).expect("validate");
    assert_eq!(answer, PhpValue::Bool(false));
    let names: Vec<String> = trace.borrow().iter().map(|(n, _)| n.clone()).collect();
    assert_eq!(names, ["auth_cookie_bad_hash"]);
    assert!(
        world.log().iter().all(|l| !l.starts_with("get user")),
        "no session is read"
    );

    // Another scheme's real key still signs in.
    trace.borrow_mut().clear();
    let logged_in = hstr(&cookie_for(
        "admin",
        "admin",
        ADMIN_PASS,
        EXP,
        TOKEN,
        "logged_in",
    ));
    let answer =
        cookies::validate(&world.ports(), &logged_in, &hstr("logged_in")).expect("validate");
    assert_eq!(answer, PhpValue::Int(1));
}

/// One `setcookie()` call as a tuple a failure may print: the value is left out.
fn shape(cookie: &SetCookie) -> (String, i64, String, String, bool, bool) {
    (
        String::from_utf8_lossy(&cookie.name).into_owned(),
        cookie.expires,
        String::from_utf8_lossy(&cookie.path).into_owned(),
        String::from_utf8_lossy(&cookie.domain).into_owned(),
        cookie.secure,
        cookie.httponly,
    )
}

fn names(trace: &Trace) -> Vec<String> {
    trace.borrow().iter().map(|(n, _)| n.clone()).collect()
}

fn args_of(trace: &Trace, hook: &str) -> Vec<HookValue> {
    trace
        .borrow()
        .iter()
        .find(|(n, _)| n == hook)
        .map(|(_, a)| a.clone())
        .expect("the hook fired")
}

const SET_HOOKS: [&str; 9] = [
    "auth_cookie_expiration",
    "secure_auth_cookie",
    "secure_logged_in_cookie",
    "session_token_manager",
    "attach_session_information",
    "auth_cookie",
    "set_auth_cookie",
    "set_logged_in_cookie",
    "send_auth_cookies",
];

const HASH: &str = "dab521de65f9250b4cca7383feef67dc";

#[test]
fn set_calls_in_rc2_order() {
    let auth = format!("wordpress_{HASH}");
    let sec = format!("wordpress_sec_{HASH}");
    let logged = format!("wordpress_logged_in_{HASH}");

    // The default: remember false, secure '' over HTTP, a new session; three cookies, as set_cookie_default records.
    let world = World::new().site().with_users();
    let trace = world.trace(&SET_HOOKS);
    cookies::set(
        &world.ports(),
        &HookValue::Int(1),
        &HookValue::Bool(false),
        &hstr(""),
        &hstr(""),
    )
    .expect("set");
    assert_eq!(
        names(&trace),
        [
            "auth_cookie_expiration",
            "secure_auth_cookie",
            "secure_logged_in_cookie",
            "session_token_manager",
            "attach_session_information",
            "auth_cookie",
            "auth_cookie",
            "set_auth_cookie",
            "set_logged_in_cookie",
            "send_auth_cookies",
        ]
    );
    assert_eq!(
        args_of(&trace, "auth_cookie_expiration"),
        [
            HookValue::Int(172_800),
            HookValue::Int(1),
            HookValue::Bool(false)
        ]
    );
    assert_eq!(
        args_of(&trace, "secure_auth_cookie"),
        [HookValue::Bool(false), HookValue::Int(1)]
    );
    assert_eq!(
        args_of(&trace, "secure_logged_in_cookie"),
        [
            HookValue::Bool(false),
            HookValue::Int(1),
            HookValue::Bool(false)
        ]
    );
    let generated: Vec<String> = world
        .log()
        .into_iter()
        .filter(|l| l.starts_with("generate_auth_cookie"))
        .collect();
    assert_eq!(
        generated,
        [
            "generate_auth_cookie auth",
            "generate_auth_cookie logged_in"
        ]
    );

    let set_auth = args_of(&trace, "set_auth_cookie");
    let set_logged_in = args_of(&trace, "set_logged_in_cookie");
    let send = args_of(&trace, "send_auth_cookies");
    let token = set_auth[5].clone();
    let HookValue::Str(token_text) = &token else {
        panic!("the token is a string");
    };
    assert_eq!(token_text.len(), 43);
    let auth_value = format!(
        "admin|{EXP}|{token_text}|{}",
        sign("admin", ADMIN_PASS, &EXP.to_string(), token_text, "auth")
    );
    let logged_value = format!(
        "admin|{EXP}|{token_text}|{}",
        sign(
            "admin",
            ADMIN_PASS,
            &EXP.to_string(),
            token_text,
            "logged_in"
        )
    );
    assert!(
        set_auth
            == vec![
                hstr(&auth_value),
                HookValue::Int(0),
                HookValue::Int(EXP),
                HookValue::Int(1),
                hstr("auth"),
                token.clone()
            ],
        "set_auth_cookie( $auth_cookie, $expire, $expiration, $user_id, $scheme, $token )"
    );
    assert!(
        set_logged_in
            == vec![
                hstr(&logged_value),
                HookValue::Int(0),
                HookValue::Int(EXP),
                HookValue::Int(1),
                hstr("logged_in"),
                token.clone()
            ],
        "set_logged_in_cookie( … 'logged_in', $token )"
    );
    assert!(
        send == vec![
            HookValue::Bool(true),
            HookValue::Int(0),
            HookValue::Int(EXP),
            HookValue::Int(1),
            hstr("auth"),
            token.clone()
        ],
        "send_auth_cookies( true, $expire, $expiration, $user_id, $scheme, $token )"
    );
    let sent = world.cookies();
    assert_eq!(
        sent.iter().map(shape).collect::<Vec<_>>(),
        [
            (
                auth.clone(),
                0,
                "/wp-content/plugins".into(),
                String::new(),
                false,
                true
            ),
            (
                auth.clone(),
                0,
                "/wp-admin".into(),
                String::new(),
                false,
                true
            ),
            (logged.clone(), 0, "/".into(), String::new(), false, true),
        ]
    );
    assert!(
        sent[0].value == auth_value.as_bytes() && sent[1].value == auth_value.as_bytes(),
        "the auth cookie's value"
    );
    assert!(
        sent[2].value == logged_value.as_bytes(),
        "the logged-in cookie's value"
    );
    // The session is stored under the token's verifier.
    let all = read(&world, &PhpValue::Int(1)).expect("read");
    assert!(
        all.get(&verifier(&Redacted::new(token_text.as_bytes().to_vec())))
            .is_some()
    );

    // Remembered: 14 days, and $expire 12 hours later.
    let world = World::new().site().with_users();
    let trace = world.trace(&SET_HOOKS);
    cookies::set(
        &world.ports(),
        &HookValue::Int(1),
        &HookValue::Bool(true),
        &hstr(""),
        &hstr(""),
    )
    .expect("set");
    let expiration = NOW + 14 * 86_400;
    let expire = expiration + 12 * 3_600;
    assert_eq!(
        args_of(&trace, "auth_cookie_expiration"),
        [
            HookValue::Int(1_209_600),
            HookValue::Int(1),
            HookValue::Bool(true)
        ]
    );
    assert_eq!(
        args_of(&trace, "set_auth_cookie")[1..3],
        [HookValue::Int(expire), HookValue::Int(expiration)]
    );
    assert!(
        world.cookies().iter().all(|c| c.expires == expire),
        "every cookie expires at $expire"
    );

    // Secure with an https home: every cookie is secure.
    let world = World::new().site().with_users();
    world
        .options
        .values
        .borrow_mut()
        .insert("home".into(), s("https://example.org"));
    let trace = world.trace(&SET_HOOKS);
    cookies::set(
        &world.ports(),
        &HookValue::Int(1),
        &HookValue::Bool(false),
        &HookValue::Bool(true),
        &hstr(""),
    )
    .expect("set");
    assert_eq!(
        args_of(&trace, "secure_logged_in_cookie"),
        [
            HookValue::Bool(true),
            HookValue::Int(1),
            HookValue::Bool(true)
        ]
    );
    assert_eq!(args_of(&trace, "set_auth_cookie")[4], hstr("secure_auth"));
    assert_eq!(
        world.cookies().iter().map(shape).collect::<Vec<_>>(),
        [
            (
                sec.clone(),
                0,
                "/wp-content/plugins".into(),
                String::new(),
                true,
                true
            ),
            (
                sec.clone(),
                0,
                "/wp-admin".into(),
                String::new(),
                true,
                true
            ),
            (logged.clone(), 0, "/".into(), String::new(), true, true),
        ]
    );

    // Secure with an http home: the logged-in cookie isn't.
    let world = World::new().site().with_users();
    cookies::set(
        &world.ports(),
        &HookValue::Int(1),
        &HookValue::Bool(false),
        &HookValue::Bool(true),
        &hstr(""),
    )
    .expect("set");
    let flags: Vec<bool> = world.cookies().iter().map(|c| c.secure).collect();
    assert_eq!(flags, [true, true, false]);

    // secure '' takes is_ssl().
    let world = World::new().site().with_users();
    world.server.ssl.set(true);
    cookies::set(
        &world.ports(),
        &HookValue::Int(1),
        &HookValue::Bool(false),
        &hstr(""),
        &hstr(""),
    )
    .expect("set");
    assert_eq!(shape(&world.cookies()[0]).0, sec);

    // A filter's answers are what the cookies use.
    let world = World::new().site().with_users();
    world.watch("auth_cookie_expiration", Some(PhpValue::Int(100)));
    world.watch("secure_auth_cookie", Some(PhpValue::Bool(true)));
    world.watch("secure_logged_in_cookie", Some(s("yes")));
    cookies::set(
        &world.ports(),
        &HookValue::Int(1),
        &HookValue::Bool(true),
        &HookValue::Bool(false),
        &hstr(""),
    )
    .expect("set");
    assert_eq!(
        world.cookies().iter().map(shape).collect::<Vec<_>>(),
        [
            (
                sec.clone(),
                NOW + 100 + 43_200,
                "/wp-content/plugins".into(),
                String::new(),
                true,
                true
            ),
            (
                sec.clone(),
                NOW + 100 + 43_200,
                "/wp-admin".into(),
                String::new(),
                true,
                true
            ),
            (
                logged.clone(),
                NOW + 100 + 43_200,
                "/".into(),
                String::new(),
                true,
                true
            ),
        ]
    );

    // A token passed in: no session is created, and the cookies carry it.
    let world = World::new().site().with_users();
    let trace = world.trace(&SET_HOOKS);
    cookies::set(
        &world.ports(),
        &HookValue::Int(1),
        &HookValue::Bool(false),
        &hstr(""),
        &hstr(TOKEN),
    )
    .expect("set");
    assert!(
        !names(&trace).iter().any(|n| n == "session_token_manager"),
        "no session is created"
    );
    assert!(
        args_of(&trace, "set_auth_cookie")[5] == hstr(TOKEN),
        "the token passed in"
    );

    // COOKIEPATH !== SITECOOKIEPATH: a fourth cookie at SITECOOKIEPATH, as set_cookie_paths_constants records.
    let world = World::new();
    world
        .constants
        .0
        .borrow_mut()
        .insert("COOKIEPATH".into(), s("/blog/"));
    world
        .constants
        .0
        .borrow_mut()
        .insert("SITECOOKIEPATH".into(), s("/"));
    world
        .constants
        .0
        .borrow_mut()
        .insert("COOKIE_DOMAIN".into(), s(".example.org"));
    let world = world.site().with_users();
    cookies::set(
        &world.ports(),
        &HookValue::Int(1),
        &HookValue::Bool(false),
        &hstr(""),
        &hstr(""),
    )
    .expect("set");
    assert_eq!(
        world.cookies().iter().map(shape).collect::<Vec<_>>(),
        [
            (
                auth.clone(),
                0,
                "/wp-content/plugins".into(),
                ".example.org".into(),
                false,
                true
            ),
            (
                auth.clone(),
                0,
                "/wp-admin".into(),
                ".example.org".into(),
                false,
                true
            ),
            (
                logged.clone(),
                0,
                "/blog/".into(),
                ".example.org".into(),
                false,
                true
            ),
            (
                logged.clone(),
                0,
                "/".into(),
                ".example.org".into(),
                false,
                true
            ),
        ]
    );

    // send_auth_cookies false: the actions still fire, and no cookie is sent.
    let world = World::new().site().with_users();
    world.watch("send_auth_cookies", Some(PhpValue::Bool(false)));
    let trace = world.trace(&["set_auth_cookie", "set_logged_in_cookie"]);
    cookies::set(
        &world.ports(),
        &HookValue::Int(1),
        &HookValue::Bool(false),
        &hstr(""),
        &hstr(""),
    )
    .expect("set");
    assert_eq!(names(&trace), ["set_auth_cookie", "set_logged_in_cookie"]);
    assert!(world.cookies().is_empty(), "no setcookie()");
}

#[test]
fn clear_seventeen() {
    let world = World::new();
    world
        .constants
        .0
        .borrow_mut()
        .insert("COOKIE_DOMAIN".into(), s(".example.org"));
    let world = world.site();
    world.current.0.set(7);
    let trace = world.trace(&["clear_auth_cookie", "send_auth_cookies"]);
    cookies::clear(&world.ports()).expect("clear");
    assert_eq!(names(&trace), ["clear_auth_cookie", "send_auth_cookies"]);
    // do_action( 'clear_auth_cookie' ): the Hook API passes WordPress's lone '' to a hook fired with no argument.
    assert_eq!(args_of(&trace, "clear_auth_cookie"), [hstr("")]);
    assert_eq!(
        args_of(&trace, "send_auth_cookies"),
        [
            HookValue::Bool(true),
            HookValue::Int(0),
            HookValue::Int(0),
            HookValue::Int(0),
            hstr(""),
            hstr("")
        ]
    );

    let past = NOW - 365 * 86_400;
    let d = ".example.org".to_owned();
    let c = |name: &str, path: &str, domain: &str| {
        (
            name.to_owned(),
            past,
            path.to_owned(),
            domain.to_owned(),
            false,
            false,
        )
    };
    let auth = format!("wordpress_{HASH}");
    let sec = format!("wordpress_sec_{HASH}");
    let logged = format!("wordpress_logged_in_{HASH}");
    let user = format!("wordpressuser_{HASH}");
    let pass = format!("wordpresspass_{HASH}");
    let postpass = format!("wp-postpass_{HASH}");
    let sent = world.cookies();
    assert_eq!(
        sent.iter().map(shape).collect::<Vec<_>>(),
        [
            c(&auth, "/wp-admin", &d),
            c(&sec, "/wp-admin", &d),
            c(&auth, "/wp-content/plugins", &d),
            c(&sec, "/wp-content/plugins", &d),
            c(&logged, "/", &d),
            c(&logged, "/", &d),
            c("wp-settings-7", "/", ""),
            c("wp-settings-time-7", "/", ""),
            c(&auth, "/", &d),
            c(&auth, "/", &d),
            c(&sec, "/", &d),
            c(&sec, "/", &d),
            c(&user, "/", &d),
            c(&pass, "/", &d),
            c(&user, "/", &d),
            c(&pass, "/", &d),
            c(&postpass, "/", &d),
        ]
    );
    assert!(sent.iter().all(|c| c.value == b" "), "every value is ' '");

    // send_auth_cookies false: clear_auth_cookie still fires, and nothing is sent.
    let world = World::new().site();
    world.watch("send_auth_cookies", Some(PhpValue::Bool(false)));
    let trace = world.trace(&["clear_auth_cookie"]);
    cookies::clear(&world.ports()).expect("clear");
    assert_eq!(names(&trace), ["clear_auth_cookie"]);
    assert!(world.cookies().is_empty());
}

/// What the constants come to: each name and its value as a string (`null` for PHP's null).
fn defined(list: &[(&'static str, PhpValue)]) -> Vec<(String, String)> {
    list.iter()
        .map(|(n, v)| {
            let text = match v {
                PhpValue::Str(b) => String::from_utf8_lossy(b).into_owned(),
                PhpValue::Null => "null".into(),
                other => panic!("{n} is not a string: {other:?}"),
            };
            ((*n).to_owned(), text)
        })
        .collect()
}

fn pairs(list: &[(&str, &str)]) -> Vec<(String, String)> {
    list.iter()
        .map(|(n, v)| ((*n).to_owned(), (*v).to_owned()))
        .collect()
}

/// A world for the constants: `home`, `siteurl` (also the network's), and `WP_PLUGIN_URL` unless `None`.
fn constants_world(home: &str, siteurl: &str, plugin_url: Option<&str>) -> Rc<World> {
    let world = World::new();
    world
        .options
        .values
        .borrow_mut()
        .insert("home".into(), s(home));
    world
        .options
        .values
        .borrow_mut()
        .insert("siteurl".into(), s(siteurl));
    world
        .network
        .values
        .borrow_mut()
        .insert("siteurl".into(), s(siteurl));
    if let Some(url) = plugin_url {
        world
            .constants
            .0
            .borrow_mut()
            .insert("WP_PLUGIN_URL".into(), s(url));
    }
    world
}

/// The 13 constants `wp_cookie_constants()` defines over `hash`, `cookiepath`, `sitecookiepath`, `admin` and
/// `domain`, in its order.
fn single_list(
    hash: &str,
    cookiepath: &str,
    sitecookiepath: &str,
    admin: &str,
    plugins: &str,
    domain: &str,
) -> Vec<(String, String)> {
    pairs(&[
        ("COOKIEHASH", hash),
        ("USER_COOKIE", &format!("wordpressuser_{hash}")),
        ("PASS_COOKIE", &format!("wordpresspass_{hash}")),
        ("AUTH_COOKIE", &format!("wordpress_{hash}")),
        ("SECURE_AUTH_COOKIE", &format!("wordpress_sec_{hash}")),
        ("LOGGED_IN_COOKIE", &format!("wordpress_logged_in_{hash}")),
        ("TEST_COOKIE", "wordpress_test_cookie"),
        ("COOKIEPATH", cookiepath),
        ("SITECOOKIEPATH", sitecookiepath),
        ("ADMIN_COOKIE_PATH", admin),
        ("PLUGINS_COOKIE_PATH", plugins),
        ("COOKIE_DOMAIN", domain),
        ("RECOVERY_MODE_COOKIE", &format!("wordpress_rec_{hash}")),
    ])
}

#[test]
fn constants_single_and_multisite() {
    let plugins = Some("http://example.org/wp-content/plugins");

    // constants_single: every row of the table, in wp_cookie_constants()' order.
    let world = constants_world("http://example.org", "http://example.org", plugins);
    let list = cookie_constants(&world.ports()).expect("constants");
    assert_eq!(
        defined(&list),
        single_list(HASH, "/", "/", "/wp-admin", "/wp-content/plugins", "")
    );

    // constants_single_paths: the origin is stripped case-insensitively; home and siteurl differ. (The recording
    // stored home with a trailing slash, which sanitize_option() untrailingslashit()s, so get_option() answers none.)
    let world = constants_world("https://example.org/blog", "http://Example.org/wp", plugins);
    let list = cookie_constants(&world.ports()).expect("constants");
    assert_eq!(
        defined(&list),
        single_list(
            "f2d44c229542663d92cc38bd6ae0c004",
            "/blog/",
            "/wp/",
            "/wp/wp-admin",
            "/wp-content/plugins",
            ""
        )
    );

    // No siteurl: COOKIEHASH is ''.
    let world = constants_world("http://example.org", "", plugins);
    let list = cookie_constants(&world.ports()).expect("constants");
    assert_eq!(defined(&list)[0], ("COOKIEHASH".to_owned(), String::new()));
    assert_eq!(
        defined(&list)[3],
        ("AUTH_COOKIE".to_owned(), "wordpress_".to_owned())
    );

    // constants_predefined: constants from wp-config.php win, are skipped, and feed the rest.
    let world = constants_world(
        "http://example.org",
        "http://example.org",
        Some("https://cdn.example.org/assets/plugins"),
    );
    for (name, value) in [
        ("COOKIEHASH", "compathash"),
        ("COOKIEPATH", "/custom/"),
        ("SITECOOKIEPATH", "/site/"),
        ("ADMIN_COOKIE_PATH", "/site/admin"),
        ("COOKIE_DOMAIN", ".example.net"),
        ("LOGGED_IN_COOKIE", "compat_logged_in"),
    ] {
        world.constants.0.borrow_mut().insert(name.into(), s(value));
    }
    let list = cookie_constants(&world.ports()).expect("constants");
    assert_eq!(
        defined(&list),
        pairs(&[
            ("USER_COOKIE", "wordpressuser_compathash"),
            ("PASS_COOKIE", "wordpresspass_compathash"),
            ("AUTH_COOKIE", "wordpress_compathash"),
            ("SECURE_AUTH_COOKIE", "wordpress_sec_compathash"),
            ("TEST_COOKIE", "wordpress_test_cookie"),
            ("PLUGINS_COOKIE_PATH", "/assets/plugins"),
            ("RECOVERY_MODE_COOKIE", "wordpress_rec_compathash"),
        ])
    );
    // Run again after defining them: nothing is left to define.
    for (name, value) in &list {
        world.constants.define(name, value).expect("define");
    }
    assert!(
        cookie_constants(&world.ports())
            .expect("constants")
            .is_empty()
    );

    // WP_PLUGIN_URL undefined: derived as wp_plugin_directory_constants() would, from WP_CONTENT_URL...
    let world = constants_world("http://example.org", "http://example.org", None);
    world.constants.0.borrow_mut().insert(
        "WP_CONTENT_URL".into(),
        s("https://cdn.example.org/content"),
    );
    let list = defined(&cookie_constants(&world.ports()).expect("constants"));
    assert_eq!(
        list[10],
        (
            "PLUGINS_COOKIE_PATH".to_owned(),
            "/content/plugins".to_owned()
        )
    );
    assert!(
        !world
            .constants
            .is_defined("WP_PLUGIN_URL")
            .expect("defined"),
        "WP_PLUGIN_URL is another area's"
    );
    // ...or from siteurl.
    let world = constants_world("http://example.org", "http://example.org/sub", None);
    let list = defined(&cookie_constants(&world.ports()).expect("constants"));
    assert_eq!(
        list[10],
        (
            "PLUGINS_COOKIE_PATH".to_owned(),
            "/sub/wp-content/plugins".to_owned()
        )
    );

    // Multisite: ms_cookie_constants() first, then wp_cookie_constants() for the rest.
    let ms = |home: &str, siteurl: &str, subdomain: bool, network: Network| {
        let world = constants_world(home, siteurl, plugins);
        world.sites.multisite.set(true);
        world.sites.subdomain.set(subdomain);
        *world.sites.network.borrow_mut() = Some(network);
        world
    };
    let network = |path: &str, domain: &str, cookie_domain: &str| Network {
        path: path.into(),
        domain: domain.into(),
        cookie_domain: cookie_domain.into(),
    };
    let rest = |hash: &str, domain: Option<&str>| {
        let mut list = pairs(&[
            ("COOKIEHASH", hash),
            ("USER_COOKIE", &format!("wordpressuser_{hash}")),
            ("PASS_COOKIE", &format!("wordpresspass_{hash}")),
            ("AUTH_COOKIE", &format!("wordpress_{hash}")),
            ("SECURE_AUTH_COOKIE", &format!("wordpress_sec_{hash}")),
            ("LOGGED_IN_COOKIE", &format!("wordpress_logged_in_{hash}")),
            ("TEST_COOKIE", "wordpress_test_cookie"),
            ("PLUGINS_COOKIE_PATH", "/wp-content/plugins"),
        ]);
        if let Some(domain) = domain {
            list.extend(pairs(&[("COOKIE_DOMAIN", domain)]));
        }
        list.extend(pairs(&[(
            "RECOVERY_MODE_COOKIE",
            &format!("wordpress_rec_{hash}"),
        )]));
        list
    };

    // constants_ms_subdirectory: the network's path; ADMIN_COOKIE_PATH is SITECOOKIEPATH; COOKIE_DOMAIN ''.
    let world = ms(
        "http://example.org",
        "http://example.org",
        false,
        network("/", "example.org", ""),
    );
    let mut expected = pairs(&[
        ("COOKIEPATH", "/"),
        ("SITECOOKIEPATH", "/"),
        ("ADMIN_COOKIE_PATH", "/"),
    ]);
    expected.extend(rest(HASH, Some("")));
    assert_eq!(
        defined(&cookie_constants(&world.ports()).expect("constants")),
        expected
    );

    // constants_ms_subdirectory_path.
    let world = ms(
        "http://example.org/net",
        "http://example.org/net",
        false,
        network("/net/", "example.org", ""),
    );
    let mut expected = pairs(&[
        ("COOKIEPATH", "/net/"),
        ("SITECOOKIEPATH", "/net/"),
        ("ADMIN_COOKIE_PATH", "/net/"),
    ]);
    expected.extend(rest("8d4a0796d7db7d8ef29923140dd1562c", Some("")));
    assert_eq!(
        defined(&cookie_constants(&world.ports()).expect("constants")),
        expected
    );

    // constants_ms_subdomain: ADMIN_COOKIE_PATH gets wp-admin; COOKIE_DOMAIN is '.' . the network's domain.
    let world = ms(
        "http://www.example.org",
        "http://www.example.org",
        true,
        network("/", "www.example.org", ""),
    );
    let mut expected = pairs(&[
        ("COOKIEPATH", "/"),
        ("SITECOOKIEPATH", "/"),
        ("ADMIN_COOKIE_PATH", "/wp-admin"),
        ("COOKIE_DOMAIN", ".www.example.org"),
    ]);
    expected.extend(rest("4a50a998251d5f8ef307f0dbf977b981", None));
    assert_eq!(
        defined(&cookie_constants(&world.ports()).expect("constants")),
        expected
    );

    // constants_ms_subdomain_cookie_domain: the network's cookie_domain wins when it isn't empty.
    let world = ms(
        "http://example.org",
        "http://example.org",
        true,
        network("/", "example.org", "cookies.example.org"),
    );
    let mut expected = pairs(&[
        ("COOKIEPATH", "/"),
        ("SITECOOKIEPATH", "/"),
        ("ADMIN_COOKIE_PATH", "/wp-admin"),
        ("COOKIE_DOMAIN", ".cookies.example.org"),
    ]);
    expected.extend(rest(HASH, None));
    assert_eq!(
        defined(&cookie_constants(&world.ports()).expect("constants")),
        expected
    );

    // constants_ms_subdomain_site_path: a subdomain install whose siteurl has a path keeps SITECOOKIEPATH.
    let world = ms(
        "http://example.org",
        "http://example.org/wp",
        true,
        network("/", "example.org", ""),
    );
    let mut expected = pairs(&[
        ("COOKIEPATH", "/"),
        ("SITECOOKIEPATH", "/"),
        ("ADMIN_COOKIE_PATH", "/"),
        ("COOKIE_DOMAIN", ".example.org"),
    ]);
    expected.extend(rest("1cf28b7ef91d298c5c1a374fd3b1bf16", None));
    assert_eq!(
        defined(&cookie_constants(&world.ports()).expect("constants")),
        expected
    );

    // constants_ms_predefined_domain: a defined COOKIE_DOMAIN is kept.
    let world = ms(
        "http://example.org",
        "http://example.org",
        true,
        network("/", "example.org", ""),
    );
    world
        .constants
        .0
        .borrow_mut()
        .insert("COOKIE_DOMAIN".into(), s(".example.net"));
    let mut expected = pairs(&[
        ("COOKIEPATH", "/"),
        ("SITECOOKIEPATH", "/"),
        ("ADMIN_COOKIE_PATH", "/wp-admin"),
    ]);
    expected.extend(rest(HASH, None));
    assert_eq!(
        defined(&cookie_constants(&world.ports()).expect("constants")),
        expected
    );
}

// ---------------------------------------------------------------------------------------------------------------
// The Set-Cookie line.

fn set_cookie(
    name: &str,
    value: &str,
    expires: i64,
    path: &str,
    domain: &str,
    secure: bool,
    httponly: bool,
) -> SetCookie {
    SetCookie {
        name: name.as_bytes().to_vec(),
        value: value.as_bytes().to_vec(),
        expires,
        path: path.as_bytes().to_vec(),
        domain: domain.as_bytes().to_vec(),
        secure,
        httponly,
    }
}

fn line(cookie: &SetCookie, now: i64) -> String {
    String::from_utf8(set_cookie_line::format(cookie, now).expose().to_vec()).expect("ASCII")
}

#[test]
fn line_formats_as_php() {
    // Max-Age is expires - now, from the clock the caller passes (PHP's real one), never 0 for a future expiry.
    let cookie = set_cookie(
        "wordpress_x",
        "a|b c",
        NOW + 1_209_600 + 43_200,
        "/wp-admin",
        "",
        true,
        true,
    );
    let expected = "Set-Cookie: wordpress_x=a%7Cb%20c; expires=Thu, 15 Jan 2026 12:00:00 GMT; Max-Age=1252800; \
                    path=/wp-admin; secure; HttpOnly";
    assert!(line(&cookie, NOW) == expected, "a future expiry's line");
    let cookie = set_cookie("wordpress_x", "v", NOW + 100, "/", "", false, true);
    assert!(
        line(&cookie, NOW).contains("; Max-Age=100; "),
        "a non-zero Max-Age"
    );
    // A past expiry floors Max-Age at 0: wp_clear_auth_cookie()'s shape, as clear_cookie records it.
    let cookie = set_cookie(
        "wordpress_x",
        " ",
        NOW - 31_536_000,
        "/",
        ".example.org",
        false,
        false,
    );
    let expected = "Set-Cookie: wordpress_x=%20; expires=Wed, 01 Jan 2025 00:00:00 GMT; Max-Age=0; path=/; \
                    domain=.example.org";
    assert!(line(&cookie, NOW) == expected, "a past expiry's line");
    // expires 0: a session cookie, with no expires or Max-Age.
    let cookie = set_cookie("n", "v~._-", 0, "", "", false, false);
    assert!(
        line(&cookie, NOW) == "Set-Cookie: n=v~._-",
        "a session cookie's line"
    );
    // An empty value is PHP's deletion.
    let cookie = set_cookie("n", "", 0, "/", "", false, false);
    assert!(
        line(&cookie, NOW)
            == "Set-Cookie: n=deleted; expires=Thu, 01 Jan 1970 00:00:01 GMT; Max-Age=0; path=/",
        "a deletion's line"
    );
    // The line is Redacted: its Debug shows nothing of it.
    let cookie = set_cookie("n", "secret-value", 0, "/", "", false, false);
    assert!(!format!("{:?}", set_cookie_line::format(&cookie, NOW)).contains("secret"));
}

/// The `setcookie()` call shapes RC2 makes (wp_set_auth_cookie() and wp_clear_auth_cookie()), with fixture values.
fn rc2_shapes(now: i64) -> Vec<SetCookie> {
    vec![
        // wp_clear_auth_cookie(): ' ', a year ago, with and without a domain, no flags.
        set_cookie(
            "wordpress_x",
            " ",
            now - 31_536_000,
            "/wp-admin",
            ".example.org",
            false,
            false,
        ),
        set_cookie(
            "wp-settings-1",
            " ",
            now - 31_536_000,
            "/",
            "",
            false,
            false,
        ),
        // wp_set_auth_cookie(): a session cookie, then remembered, httponly, secure on and off, empty domain.
        set_cookie(
            "wordpress_x",
            "admin|1767398400|tok|mac",
            0,
            "/wp-content/plugins",
            "",
            false,
            true,
        ),
        set_cookie(
            "wordpress_sec_x",
            "admin|1767398400|tok|mac",
            0,
            "/wp-admin",
            "",
            true,
            true,
        ),
        set_cookie(
            "wordpress_logged_in_x",
            "admin|1768435200|tok|mac",
            now + 1_252_800,
            "/",
            "",
            true,
            true,
        ),
        set_cookie(
            "wordpress_logged_in_x",
            "admin|1768435200|tok|mac",
            now + 1_252_800,
            "/blog/",
            ".example.org",
            false,
            true,
        ),
        // A past, positive expiry.
        set_cookie("n", "v", now - 10, "/", "", false, false),
    ]
}

/// The PHP router that makes `rc2_shapes()`' calls with PHP's own `setcookie()`, then prints its `time()` before and
/// after, so the test knows the clock PHP used for Max-Age.
fn php_router(shapes: &[SetCookie], base: i64) -> String {
    let mut php = String::from("<?php\n$before = time();\n");
    for c in shapes {
        let lit = |b: &[u8]| {
            format!(
                "'{}'",
                String::from_utf8_lossy(b)
                    .replace('\\', "\\\\")
                    .replace('\'', "\\'")
            )
        };
        // Expiries are written relative to PHP's clock, as RC2's time() - YEAR_IN_SECONDS is.
        let expires = if c.expires == 0 {
            "0".to_owned()
        } else {
            format!("$before + ({})", c.expires - base)
        };
        php.push_str(&format!(
            "setcookie({}, {}, {expires}, {}, {}, {}, {});\n",
            lit(&c.name),
            lit(&c.value),
            lit(&c.path),
            lit(&c.domain),
            c.secure,
            c.httponly
        ));
    }
    php.push_str("echo $before, ' ', time();\n");
    php
}

#[test]
#[ignore = "needs a PHP binary (env PHP); Task 6 runs it in the users-php harness"]
fn line_matches_php() {
    use std::io::{Read, Write};
    use std::net::{TcpListener, TcpStream};
    use std::process::{Command, Stdio};

    let php = std::env::var("PHP").expect("PHP names a php binary");
    let shapes = rc2_shapes(0);
    let dir = std::env::temp_dir().join(format!("users-line-matches-php-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("a temporary directory");
    std::fs::write(dir.join("router.php"), php_router(&shapes, 0)).expect("the router");

    let port = TcpListener::bind("127.0.0.1:0")
        .expect("a free port")
        .local_addr()
        .expect("addr")
        .port();
    let mut server = Command::new(php)
        .args(["-S", &format!("127.0.0.1:{port}"), "-t"])
        .arg(&dir)
        .arg(dir.join("router.php"))
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("php -S");

    let mut response = String::new();
    for _ in 0..100 {
        if let Ok(mut stream) = TcpStream::connect(("127.0.0.1", port)) {
            stream
                .write_all(b"GET / HTTP/1.0\r\nHost: localhost\r\n\r\n")
                .expect("request");
            stream.read_to_string(&mut response).expect("response");
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    server.kill().ok();
    server.wait().ok();
    std::fs::remove_dir_all(&dir).ok();

    let (head, body) = response.split_once("\r\n\r\n").expect("a response");
    let (before, after) = body.trim().split_once(' ').expect("PHP's clock");
    let before: i64 = before.parse().expect("seconds");
    let after: i64 = after.parse().expect("seconds");
    assert_eq!(
        before, after,
        "PHP's clock ticked during the request; run again"
    );
    let php_lines: Vec<&str> = head
        .lines()
        .filter(|l| l.starts_with("Set-Cookie: "))
        .collect();
    assert_eq!(php_lines.len(), shapes.len(), "one line per setcookie()");
    for (i, (cookie, php_line)) in rc2_shapes(before).iter().zip(php_lines).enumerate() {
        assert!(
            line(cookie, before) == php_line,
            "shape {i}: the line differs from PHP's"
        );
    }
}

#[test]
fn store_methods_as_rc2() {
    // WP_User_Meta_Session_Tokens' storage methods, as the SessionManager port: verifiers in, PHP values out.
    let world = World::new();
    let store = UserMetaSessions::new(&world.meta, world.clock.get());
    let one = arr(vec![("expiration", PhpValue::Int(NOW + 5))]);
    let two = arr(vec![("expiration", PhpValue::Int(NOW + 9))]);
    world.meta.put(
        5,
        SESSION_TOKENS,
        arr(vec![
            ("aa", one.clone()),
            ("old", arr(vec![("expiration", PhpValue::Int(NOW - 1))])),
            ("bb", two.clone()),
        ]),
    );
    world
        .meta
        .put(6, SESSION_TOKENS, arr(vec![("cc", one.clone())]));
    let user = UserId(5);

    // get_sessions(): the valid ones, in the stored order; get_session(): one, or null.
    assert_eq!(
        store.get_sessions(user).expect("get_sessions"),
        arr(vec![("aa", one.clone()), ("bb", two.clone())])
    );
    assert_eq!(
        store.get_session(user, "bb").expect("get_session"),
        Some(two.clone())
    );
    assert_eq!(store.get_session(user, "old").expect("get_session"), None);
    assert_eq!(
        store.get_sessions(UserId(9)).expect("get_sessions"),
        PhpValue::Array(Vec::new())
    );

    // update_session(): set in place, append, and unset for null or a falsy session.
    store
        .update_session(user, "aa", Some(two.clone()))
        .expect("update");
    store
        .update_session(user, "dd", Some(one.clone()))
        .expect("update");
    store.update_session(user, "bb", None).expect("update");
    store
        .update_session(user, "dd", Some(PhpValue::Array(Vec::new())))
        .expect("update");
    assert_eq!(
        world.meta.row(5, SESSION_TOKENS),
        Some(arr(vec![("aa", two.clone())]))
    );

    // destroy_other_sessions() keeps one; destroy_all_sessions() deletes the row.
    store
        .update_session(user, "ee", Some(one.clone()))
        .expect("update");
    store
        .destroy_other_sessions(user, "ee")
        .expect("destroy others");
    assert_eq!(
        world.meta.row(5, SESSION_TOKENS),
        Some(arr(vec![("ee", one.clone())]))
    );
    store.destroy_all_sessions(user).expect("destroy all");
    assert_eq!(world.meta.row(5, SESSION_TOKENS), None);
    assert_eq!(
        world.meta.row(6, SESSION_TOKENS),
        Some(arr(vec![("cc", one.clone())]))
    );

    // drop_sessions(): every user's row, with delete_metadata( 'user', 0, 'session_tokens', false, true ).
    store.drop_sessions().expect("drop");
    assert_eq!(world.meta.row(6, SESSION_TOKENS), None);
    assert!(
        world
            .log()
            .contains(&"delete all user 0 session_tokens".to_owned())
    );
}

/// A session store that records each call and answers from a fixed set, standing in for any replacement.
#[derive(Default)]
struct Recorder {
    calls: RefCell<Vec<String>>,
    sessions: RefCell<Vec<(String, PhpValue)>>,
}

impl SessionManager for Recorder {
    fn get_sessions(&self, user: UserId) -> Result<PhpValue, UserError> {
        self.calls
            .borrow_mut()
            .push(format!("get_sessions {}", user.0));
        Ok(PhpValue::Array(Vec::new()))
    }

    fn get_session(&self, user: UserId, verifier: &str) -> Result<Option<PhpValue>, UserError> {
        self.calls
            .borrow_mut()
            .push(format!("get_session {}", user.0));
        Ok(self
            .sessions
            .borrow()
            .iter()
            .find(|(v, _)| v == verifier)
            .map(|(_, s)| s.clone()))
    }

    fn update_session(
        &self,
        user: UserId,
        verifier: &str,
        session: Option<PhpValue>,
    ) -> Result<(), UserError> {
        self.calls
            .borrow_mut()
            .push(format!("update_session {}", user.0));
        if let Some(session) = session {
            self.sessions
                .borrow_mut()
                .push((verifier.to_owned(), session));
        }
        Ok(())
    }

    fn destroy_other_sessions(&self, user: UserId, _verifier: &str) -> Result<(), UserError> {
        self.calls
            .borrow_mut()
            .push(format!("destroy_other_sessions {}", user.0));
        Ok(())
    }

    fn destroy_all_sessions(&self, user: UserId) -> Result<(), UserError> {
        self.calls
            .borrow_mut()
            .push(format!("destroy_all_sessions {}", user.0));
        Ok(())
    }

    fn drop_sessions(&self) -> Result<(), UserError> {
        self.calls.borrow_mut().push("drop_sessions".into());
        Ok(())
    }
}

#[test]
fn rules_reach_the_store_through_the_port() {
    // A replacement store gets the verifier, never the token, and the user meta is never touched.
    let world = World::new().site().with_users();
    let recorder = Recorder::default();
    let ports = AuthPorts {
        manager: &recorder,
        ..world.ports()
    };

    let token = sessions::create(&ports, &PhpValue::Int(1), &PhpValue::Int(EXP)).expect("create");
    let expected = verifier(&token);
    assert!(
        recorder.sessions.borrow()[0].0 == expected,
        "the session is stored under the verifier"
    );
    assert!(sessions::verify(&ports, &PhpValue::Int(1), &hstr_value(&token)).expect("verify"));
    assert!(!sessions::verify(&ports, &PhpValue::Int(1), &s(OTHER_TOKEN)).expect("verify"));
    assert_eq!(
        *recorder.calls.borrow(),
        ["update_session 1", "get_session 1", "get_session 1"]
    );

    // A cookie made through set() validates through the same store.
    let cookie = cookie_for("admin", "admin", ADMIN_PASS, EXP, TOKEN, "auth");
    recorder.sessions.borrow_mut().push((
        verifier(&Redacted::new(TOKEN.as_bytes().to_vec())),
        arr(vec![("expiration", PhpValue::Int(EXP))]),
    ));
    world
        .server
        .server
        .borrow_mut()
        .insert("REQUEST_METHOD".into(), s("GET"));
    let answer = cookies::validate(&ports, &hstr(&cookie), &hstr("auth")).expect("validate");
    assert_eq!(answer, PhpValue::Int(1));
    assert!(
        world.log().iter().all(|l| !l.contains("session_tokens")),
        "no user meta"
    );

    // Another session_token_manager class still fails closed, before the store is asked.
    world.watch("session_token_manager", Some(s("Plugin_Sessions")));
    let calls = recorder.calls.borrow().len();
    assert!(sessions::verify(&ports, &PhpValue::Int(1), &s(TOKEN)).is_err());
    assert!(sessions::create(&ports, &PhpValue::Int(1), &PhpValue::Int(EXP)).is_err());
    assert_eq!(
        recorder.calls.borrow().len(),
        calls,
        "the store isn't asked"
    );
}

/// The token as the PHP string a caller passes.
fn hstr_value(token: &Redacted) -> PhpValue {
    PhpValue::Str(token.expose().to_vec())
}

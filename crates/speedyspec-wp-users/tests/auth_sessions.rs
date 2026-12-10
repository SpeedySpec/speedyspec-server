//! The session tokens (class-wp-session-tokens.php L15-L290 and class-wp-user-meta-session-tokens.php L17-L130,
//! WordPress 7.2-RC2) over the real Hook API and fakes of the user meta, the clock, `$_SERVER` and
//! `wp_generate_password()`: a new session's shape and key order, the purge on read, the verifier, the token and the
//! meta row an empty set deletes.
//!
//! No assertion message, and nothing a failure prints, holds a token: tokens are compared with `assert!`.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use speedyspec_php_serialize::{PhpKey, PhpValue, from_hook_value, serialize, to_hook_value};
use speedyspec_wp_hooks::{IgnoreDeprecations, WpHookApi};
use speedyspec_wp_hooks_contracts::{Callback, HookName, HookValue};
use speedyspec_wp_hooks_memory::MemoryHookStore;
use speedyspec_wp_meta_contracts::{
    MetaId, MetaKey, MetaType, Metadata, MetadataError, ObjectId, UpdateOutcome,
};
use speedyspec_wp_users::AuthPorts;
use speedyspec_wp_users::sessions::{
    self, SESSION_TOKENS, Session, Sessions, is_still_valid, new_session, prepare, verifier,
};
use speedyspec_wp_users_contracts::{Microtime, Passwords, Redacted, RequestValues, UserError};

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
        assert!(value.is_none() && !all, "delete_user_meta( $id, $key )");
        self.note("delete", meta_type, object, key);
        let mut rows = self.rows.borrow_mut();
        let before = rows.len();
        rows.retain(|(o, name, _)| !(*o == object.0 && name == key.as_bytes()));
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

/// `$_SERVER`; the other request values are unset.
#[derive(Default)]
struct Server(HashMap<String, PhpValue>);

impl RequestValues for Server {
    fn post(&self, _: &str) -> Result<Option<PhpValue>, UserError> {
        Ok(None)
    }
    fn set_post(&self, _: &str, _: &PhpValue) -> Result<(), UserError> {
        Ok(())
    }
    fn cookie(&self, _: &str) -> Result<Option<PhpValue>, UserError> {
        Ok(None)
    }
    fn global(&self, _: &str) -> Result<HookValue, UserError> {
        Ok(HookValue::Null)
    }
    fn set_global(&self, _: &str, _: &HookValue) -> Result<(), UserError> {
        Ok(())
    }
    fn server(&self, name: &str) -> Result<Option<PhpValue>, UserError> {
        Ok(self.0.get(name).cloned())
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

/// One request: the Hook API, the fakes and a shared log.
struct World {
    hooks: Rc<WpHookApi>,
    meta: FakeMeta,
    server: Server,
    passwords: Generator,
    clock: &'static dyn Microtime,
    log: Log,
}

impl World {
    fn new() -> World {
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
            clock: &Clock,
            log,
        }
    }

    fn with_server(mut self, pairs: &[(&str, &str)]) -> World {
        for (name, value) in pairs {
            self.server.0.insert((*name).to_owned(), s(value));
        }
        self
    }

    fn ports(&self) -> AuthPorts<'_> {
        AuthPorts {
            hooks: self.hooks.as_ref(),
            meta: &self.meta,
            clock: self.clock,
            passwords: &self.passwords,
            request: &self.server,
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
    let mut all = sessions::read(&world.ports(), SESSION_TOKENS, &user()).expect("read");
    all.update(&key, Some(session.clone()));
    sessions::write(&world.ports(), &user(), &all).expect("write");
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
    let all = sessions::read(&world.ports(), SESSION_TOKENS, &user()).expect("read");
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
    assert!(
        sessions::read(&world.ports(), SESSION_TOKENS, &user())
            .expect("read")
            .is_empty()
    );
    world.meta.put(5, SESSION_TOKENS, s("junk"));
    assert!(
        sessions::read(&world.ports(), SESSION_TOKENS, &user())
            .expect("read")
            .is_empty()
    );

    // A stored string session fails as PHP's offset read does.
    let world = World::new();
    world
        .meta
        .put(5, SESSION_TOKENS, arr(vec![("aa", s("1999999999"))]));
    match sessions::read(&world.ports(), SESSION_TOKENS, &user()) {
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
    let all = sessions::read(&world.ports(), SESSION_TOKENS, &user()).expect("read");
    assert_eq!(all.len(), 2);
    assert_eq!(
        all.get("aa").map(|s| s.value().clone()),
        Some(arr(vec![("expiration", PhpValue::Int(NOW + 5))]))
    );
    assert!(all.get("bb").is_none(), "an expired bare int is dropped");

    // Written back, the bare int is stored as the array.
    sessions::write(&world.ports(), &user(), &all).expect("write");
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
    let mut all = sessions::read(&world.ports(), SESSION_TOKENS, &user()).expect("read");
    all.update("aa", None);
    sessions::write(&world.ports(), &user(), &all).expect("write");
    assert_eq!(keys(&stored(&world).expect("row")), ["bb"]);

    // A falsy session unsets too, as update_session()'s `if ( $session )` does.
    let mut all = sessions::read(&world.ports(), SESSION_TOKENS, &user()).expect("read");
    all.update("bb", Some(prepare(PhpValue::Array(Vec::new()))));
    assert!(all.is_empty());
    world.log.borrow_mut().clear();
    sessions::write(&world.ports(), &user(), &all).expect("write");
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
    sessions::write(&world.ports(), &user(), &Sessions::empty(SESSION_TOKENS)).expect("write");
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
    let mut all = sessions::read(&world.ports(), SESSION_TOKENS, &user()).expect("read");
    all.keep_only("bb");
    world.log.borrow_mut().clear();
    sessions::write(&world.ports(), &user(), &all).expect("write");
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
    sessions::write(&world.ports(), &user(), &all).expect("write");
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
    let mut world = World::new();
    world.clock = &Garbage;
    world.meta.put(
        5,
        SESSION_TOKENS,
        arr(vec![(
            "aa",
            arr(vec![("expiration", PhpValue::Int(NOW - 1))]),
        )]),
    );
    match sessions::read(&world.ports(), SESSION_TOKENS, &user()) {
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
    let mut world = World::new();
    world.clock = &Garbage;
    assert!(new_session(&world.ports(), &user(), &PhpValue::Int(NOW)).is_err());
    assert!(
        world.log().iter().all(|line| !line.starts_with("generate")),
        "no token is generated"
    );
}

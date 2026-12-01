//! The Secrets API over memory storage, the libsodium cipher, a test keyring and the Rust Hook API.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use speedyspec_secrets::{Clock, MemorySecretStorage, SECRET_CHANGED, SecretsApi, WRITE_ATTEMPTS};
use speedyspec_secrets_contracts::conformance::storage_suite;
use speedyspec_secrets_contracts::{
    Cipher, DataKey, KeyDerivation, Keyring, Scope, SealedRecord, SealedSecret, SecretName,
    SecretStorage, SecretVersion, SecretsError, WrappedKey,
};
use speedyspec_secrets_sodium::SodiumCipher;
use speedyspec_wp_hooks::{IgnoreDeprecations, WpHookApi};
use speedyspec_wp_hooks_contracts::{Callback, HookError, HookName, HookValue};
use speedyspec_wp_hooks_memory::MemoryHookStore;

const SITE: Scope = Scope::Site {
    network: 1,
    blog: 1,
};
const OTHER_SITE: Scope = Scope::Site {
    network: 1,
    blog: 2,
};

fn name(n: &str) -> SecretName {
    SecretName::new(n).unwrap()
}

/// Wraps data keys with fixed master keys through the libsodium cipher: a current key and, during a rotation, the
/// previous one.
struct TestKeyring {
    cipher: SodiumCipher,
    current: (String, DataKey),
    previous: Option<(String, DataKey)>,
}

fn master(tag: u8) -> (String, DataKey) {
    (
        format!("key-{tag}"),
        DataKey::from_slice(&[tag; 32]).unwrap(),
    )
}

impl TestKeyring {
    fn new(current: u8, previous: Option<u8>) -> TestKeyring {
        TestKeyring {
            cipher: SodiumCipher::new(),
            current: master(current),
            previous: previous.map(master),
        }
    }

    fn aad(scope: &Scope, key_id: &str) -> Vec<u8> {
        format!("test-wrap:{}:{key_id}", scope.aad_label()).into_bytes()
    }
}

impl Keyring for TestKeyring {
    fn id(&self) -> &str {
        "test"
    }

    fn wrap(&self, scope: &Scope, key: &DataKey) -> Result<WrappedKey, SecretsError> {
        let (id, master) = &self.current;
        let (mut nonce, ciphertext) =
            self.cipher
                .seal(master, &Self::aad(scope, id), key.as_bytes());
        nonce.extend_from_slice(&ciphertext);
        Ok(WrappedKey::new("test", id.clone(), nonce))
    }

    fn unwrap(&self, scope: &Scope, wrapped: &WrappedKey) -> Result<DataKey, SecretsError> {
        if wrapped.keyring() != "test" {
            return Err(SecretsError::KeyMismatch);
        }
        let (id, master) = std::iter::once(&self.current)
            .chain(self.previous.as_ref())
            .find(|(id, _)| id == wrapped.key_id())
            .ok_or(SecretsError::KeyMismatch)?;
        if wrapped.bytes().len() < 24 {
            return Err(SecretsError::Tampered);
        }
        let (nonce, ciphertext) = wrapped.bytes().split_at(24);
        let key = self
            .cipher
            .open(master, &Self::aad(scope, id), nonce, ciphertext)?;
        DataKey::from_slice(&key)
    }

    fn rewrap(&self, scope: &Scope, wrapped: &WrappedKey) -> Result<WrappedKey, SecretsError> {
        let key = self.unwrap(scope, wrapped)?;
        self.wrap(scope, &key)
    }

    fn fingerprint(&self, scope: &Scope, value: &[u8]) -> Result<String, SecretsError> {
        let mut input = scope.aad_label().into_bytes();
        input.push(0);
        input.extend_from_slice(value);
        let hash = self.cipher.keyed_hash(&self.current.1, &input);
        Ok(hash[..8].iter().map(|b| format!("{b:02x}")).collect())
    }
}

struct FixedClock(Cell<i64>);

impl Clock for FixedClock {
    fn now(&self) -> i64 {
        self.0.get()
    }
}

fn hooks() -> Rc<WpHookApi> {
    Rc::new(WpHookApi::new(
        Rc::new(MemoryHookStore::new()),
        Rc::new(IgnoreDeprecations),
    ))
}

fn api_with(
    storage: Rc<dyn SecretStorage>,
    keyring: TestKeyring,
    hooks: Rc<WpHookApi>,
) -> SecretsApi {
    SecretsApi::new(
        storage,
        Rc::new(keyring),
        Rc::new(SodiumCipher::new()),
        hooks,
        Rc::new(FixedClock(Cell::new(1_700_000_000))),
    )
}

fn api(storage: Rc<dyn SecretStorage>, keyring: TestKeyring) -> SecretsApi {
    api_with(storage, keyring, hooks())
}

fn value(api: &SecretsApi, scope: &Scope, n: &str, version: SecretVersion) -> Option<Vec<u8>> {
    api.get(scope, &name(n), version)
        .unwrap()
        .map(|s| s.reveal().to_vec())
}

fn is<T: std::fmt::Debug>(got: Result<T, SecretsError>, want: &str) -> bool {
    matches!(
        (&got, want),
        (Err(SecretsError::Tampered), "Tampered")
            | (Err(SecretsError::KeyMismatch), "KeyMismatch")
            | (Err(SecretsError::Conflict), "Conflict")
            | (Err(SecretsError::Hook(_)), "Hook")
    )
}

#[test]
fn set_get_round_trip() {
    let api = api(
        Rc::new(MemorySecretStorage::new()),
        TestKeyring::new(1, None),
    );
    api.set(&SITE, &name("api_key"), b"s3cret", 1).unwrap();
    assert_eq!(
        value(&api, &SITE, "api_key", SecretVersion::Current).as_deref(),
        Some(&b"s3cret"[..])
    );
    assert!(value(&api, &SITE, "api_key", SecretVersion::Previous).is_none());
    assert!(value(&api, &OTHER_SITE, "api_key", SecretVersion::Current).is_none());
    assert_eq!(api.names(&SITE).unwrap(), vec![name("api_key")]);
}

#[test]
fn second_set_moves_current_to_previous() {
    let api = api(
        Rc::new(MemorySecretStorage::new()),
        TestKeyring::new(1, None),
    );
    api.set(&SITE, &name("api_key"), b"first", 1).unwrap();
    api.set(&SITE, &name("api_key"), b"second", 1).unwrap();
    assert_eq!(
        value(&api, &SITE, "api_key", SecretVersion::Current).as_deref(),
        Some(&b"second"[..])
    );
    assert_eq!(
        value(&api, &SITE, "api_key", SecretVersion::Previous).as_deref(),
        Some(&b"first"[..])
    );
}

#[test]
fn retire_previous_drops_it() {
    let api = api(
        Rc::new(MemorySecretStorage::new()),
        TestKeyring::new(1, None),
    );
    assert!(!api.retire_previous(&SITE, &name("api_key")).unwrap());
    api.set(&SITE, &name("api_key"), b"first", 1).unwrap();
    assert!(!api.retire_previous(&SITE, &name("api_key")).unwrap());
    api.set(&SITE, &name("api_key"), b"second", 1).unwrap();
    assert!(api.retire_previous(&SITE, &name("api_key")).unwrap());
    assert!(value(&api, &SITE, "api_key", SecretVersion::Previous).is_none());
    assert_eq!(
        value(&api, &SITE, "api_key", SecretVersion::Current).as_deref(),
        Some(&b"second"[..])
    );
}

#[test]
fn moved_record_fails() {
    let storage = Rc::new(MemorySecretStorage::new());
    let api = api(storage.clone(), TestKeyring::new(1, None));
    api.set(&SITE, &name("a"), b"first", 1).unwrap();
    api.set(&SITE, &name("a"), b"second", 1).unwrap();
    let record = storage.load(&SITE, &name("a")).unwrap().unwrap();
    storage.store(&SITE, &name("b"), &record).unwrap();
    storage.store(&OTHER_SITE, &name("a"), &record).unwrap();
    for (scope, n) in [(SITE, "b"), (OTHER_SITE, "a")] {
        for version in [SecretVersion::Current, SecretVersion::Previous] {
            assert!(
                is(api.get(&scope, &name(n), version), "Tampered"),
                "{scope:?} {n} {version:?}"
            );
        }
    }
    // CURRENT copied into the PREVIOUS slot fails too.
    let (current, _) = record.into_parts();
    storage
        .store(
            &SITE,
            &name("a"),
            &SealedRecord::new(current.clone(), Some(current)),
        )
        .unwrap();
    assert!(is(
        api.get(&SITE, &name("a"), SecretVersion::Previous),
        "Tampered"
    ));
}

#[test]
fn rotation_then_previous_removed() {
    let storage = Rc::new(MemorySecretStorage::new());
    let under_a = api(storage.clone(), TestKeyring::new(1, None));
    under_a.set(&SITE, &name("x"), b"old", 1).unwrap();
    under_a.set(&SITE, &name("x"), b"value", 1).unwrap();
    under_a.set(&OTHER_SITE, &name("y"), b"other", 1).unwrap();

    let b_with_a = api(storage.clone(), TestKeyring::new(2, Some(1)));
    assert_eq!(
        value(&b_with_a, &SITE, "x", SecretVersion::Current).as_deref(),
        Some(&b"value"[..])
    );
    assert_eq!(b_with_a.rotate_master_key(&SITE).unwrap(), 1);
    assert_eq!(b_with_a.rotate_master_key(&SITE).unwrap(), 0);

    let b_only = api(storage.clone(), TestKeyring::new(2, None));
    assert_eq!(
        value(&b_only, &SITE, "x", SecretVersion::Current).as_deref(),
        Some(&b"value"[..])
    );
    assert_eq!(
        value(&b_only, &SITE, "x", SecretVersion::Previous).as_deref(),
        Some(&b"old"[..])
    );
    // OTHER_SITE was never rotated: a key mismatch, never tampering, never an empty value.
    assert!(is(
        b_only.get(&OTHER_SITE, &name("y"), SecretVersion::Current),
        "KeyMismatch"
    ));
    assert!(is(b_only.rotate_master_key(&OTHER_SITE), "KeyMismatch"));
}

#[test]
fn fingerprint_stored_not_recomputed() {
    let storage = Rc::new(MemorySecretStorage::new());
    let under_a = api(storage.clone(), TestKeyring::new(1, None));
    under_a.set(&SITE, &name("x"), b"value", 1).unwrap();
    let written = under_a
        .get(&SITE, &name("x"), SecretVersion::Current)
        .unwrap()
        .unwrap()
        .fingerprint()
        .to_owned();
    assert_eq!(
        written,
        TestKeyring::new(1, None)
            .fingerprint(&SITE, b"value")
            .unwrap()
    );

    let b_with_a = api(storage.clone(), TestKeyring::new(2, Some(1)));
    b_with_a.rotate_master_key(&SITE).unwrap();
    let after = b_with_a
        .get(&SITE, &name("x"), SecretVersion::Current)
        .unwrap()
        .unwrap();
    assert_eq!(after.fingerprint(), written);
    assert_ne!(
        TestKeyring::new(2, None)
            .fingerprint(&SITE, b"value")
            .unwrap(),
        written
    );
    // Moved to PREVIOUS, it keeps the fingerprint it was written with.
    b_with_a.set(&SITE, &name("x"), b"next", 1).unwrap();
    let previous = b_with_a
        .get(&SITE, &name("x"), SecretVersion::Previous)
        .unwrap()
        .unwrap();
    assert_eq!(previous.fingerprint(), written);
}

type Calls = Rc<RefCell<Vec<Vec<HookValue>>>>;

fn listen(hooks: &WpHookApi, fail: bool) -> Calls {
    let calls: Calls = Rc::default();
    let seen = calls.clone();
    hooks
        .add_filter(
            &HookName::from(SECRET_CHANGED),
            Callback::rust("record", move |args: &[HookValue]| {
                seen.borrow_mut().push(args.to_vec());
                if fail {
                    return Err(HookError::message("listener failed"));
                }
                Ok(HookValue::Null)
            }),
            &HookValue::Int(10),
            6,
        )
        .unwrap();
    calls
}

#[test]
fn hook_payload_has_no_plaintext() {
    let hooks = hooks();
    let calls = listen(&hooks, false);
    let api = api_with(
        Rc::new(MemorySecretStorage::new()),
        TestKeyring::new(1, None),
        hooks,
    );
    api.set(&SITE, &name("api_key"), b"plaintext-first", 7)
        .unwrap();
    api.set(&SITE, &name("api_key"), b"plaintext-second", 7)
        .unwrap();
    assert!(api.delete(&SITE, &name("api_key"), 7).unwrap());

    let calls = calls.borrow();
    assert_eq!(calls.len(), 3);
    for args in calls.iter() {
        assert_eq!(args.len(), 6);
        for arg in args {
            let text = match arg {
                HookValue::Str(s) => s.as_bytes().to_vec(),
                HookValue::Bytes(b) => b.clone(),
                HookValue::Int(_) | HookValue::Null => Vec::new(),
                _ => panic!("unexpected hook argument shape"),
            };
            assert!(
                !text.windows(9).any(|w| w == b"plaintext"),
                "a hook argument carries the value"
            );
        }
    }
    let str_arg = |call: &[HookValue], i: usize| match &call[i] {
        HookValue::Str(s) => s.clone(),
        _ => panic!("argument {i} is not a string"),
    };
    assert_eq!(str_arg(&calls[0], 0), "api_key");
    assert_eq!(str_arg(&calls[0], 1), "site:1:1");
    assert_eq!(str_arg(&calls[0], 2), "");
    assert_eq!(str_arg(&calls[1], 2), str_arg(&calls[0], 3));
    assert_eq!(str_arg(&calls[2], 3), "");
    assert!(matches!(calls[0][4], HookValue::Int(7)));
    assert!(matches!(calls[0][5], HookValue::Int(1_700_000_000)));
}

#[test]
fn hook_error_after_write() {
    let hooks = hooks();
    let calls = listen(&hooks, true);
    let api = api_with(
        Rc::new(MemorySecretStorage::new()),
        TestKeyring::new(1, None),
        hooks,
    );
    assert!(is(api.set(&SITE, &name("api_key"), b"value", 1), "Hook"));
    assert_eq!(calls.borrow().len(), 1);
    assert_eq!(
        value(&api, &SITE, "api_key", SecretVersion::Current).as_deref(),
        Some(&b"value"[..])
    );
}

#[test]
fn delete_missing_is_false() {
    let hooks = hooks();
    let calls = listen(&hooks, false);
    let api = api_with(
        Rc::new(MemorySecretStorage::new()),
        TestKeyring::new(1, None),
        hooks,
    );
    assert!(!api.delete(&SITE, &name("missing"), 1).unwrap());
    assert!(calls.borrow().is_empty());
}

#[test]
fn storage_suite_passes_for_memory() {
    storage_suite(|| Rc::new(MemorySecretStorage::new()));
}

/// Storage that lets another writer in between a load and the next compare-and-swap, once per armed write.
struct RacingStorage {
    inner: Rc<MemorySecretStorage>,
    race: RefCell<Vec<Box<dyn FnOnce()>>>,
    conflicts: Cell<usize>,
}

impl RacingStorage {
    fn new(inner: Rc<MemorySecretStorage>) -> RacingStorage {
        RacingStorage {
            inner,
            race: RefCell::default(),
            conflicts: Cell::new(0),
        }
    }

    fn arm(&self, write: impl FnOnce() + 'static) {
        self.race.borrow_mut().push(Box::new(write));
    }
}

impl SecretStorage for RacingStorage {
    fn load(&self, scope: &Scope, name: &SecretName) -> Result<Option<SealedRecord>, SecretsError> {
        self.inner.load(scope, name)
    }

    fn store(
        &self,
        scope: &Scope,
        name: &SecretName,
        record: &SealedRecord,
    ) -> Result<(), SecretsError> {
        self.inner.store(scope, name, record)
    }

    fn store_if(
        &self,
        scope: &Scope,
        name: &SecretName,
        expected: Option<&SealedRecord>,
        record: &SealedRecord,
    ) -> Result<(), SecretsError> {
        let race = self.race.borrow_mut().pop();
        if let Some(write) = race {
            write();
        }
        let result = self.inner.store_if(scope, name, expected, record);
        if matches!(result, Err(SecretsError::Conflict)) {
            self.conflicts.set(self.conflicts.get() + 1);
        }
        result
    }

    fn delete(&self, scope: &Scope, name: &SecretName) -> Result<bool, SecretsError> {
        self.inner.delete(scope, name)
    }

    fn names(&self, scope: &Scope) -> Result<Vec<SecretName>, SecretsError> {
        self.inner.names(scope)
    }
}

#[test]
fn concurrent_set_keeps_previous() {
    let inner = Rc::new(MemorySecretStorage::new());
    let racing = Rc::new(RacingStorage::new(inner.clone()));
    let api = api(racing.clone(), TestKeyring::new(1, None));
    let replica = Rc::new(api_with(inner.clone(), TestKeyring::new(1, None), hooks()));

    api.set(&SITE, &name("api_key"), b"first", 1).unwrap();
    let other = replica.clone();
    racing.arm(move || other.set(&SITE, &name("api_key"), b"replica", 2).unwrap());
    api.set(&SITE, &name("api_key"), b"third", 1).unwrap();

    assert_eq!(racing.conflicts.get(), 1);
    assert_eq!(
        value(&api, &SITE, "api_key", SecretVersion::Current).as_deref(),
        Some(&b"third"[..])
    );
    // The replica's value, not the one it replaced, is PREVIOUS: no write was lost.
    assert_eq!(
        value(&api, &SITE, "api_key", SecretVersion::Previous).as_deref(),
        Some(&b"replica"[..])
    );
}

#[test]
fn rotation_racing_set_loses_nothing() {
    let inner = Rc::new(MemorySecretStorage::new());
    let under_a = api(inner.clone(), TestKeyring::new(1, None));
    under_a.set(&SITE, &name("a"), b"a-old", 1).unwrap();
    under_a.set(&SITE, &name("b"), b"b-old", 1).unwrap();

    let racing = Rc::new(RacingStorage::new(inner.clone()));
    let rotator = api(racing.clone(), TestKeyring::new(2, Some(1)));
    let replica = Rc::new(api_with(
        inner.clone(),
        TestKeyring::new(2, Some(1)),
        hooks(),
    ));
    let other = replica.clone();
    racing.arm(move || other.set(&SITE, &name("a"), b"a-new", 2).unwrap());
    rotator.rotate_master_key(&SITE).unwrap();
    assert_eq!(racing.conflicts.get(), 1);

    let b_only = api(inner, TestKeyring::new(2, None));
    for (n, version, want) in [
        ("a", SecretVersion::Current, &b"a-new"[..]),
        ("a", SecretVersion::Previous, &b"a-old"[..]),
        ("b", SecretVersion::Current, &b"b-old"[..]),
    ] {
        assert_eq!(
            value(&b_only, &SITE, n, version).as_deref(),
            Some(want),
            "{n} {version:?}"
        );
    }
}

/// Storage whose every compare-and-swap loses.
struct AlwaysConflict(MemorySecretStorage, Cell<usize>);

impl SecretStorage for AlwaysConflict {
    fn load(&self, scope: &Scope, name: &SecretName) -> Result<Option<SealedRecord>, SecretsError> {
        self.0.load(scope, name)
    }
    fn store(
        &self,
        scope: &Scope,
        name: &SecretName,
        record: &SealedRecord,
    ) -> Result<(), SecretsError> {
        self.0.store(scope, name, record)
    }
    fn store_if(
        &self,
        _: &Scope,
        _: &SecretName,
        _: Option<&SealedRecord>,
        _: &SealedRecord,
    ) -> Result<(), SecretsError> {
        self.1.set(self.1.get() + 1);
        Err(SecretsError::Conflict)
    }
    fn delete(&self, scope: &Scope, name: &SecretName) -> Result<bool, SecretsError> {
        self.0.delete(scope, name)
    }
    fn names(&self, scope: &Scope) -> Result<Vec<SecretName>, SecretsError> {
        self.0.names(scope)
    }
}

#[test]
fn endless_conflict_gives_up() {
    let hooks = hooks();
    let calls = listen(&hooks, false);
    let storage = Rc::new(AlwaysConflict(MemorySecretStorage::new(), Cell::new(0)));
    let api = api_with(storage.clone(), TestKeyring::new(1, None), hooks);
    assert!(is(
        api.set(&SITE, &name("api_key"), b"value", 1),
        "Conflict"
    ));
    assert_eq!(storage.1.get(), WRITE_ATTEMPTS);
    assert_eq!(WRITE_ATTEMPTS, 3);
    assert!(calls.borrow().is_empty());
    assert!(value(&api, &SITE, "api_key", SecretVersion::Current).is_none());
}

#[test]
fn set_after_key_retired_needs_delete() {
    let storage = Rc::new(MemorySecretStorage::new());
    let under_a = api(storage.clone(), TestKeyring::new(1, None));
    under_a.set(&SITE, &name("x"), b"old", 1).unwrap();

    let b_only = api(storage.clone(), TestKeyring::new(2, None));
    assert!(is(b_only.set(&SITE, &name("x"), b"new", 1), "KeyMismatch"));
    // Nothing was overwritten: the old key still reads it.
    assert_eq!(
        value(&under_a, &SITE, "x", SecretVersion::Current).as_deref(),
        Some(&b"old"[..])
    );
    assert!(b_only.delete(&SITE, &name("x"), 1).unwrap());
    b_only.set(&SITE, &name("x"), b"new", 1).unwrap();
    assert_eq!(
        value(&b_only, &SITE, "x", SecretVersion::Current).as_deref(),
        Some(&b"new"[..])
    );
    assert!(value(&b_only, &SITE, "x", SecretVersion::Previous).is_none());
}

#[test]
fn hook_error_after_delete_keeps_delete() {
    let storage = Rc::new(MemorySecretStorage::new());
    api(storage.clone(), TestKeyring::new(1, None))
        .set(&SITE, &name("x"), b"value", 1)
        .unwrap();
    let hooks = hooks();
    let calls = listen(&hooks, true);
    let api = api_with(storage, TestKeyring::new(1, None), hooks);
    assert!(is(api.delete(&SITE, &name("x"), 1), "Hook"));
    assert_eq!(calls.borrow().len(), 1);
    assert!(value(&api, &SITE, "x", SecretVersion::Current).is_none());
}

#[test]
fn retire_previous_races_set() {
    let inner = Rc::new(MemorySecretStorage::new());
    let racing = Rc::new(RacingStorage::new(inner.clone()));
    let api = api(racing.clone(), TestKeyring::new(1, None));
    api.set(&SITE, &name("x"), b"first", 1).unwrap();
    api.set(&SITE, &name("x"), b"second", 1).unwrap();

    let replica = Rc::new(api_with(inner, TestKeyring::new(1, None), hooks()));
    racing.arm(move || replica.set(&SITE, &name("x"), b"third", 2).unwrap());
    assert!(api.retire_previous(&SITE, &name("x")).unwrap());

    assert_eq!(racing.conflicts.get(), 1);
    assert_eq!(
        value(&api, &SITE, "x", SecretVersion::Current).as_deref(),
        Some(&b"third"[..])
    );
    assert!(value(&api, &SITE, "x", SecretVersion::Previous).is_none());
}

/// Stores the record of `x` with its CURRENT rebuilt by `change`.
fn tamper(storage: &MemorySecretStorage, change: impl FnOnce(&SealedSecret) -> SealedSecret) {
    let record = storage.load(&SITE, &name("x")).unwrap().unwrap();
    let (current, previous) = record.into_parts();
    let changed = SealedRecord::new(change(&current), previous);
    storage.store(&SITE, &name("x"), &changed).unwrap();
}

fn tampered_with(change: impl FnOnce(&SealedSecret) -> SealedSecret) -> bool {
    let storage = Rc::new(MemorySecretStorage::new());
    let api = api(storage.clone(), TestKeyring::new(1, None));
    api.set(&SITE, &name("x"), b"value", 1).unwrap();
    tamper(&storage, change);
    is(
        api.get(&SITE, &name("x"), SecretVersion::Current),
        "Tampered",
    )
}

#[test]
fn tampered_fingerprint_fails() {
    assert!(tampered_with(|s| SealedSecret::new(
        s.format(),
        s.wrapped().clone(),
        s.nonce().to_vec(),
        s.ciphertext().to_vec(),
        s.created_at(),
        "0000000000000000",
    )));
}

#[test]
fn tampered_created_at_fails() {
    assert!(tampered_with(|s| SealedSecret::new(
        s.format(),
        s.wrapped().clone(),
        s.nonce().to_vec(),
        s.ciphertext().to_vec(),
        s.created_at() + 1,
        s.fingerprint(),
    )));
}

#[test]
fn tampered_format_fails() {
    assert!(tampered_with(|s| SealedSecret::new(
        s.format() ^ 1,
        s.wrapped().clone(),
        s.nonce().to_vec(),
        s.ciphertext().to_vec(),
        s.created_at(),
        s.fingerprint(),
    )));
}

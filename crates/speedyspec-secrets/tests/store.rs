//! `SecretsStore` over the Secrets API on memory storage: the conformance suite, and what only the API decides.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use speedyspec_secrets::{
    LocalKeyring, MemorySecretStorage, ResolvedKeys, SECRET_CHANGED, SecretsApi, SystemClock,
};
use speedyspec_secrets_contracts::conformance::secrets_store_suite;
use speedyspec_secrets_contracts::{
    DataKey, Scope, SealedRecord, SealedSecret, SecretName, SecretStorage, SecretsError,
    SecretsStore, Zeroizing,
};
use speedyspec_secrets_sodium::SodiumCipher;
use speedyspec_wp_hooks::{IgnoreDeprecations, WpHookApi};
use speedyspec_wp_hooks_contracts::{Callback, HookName, HookValue};
use speedyspec_wp_hooks_memory::MemoryHookStore;

const SITE: Scope = Scope::Site {
    network: 1,
    blog: 1,
};

fn name(n: &str) -> SecretName {
    SecretName::new(n).unwrap()
}

fn hooks() -> Rc<WpHookApi> {
    Rc::new(WpHookApi::new(
        Rc::new(MemoryHookStore::new()),
        Rc::new(IgnoreDeprecations),
    ))
}

/// The Secrets API over `storage`, sealing under the master key `master`.
fn api(storage: Rc<dyn SecretStorage>, master: u8, hooks: Rc<WpHookApi>) -> SecretsApi {
    let cipher = Rc::new(SodiumCipher::new());
    let keyring = LocalKeyring::new(
        ResolvedKeys {
            current: DataKey::from_slice(&[master; 32]).unwrap(),
            previous: None,
            generated: None,
        },
        cipher.clone(),
        cipher.clone(),
    );
    SecretsApi::new(
        storage,
        Rc::new(keyring),
        cipher,
        hooks,
        Rc::new(SystemClock),
    )
}

fn generating(bytes: &'static [u8]) -> impl Fn() -> Result<Zeroizing<Vec<u8>>, SecretsError> {
    move || Ok(Zeroizing::new(bytes.to_vec()))
}

#[test]
fn conformance_suite_passes() {
    secrets_store_suite(|| {
        Rc::new(api(Rc::new(MemorySecretStorage::new()), 7, hooks())) as Rc<dyn SecretsStore>
    });
}

#[test]
fn create_fires_change_once() {
    let hooks = hooks();
    let seen: Rc<RefCell<Vec<Vec<HookValue>>>> = Rc::default();
    let sink = seen.clone();
    hooks
        .add_filter(
            &HookName::from(SECRET_CHANGED),
            Callback::rust("record", move |args: &[HookValue]| {
                sink.borrow_mut().push(args.to_vec());
                Ok(HookValue::Null)
            }),
            &HookValue::Int(10),
            6,
        )
        .unwrap();
    let store = api(Rc::new(MemorySecretStorage::new()), 7, hooks);
    let key = name("keys.nonce");

    let first = store
        .get_or_create(&SITE, &key, &generating(b"first-value"))
        .unwrap();
    let again = store
        .get_or_create(&SITE, &key, &generating(b"second-value"))
        .unwrap();
    assert_eq!(first.reveal(), b"first-value");
    assert_eq!(again.reveal(), b"first-value");

    let seen = seen.borrow();
    assert_eq!(seen.len(), 1, "one creation, one change: {seen:?}");
    let args = &seen[0];
    assert_eq!(args[0], HookValue::Str("keys.nonce".into()));
    assert_eq!(args[2], HookValue::Str(String::new()), "no old fingerprint");
    assert_eq!(args[3], HookValue::Str(first.fingerprint().to_owned()));
    assert_eq!(args[4], HookValue::Int(0), "actor 0");
}

#[test]
fn generator_runs_only_when_absent() {
    let store = api(Rc::new(MemorySecretStorage::new()), 7, hooks());
    let calls = Cell::new(0);
    let generate = || {
        calls.set(calls.get() + 1);
        Ok(Zeroizing::new(b"v".to_vec()))
    };
    store.get_or_create(&SITE, &name("a.b"), &generate).unwrap();
    store.get_or_create(&SITE, &name("a.b"), &generate).unwrap();
    assert_eq!(calls.get(), 1);
}

#[test]
fn failed_generator_stores_nothing() {
    let storage = Rc::new(MemorySecretStorage::new());
    let store = api(storage.clone(), 7, hooks());
    let fail = || Err(SecretsError::Unavailable("no randomness".into()));
    assert!(matches!(
        store.get_or_create(&SITE, &name("a.b"), &fail),
        Err(SecretsError::Unavailable(_))
    ));
    assert!(storage.load(&SITE, &name("a.b")).unwrap().is_none());
}

#[test]
fn tampered_record_is_an_error() {
    let storage = Rc::new(MemorySecretStorage::new());
    let store = api(storage.clone(), 7, hooks());
    let key = name("keys.auth");
    store
        .get_or_create(&SITE, &key, &generating(b"value"))
        .unwrap();

    let record = storage.load(&SITE, &key).unwrap().unwrap();
    let cur = record.current();
    let mut ciphertext = cur.ciphertext().to_vec();
    ciphertext[0] ^= 1;
    let bad = SealedSecret::new(
        cur.format(),
        cur.wrapped().clone(),
        cur.nonce().to_vec(),
        ciphertext,
        cur.created_at(),
        cur.fingerprint().to_owned(),
    );
    storage
        .store(&SITE, &key, &SealedRecord::new(bad, None))
        .unwrap();

    let calls = Cell::new(0);
    let generate = || {
        calls.set(calls.get() + 1);
        Ok(Zeroizing::new(b"other".to_vec()))
    };
    assert!(matches!(
        store.get_or_create(&SITE, &key, &generate),
        Err(SecretsError::Tampered)
    ));
    assert!(matches!(
        SecretsStore::get(&store, &SITE, &key),
        Err(SecretsError::Tampered)
    ));
    assert_eq!(calls.get(), 0, "no regeneration over a tampered record");
}

#[test]
fn key_mismatch_is_an_error() {
    let storage = Rc::new(MemorySecretStorage::new());
    api(storage.clone(), 7, hooks())
        .get_or_create(&SITE, &name("keys.auth"), &generating(b"value"))
        .unwrap();
    let other = api(storage.clone(), 8, hooks());
    let before = storage.load(&SITE, &name("keys.auth")).unwrap();
    assert!(matches!(
        other.get_or_create(&SITE, &name("keys.auth"), &generating(b"new")),
        Err(SecretsError::KeyMismatch)
    ));
    assert_eq!(storage.load(&SITE, &name("keys.auth")).unwrap(), before);
}

/// Storage that lets another replica create the secret between this one's `load` and its `store_if`: the first
/// `store_if` finds the winner's record already stored.
struct Racing {
    inner: Rc<MemorySecretStorage>,
    winner: SecretsApi,
    raced: Cell<bool>,
}

impl SecretStorage for Racing {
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
        if !self.raced.replace(true) {
            self.winner
                .get_or_create(scope, name, &generating(b"winner-value"))?;
        }
        self.inner.store_if(scope, name, expected, record)
    }

    fn delete(&self, scope: &Scope, name: &SecretName) -> Result<bool, SecretsError> {
        self.inner.delete(scope, name)
    }

    fn names(&self, scope: &Scope) -> Result<Vec<SecretName>, SecretsError> {
        self.inner.names(scope)
    }
}

#[test]
fn lost_race_answers_the_winner() {
    let inner = Rc::new(MemorySecretStorage::new());
    let racing = Rc::new(Racing {
        inner: inner.clone(),
        winner: api(inner.clone(), 7, hooks()),
        raced: Cell::new(false),
    });
    let hooks = hooks();
    let seen: Rc<RefCell<Vec<Vec<HookValue>>>> = Rc::default();
    let sink = seen.clone();
    hooks
        .add_filter(
            &HookName::from(SECRET_CHANGED),
            Callback::rust("record", move |args: &[HookValue]| {
                sink.borrow_mut().push(args.to_vec());
                Ok(HookValue::Null)
            }),
            &HookValue::Int(10),
            6,
        )
        .unwrap();
    let loser = api(racing, 7, hooks);
    let key = name("keys.nonce");

    let got = loser
        .get_or_create(&SITE, &key, &generating(b"loser-value"))
        .unwrap();

    assert_eq!(got.reveal(), b"winner-value");
    let stored = SecretsStore::get(&api(inner, 7, self::hooks()), &SITE, &key)
        .unwrap()
        .unwrap();
    assert_eq!(
        stored.reveal(),
        b"winner-value",
        "the loser's value is not stored"
    );
    assert!(
        seen.borrow().is_empty(),
        "the loser fires no change: {:?}",
        seen.borrow()
    );
}

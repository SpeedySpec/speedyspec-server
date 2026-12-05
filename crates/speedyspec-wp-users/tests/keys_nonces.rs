//! `wp_salt()`'s key chain and `wp_hash()` (pluggable.php L2594-L2746, WordPress 7.2-RC2) over the real Hook API,
//! a memory Secrets store and fakes of the other ports.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;

use speedyspec_php_serialize::{PhpValue, from_hook_value, to_hook_value};
use speedyspec_secrets_contracts::{
    Scope, Secret, SecretName, SecretsError, SecretsStore, Zeroizing,
};
use speedyspec_wp_hooks::{IgnoreDeprecations, WpHookApi};
use speedyspec_wp_hooks_contracts::{Callback, HookName, HookValue};
use speedyspec_wp_hooks_memory::MemoryHookStore;
use speedyspec_wp_options_contracts::{NetworkOptions, OptionsError};
use speedyspec_wp_users::{
    KeyPorts, PASSWORD_CHARS, SaltAnswer, SaltCache, generate_key, hash, hmac_hex, salt,
};
use speedyspec_wp_users_contracts::{
    Constants, CurrentUserGetter, Die, HashHmac, KeyedHasher, Microtime, NonceTick, NonceVerifier,
    Notices, Redacted, Redirects, RequestValues, SaltSource, SessionTokenSource, Sites, Translator,
    UserError,
};

const PHRASE: &str = "put your unique phrase here";
const FORMAT: &str = "Unsupported hashing algorithm: %1$s. Supported algorithms are: %2$s";

fn s(text: &str) -> PhpValue {
    PhpValue::Str(text.as_bytes().to_vec())
}

fn text(value: &PhpValue) -> String {
    match value {
        PhpValue::Str(b) => String::from_utf8(b.clone()).expect("UTF-8"),
        other => panic!("not a string: {other:?}"),
    }
}

// ---------------------------------------------------------------------------------------------------------------
// The fakes.

/// Every port but the Secrets store and the Hook API.
struct World {
    constants: HashMap<String, PhpValue>,
    translations: HashMap<String, String>,
    multisite: bool,
    network: u64,
    blog: u64,
    options: RefCell<HashMap<String, PhpValue>>,
    option_reads: RefCell<Vec<(Option<u64>, String)>>,
    option_writes: Cell<usize>,
    algos: Vec<Vec<u8>>,
    hmac_calls: RefCell<Vec<(Vec<u8>, PhpValue, PhpValue)>>,
    salt_answer: HookValue,
    salt_calls: RefCell<Vec<HookValue>>,
}

impl World {
    fn new() -> World {
        World {
            constants: HashMap::new(),
            translations: HashMap::new(),
            multisite: false,
            network: 1,
            blog: 1,
            options: RefCell::new(HashMap::new()),
            option_reads: RefCell::new(Vec::new()),
            option_writes: Cell::new(0),
            algos: ["md5", "sha1", "sha256", "whirlpool"]
                .iter()
                .map(|a| a.as_bytes().to_vec())
                .collect(),
            hmac_calls: RefCell::new(Vec::new()),
            salt_answer: HookValue::Str("k".repeat(100)),
            salt_calls: RefCell::new(Vec::new()),
        }
    }

    fn with(mut self, name: &str, value: PhpValue) -> World {
        self.constants.insert(name.to_owned(), value);
        self
    }
}

impl Constants for World {
    fn is_true(&self, name: &str) -> Result<bool, UserError> {
        unreachable!("wp_salt() reads constant values, not is_true({name})")
    }
    fn is_defined(&self, name: &str) -> Result<bool, UserError> {
        Ok(self.constants.contains_key(name))
    }
    fn value(&self, name: &str) -> Result<Option<PhpValue>, UserError> {
        Ok(self.constants.get(name).cloned())
    }
}

impl Translator for World {
    fn translate(&self, text: &str, _context: Option<&str>) -> Result<String, UserError> {
        Ok(self
            .translations
            .get(text)
            .cloned()
            .unwrap_or_else(|| text.to_owned()))
    }
}

impl Notices for World {
    fn doing_it_wrong(&self, function: &str, _: &str, _: &str) -> Result<(), UserError> {
        unreachable!("no notice here: {function}")
    }
    fn deprecated_function(&self, function: &str, _: &str, _: &str) -> Result<(), UserError> {
        unreachable!("no notice here: {function}")
    }
    fn deprecated_hook(&self, hook: &str, _: &str, _: &str) -> Result<(), UserError> {
        unreachable!("no notice here: {hook}")
    }
}

impl Sites for World {
    fn is_multisite(&self) -> Result<bool, UserError> {
        Ok(self.multisite)
    }
    fn current_blog_id(&self) -> Result<u64, UserError> {
        Ok(self.blog)
    }
    fn blog_prefix(&self, _: u64) -> Result<Vec<u8>, UserError> {
        unreachable!()
    }
    fn blog_option(&self, _: u64, _: &[u8], _: &PhpValue) -> Result<PhpValue, UserError> {
        unreachable!()
    }
    fn update_blog_option(&self, _: u64, _: &[u8], _: &PhpValue) -> Result<bool, UserError> {
        unreachable!()
    }
    fn current_network_id(&self) -> Result<u64, UserError> {
        Ok(self.network)
    }
}

impl NetworkOptions for World {
    fn get_network_option(
        &self,
        network_id: Option<u64>,
        name: &str,
        default: Option<HookValue>,
    ) -> Result<HookValue, OptionsError> {
        assert!(default.is_none(), "get_site_option() takes no default here");
        self.option_reads
            .borrow_mut()
            .push((network_id, name.to_owned()));
        Ok(self
            .options
            .borrow()
            .get(name)
            .map(to_hook_value)
            .unwrap_or(HookValue::Bool(false)))
    }
    fn add_network_option(
        &self,
        _: Option<u64>,
        _: &str,
        _: HookValue,
    ) -> Result<bool, OptionsError> {
        self.option_writes.set(self.option_writes.get() + 1);
        Ok(false)
    }
    fn update_network_option(
        &self,
        _: Option<u64>,
        _: &str,
        _: HookValue,
    ) -> Result<bool, OptionsError> {
        self.option_writes.set(self.option_writes.get() + 1);
        Ok(false)
    }
    fn delete_network_option(&self, _: Option<u64>, _: &str) -> Result<bool, OptionsError> {
        self.option_writes.set(self.option_writes.get() + 1);
        Ok(false)
    }
}

impl SaltSource for World {
    fn wp_salt(&self, scheme: &HookValue) -> Result<HookValue, UserError> {
        self.salt_calls.borrow_mut().push(scheme.clone());
        Ok(self.salt_answer.clone())
    }
}

impl HashHmac for World {
    fn algos(&self) -> Result<Vec<Vec<u8>>, UserError> {
        Ok(self.algos.clone())
    }
    fn hmac(&self, algo: &[u8], data: &PhpValue, key: &PhpValue) -> Result<PhpValue, UserError> {
        self.hmac_calls
            .borrow_mut()
            .push((algo.to_vec(), data.clone(), key.clone()));
        Ok(s("from-the-port"))
    }
}

impl KeyedHasher for World {
    fn wp_hash(&self, _: &HookValue, _: &HookValue, _: &HookValue) -> Result<HookValue, UserError> {
        unreachable!("Task 5 doesn't hash through the port")
    }
}

impl NonceTick for World {
    fn wp_nonce_tick(&self, _: &HookValue) -> Result<HookValue, UserError> {
        unreachable!()
    }
}

impl NonceVerifier for World {
    fn wp_verify_nonce(&self, _: &HookValue, _: &HookValue) -> Result<HookValue, UserError> {
        unreachable!()
    }
}

impl CurrentUserGetter for World {
    fn wp_get_current_user(&self) -> Result<HookValue, UserError> {
        unreachable!()
    }
}

impl SessionTokenSource for World {
    fn token(&self) -> Result<PhpValue, UserError> {
        unreachable!()
    }
}

impl Redirects for World {
    fn admin_url(&self) -> Result<PhpValue, UserError> {
        unreachable!()
    }
    fn referer(&self) -> Result<PhpValue, UserError> {
        unreachable!()
    }
}

impl Die for World {
    fn nonce_ays(&self, _: &HookValue) -> Result<(), UserError> {
        unreachable!()
    }
    fn wp_die(&self, _: &PhpValue, _: i64) -> Result<(), UserError> {
        unreachable!()
    }
    fn die(&self, _: &PhpValue) -> Result<(), UserError> {
        unreachable!()
    }
    fn doing_ajax(&self) -> Result<bool, UserError> {
        unreachable!()
    }
}

impl RequestValues for World {
    fn post(&self, _: &str) -> Result<Option<PhpValue>, UserError> {
        unreachable!()
    }
    fn set_post(&self, _: &str, _: &PhpValue) -> Result<(), UserError> {
        unreachable!()
    }
    fn cookie(&self, _: &str) -> Result<Option<PhpValue>, UserError> {
        unreachable!()
    }
    fn global(&self, _: &str) -> Result<HookValue, UserError> {
        unreachable!()
    }
    fn set_global(&self, _: &str, _: &HookValue) -> Result<(), UserError> {
        unreachable!()
    }
}

impl Microtime for World {
    fn microtime(&self) -> Result<Vec<u8>, UserError> {
        unreachable!()
    }
}

/// A secret's place in the memory store: its scope and name.
type Slot = (Scope, String);

/// Where the memory store fails, when it does.
#[derive(Clone, Copy, Debug, PartialEq)]
enum At {
    Get,
    Create,
}

/// A memory [`SecretsStore`] that counts its calls and can fail on demand.
#[derive(Default)]
struct Store {
    records: RefCell<HashMap<(Scope, String), Vec<u8>>>,
    gets: RefCell<Vec<(Scope, String)>>,
    creates: RefCell<Vec<(Scope, String)>>,
    fault: RefCell<Option<(At, SecretsError)>>,
    /// A record another replica stores between this one's `get` and its `get_or_create`.
    race: RefCell<Option<(Slot, Vec<u8>)>>,
}

impl Store {
    fn seed(&self, scope: Scope, name: &str, value: &str) {
        self.records
            .borrow_mut()
            .insert((scope, name.to_owned()), value.as_bytes().to_vec());
    }

    fn failing(at: At, error: SecretsError) -> Store {
        let store = Store::default();
        *store.fault.borrow_mut() = Some((at, error));
        store
    }

    fn fail(&self, at: At) -> Result<(), SecretsError> {
        match &*self.fault.borrow() {
            Some((where_, e)) if *where_ == at => Err(e.clone()),
            _ => Ok(()),
        }
    }

    fn stored(&self, scope: Scope, name: &str) -> Option<String> {
        self.records
            .borrow()
            .get(&(scope, name.to_owned()))
            .map(|v| String::from_utf8(v.clone()).expect("UTF-8"))
    }
}

fn secret(value: &[u8]) -> Secret {
    Secret::new(Zeroizing::new(value.to_vec()), "0123456789abcdef".into())
}

impl SecretsStore for Store {
    fn get(&self, scope: &Scope, name: &SecretName) -> Result<Option<Secret>, SecretsError> {
        self.gets
            .borrow_mut()
            .push((*scope, name.as_str().to_owned()));
        self.fail(At::Get)?;
        Ok(self
            .records
            .borrow()
            .get(&(*scope, name.as_str().to_owned()))
            .map(|v| secret(v)))
    }

    fn get_or_create(
        &self,
        scope: &Scope,
        name: &SecretName,
        generate: &dyn Fn() -> Result<Zeroizing<Vec<u8>>, SecretsError>,
    ) -> Result<Secret, SecretsError> {
        self.creates
            .borrow_mut()
            .push((*scope, name.as_str().to_owned()));
        self.fail(At::Create)?;
        if let Some((key, value)) = self.race.borrow_mut().take() {
            self.records.borrow_mut().insert(key, value);
        }
        let key = (*scope, name.as_str().to_owned());
        if let Some(v) = self.records.borrow().get(&key) {
            return Ok(secret(v));
        }
        let value = generate()?;
        self.records.borrow_mut().insert(key, value.to_vec());
        Ok(secret(&value))
    }
}

fn hooks() -> WpHookApi {
    WpHookApi::new(Rc::new(MemoryHookStore::new()), Rc::new(IgnoreDeprecations))
}

type Log = Rc<RefCell<Vec<(String, String)>>>;

/// One request's ports, a log that records its lines, and a fresh request cache.
struct Request<'a> {
    world: &'a World,
    store: &'a Store,
    hooks: WpHookApi,
    log: Log,
    cache: SaltCache,
}

impl<'a> Request<'a> {
    fn new(world: &'a World, store: &'a Store) -> Request<'a> {
        Request {
            world,
            store,
            hooks: hooks(),
            log: Rc::new(RefCell::new(Vec::new())),
            cache: SaltCache::new(),
        }
    }

    fn with_ports<T>(&self, run: impl FnOnce(&KeyPorts<'_>) -> T) -> T {
        let log = self.log.clone();
        let write = move |event: &str, detail: &str| {
            log.borrow_mut().push((event.to_owned(), detail.to_owned()));
        };
        let w = self.world;
        let ports = KeyPorts {
            hooks: &self.hooks,
            constants: w,
            translator: w,
            notices: w,
            sites: w,
            network: w,
            secrets: self.store,
            salt: w,
            hasher: w,
            tick: w,
            verifier: w,
            current: w,
            token: w,
            hmac: w,
            redirects: w,
            stops: w,
            request: w,
            clock: w,
            log: &write,
        };
        run(&ports)
    }

    fn salt_of(&self, scheme: &PhpValue) -> (String, bool) {
        let (value, stand_in) = self
            .with_ports(|ports| salt(scheme, &self.cache, ports))
            .expect("wp_salt()");
        (text(&value), stand_in)
    }

    fn salt(&self, scheme: &str) -> String {
        let (value, stand_in) = self.salt_of(&s(scheme));
        assert!(!stand_in, "{scheme} is no stand-in");
        value
    }

    fn hash(
        &self,
        data: PhpValue,
        scheme: PhpValue,
        algo: PhpValue,
    ) -> Result<PhpValue, UserError> {
        self.with_ports(|ports| hash(&data, &scheme, &algo, ports))
    }
}

/// Records every call of `hook`'s arguments, answering `append` after the value.
fn record(hooks: &WpHookApi, hook: &str, append: &'static str) -> Rc<RefCell<Vec<Vec<HookValue>>>> {
    let seen = Rc::new(RefCell::new(Vec::new()));
    let log = seen.clone();
    hooks
        .add_filter(
            &HookName::from(hook),
            Callback::rust("record", move |args: &[HookValue]| {
                log.borrow_mut().push(args.to_vec());
                let value = from_hook_value(&args[0]).expect("a plain value");
                let mut bytes = speedyspec_php_serialize::semantics::to_php_string(&value);
                bytes.extend_from_slice(append.as_bytes());
                Ok(HookValue::Bytes(bytes))
            }),
            &HookValue::Int(10),
            2,
        )
        .expect("add_filter");
    seen
}

const SITE: Scope = Scope::Site {
    network: 1,
    blog: 1,
};

/// A store holding every salt secret of the site as `S:{name}`.
fn seeded() -> Store {
    let store = Store::default();
    for name in [
        "auth_key",
        "auth_salt",
        "secure_auth_key",
        "secure_auth_salt",
        "logged_in_key",
        "logged_in_salt",
        "nonce_key",
        "nonce_salt",
        "secret_key",
    ] {
        store.seed(
            SITE,
            &format!("speedyspec.salt.{name}"),
            &format!("S:{name}"),
        );
    }
    store
}

fn md5(data: &str, key: &str) -> String {
    hmac_hex(b"md5", data.as_bytes(), key.as_bytes()).expect("md5")
}

fn in_alphabet(value: &str) -> bool {
    value.bytes().all(|b| PASSWORD_CHARS.contains(&b))
}

// ---------------------------------------------------------------------------------------------------------------
// The tests.

/// Review Focus 1: the constants `wp_salt()` ignores, and the two `SECRET_*` constants' reach.
#[test]
fn constants_wordpress_ignores() {
    let answer = |world: World, scheme: &str| Request::new(&world, &seeded()).salt(scheme);

    // A usable constant is used (the control).
    assert_eq!(
        answer(World::new().with("AUTH_KEY", s("unique")), "auth"),
        "uniqueS:auth_salt"
    );

    // The default phrase.
    assert_eq!(
        answer(World::new().with("AUTH_KEY", s(PHRASE)), "auth"),
        "S:auth_keyS:auth_salt"
    );

    // Its translation (`__( 'put your unique phrase here' )`), but only when it is the translation.
    let mut translated = World::new().with("AUTH_KEY", s("phrase traduite"));
    translated
        .translations
        .insert(PHRASE.into(), "phrase traduite".into());
    assert_eq!(answer(translated, "auth"), "S:auth_keyS:auth_salt");
    assert_eq!(
        answer(World::new().with("AUTH_KEY", s("phrase traduite")), "auth"),
        "phrase traduiteS:auth_salt"
    );

    // A value two constants share: both are ignored.
    let shared = || {
        World::new()
            .with("AUTH_KEY", s("same"))
            .with("SECURE_AUTH_KEY", s("same"))
    };
    assert_eq!(answer(shared(), "auth"), "S:auth_keyS:auth_salt");
    assert_eq!(
        answer(shared(), "secure_auth"),
        "S:secure_auth_keyS:secure_auth_salt"
    );

    // `SECRET_KEY === NONCE_SALT`: neither keys anything.
    let crossed = || {
        World::new()
            .with("SECRET_KEY", s("shared"))
            .with("NONCE_SALT", s("shared"))
    };
    assert_eq!(answer(crossed(), "auth"), "S:auth_keyS:auth_salt");
    assert_eq!(answer(crossed(), "nonce"), "S:nonce_keyS:nonce_salt");
    assert_eq!(
        answer(crossed(), "custom"),
        format!("S:secret_key{}", md5("custom", "S:secret_key"))
    );

    // PHP's array keys: the int 12345 and the string '12345' are one key, so they are a duplicate.
    let mixed = World::new()
        .with("AUTH_KEY", PhpValue::Int(12345))
        .with("NONCE_KEY", s("12345"));
    assert_eq!(answer(mixed, "auth"), "S:auth_keyS:auth_salt");

    // Falsy constants.
    for falsy in [
        s(""),
        s("0"),
        PhpValue::Int(0),
        PhpValue::Bool(false),
        PhpValue::Null,
    ] {
        assert_eq!(
            answer(World::new().with("AUTH_KEY", falsy.clone()), "auth"),
            "S:auth_keyS:auth_salt",
            "{falsy:?}"
        );
    }

    // `SECRET_KEY` alone keys every scheme, the unknown ones too, and no key secret is read.
    let secret_key = || World::new().with("SECRET_KEY", s("sk"));
    for scheme in ["auth", "secure_auth", "logged_in", "nonce"] {
        let world = secret_key();
        let store = seeded();
        assert_eq!(
            Request::new(&world, &store).salt(scheme),
            format!("skS:{scheme}_salt")
        );
        assert!(
            store
                .gets
                .borrow()
                .iter()
                .all(|(_, n)| !n.ends_with("_key")),
            "{scheme} read a key secret: {:?}",
            store.gets.borrow()
        );
    }
    assert_eq!(
        answer(secret_key(), "custom"),
        format!("sk{}", md5("custom", "sk"))
    );

    // `SECRET_SALT` salts `auth` only.
    let secret_salt = || World::new().with("SECRET_SALT", s("ss"));
    assert_eq!(answer(secret_salt(), "auth"), "S:auth_keyss");
    assert_eq!(answer(secret_salt(), "nonce"), "S:nonce_keyS:nonce_salt");
    assert_eq!(
        answer(secret_salt(), "secure_auth"),
        "S:secure_auth_keyS:secure_auth_salt"
    );

    // A usable `{SCHEME}_{TYPE}` replaces them.
    let both = || {
        World::new()
            .with("SECRET_KEY", s("sk"))
            .with("SECRET_SALT", s("ss"))
            .with("AUTH_KEY", s("ak"))
            .with("AUTH_SALT", s("as"))
    };
    assert_eq!(answer(both(), "auth"), "akas");
    assert_eq!(answer(both(), "nonce"), "skS:nonce_salt");
}

/// Each scheme reads and creates its two secrets in the right scope; an unknown scheme uses `secret_key`.
#[test]
fn secret_per_scheme() {
    for multisite in [false, true] {
        let mut world = World::new();
        world.multisite = multisite;
        world.network = 2;
        world.blog = 3;
        let scope = if multisite {
            Scope::Network { network: 2 }
        } else {
            Scope::Site {
                network: 2,
                blog: 3,
            }
        };
        let store = Store::default();
        let request = Request::new(&world, &store);
        for scheme in ["auth", "secure_auth", "logged_in", "nonce"] {
            let value = request.salt(scheme);
            assert_eq!(value.len(), 128, "{scheme}");
            let names = [
                format!("speedyspec.salt.{scheme}_key"),
                format!("speedyspec.salt.{scheme}_salt"),
            ];
            assert_eq!(
                &store.gets.borrow()[store.gets.borrow().len() - 2..],
                [(scope, names[0].clone()), (scope, names[1].clone())],
                "{scheme} reads"
            );
            assert_eq!(
                &store.creates.borrow()[store.creates.borrow().len() - 2..],
                [(scope, names[0].clone()), (scope, names[1].clone())],
                "{scheme} creates"
            );
            assert_eq!(
                format!(
                    "{}{}",
                    store.stored(scope, &names[0]).expect("key"),
                    store.stored(scope, &names[1]).expect("salt")
                ),
                value
            );
        }

        let before = store.gets.borrow().len();
        let custom = request.salt("custom");
        assert_eq!(
            store.gets.borrow()[before..],
            [(scope, "speedyspec.salt.secret_key".to_owned())]
        );
        let key = store
            .stored(scope, "speedyspec.salt.secret_key")
            .expect("secret_key");
        assert_eq!(custom, format!("{key}{}", md5("custom", &key)));
    }

    // An int scheme is unknown (the check is strict), and its salt is PHP's
    // `hash_hmac( 'md5', '5', str_repeat( 'k', 100 ) )`.
    let world = World::new();
    let store = Store::default();
    store.seed(SITE, "speedyspec.salt.secret_key", &"k".repeat(100));
    let request = Request::new(&world, &store);
    let seen = record(&request.hooks, "salt", "");
    let (value, stand_in) = request.salt_of(&PhpValue::Int(5));
    assert!(!stand_in);
    assert_eq!(
        value,
        format!("{}86780c91617e958cef17db41701e07ea", "k".repeat(100))
    );
    assert_eq!(seen.borrow()[0][1], HookValue::Int(5));
}

/// Review Focus 3: WordPress's option row is imported once when truthy, then never read or written again.
#[test]
fn import_once() {
    let world = World::new();
    world
        .options
        .borrow_mut()
        .insert("auth_key".into(), s("imported-auth-key"));
    world
        .options
        .borrow_mut()
        .insert("auth_salt".into(), s("0"));
    world.options.borrow_mut().insert("nonce_key".into(), s(""));
    world
        .options
        .borrow_mut()
        .insert("nonce_salt".into(), PhpValue::Int(42));
    let store = Store::default();

    let first = Request::new(&world, &store).salt("auth");
    assert_eq!(
        store.stored(SITE, "speedyspec.salt.auth_key").as_deref(),
        Some("imported-auth-key")
    );
    let generated = store
        .stored(SITE, "speedyspec.salt.auth_salt")
        .expect("salt");
    assert_ne!(generated, "0", "'0' is not imported");
    assert_eq!(generated.len(), 64);
    assert!(in_alphabet(&generated));
    assert_eq!(first, format!("imported-auth-key{generated}"));
    assert_eq!(
        *world.option_reads.borrow(),
        [
            (None, "auth_key".to_owned()),
            (None, "auth_salt".to_owned())
        ],
        "get_site_option(), each once"
    );

    let nonce = Request::new(&world, &store).salt("nonce");
    let nonce_key = store
        .stored(SITE, "speedyspec.salt.nonce_key")
        .expect("key");
    assert_eq!(nonce_key.len(), 64, "'' is not imported");
    assert_eq!(
        nonce,
        format!("{nonce_key}42"),
        "an int row is imported as PHP prints it"
    );

    // A changed row changes nothing, and isn't read again.
    world
        .options
        .borrow_mut()
        .insert("auth_key".into(), s("changed"));
    let reads = world.option_reads.borrow().len();
    assert_eq!(Request::new(&world, &store).salt("auth"), first);
    assert_eq!(world.option_reads.borrow().len(), reads);
    assert_eq!(world.option_writes.get(), 0, "the row is never written");

    // With the secret already there, the row is never read.
    let world = World::new();
    world
        .options
        .borrow_mut()
        .insert("auth_key".into(), s("ignored"));
    Request::new(&world, &seeded()).salt("auth");
    assert!(world.option_reads.borrow().is_empty());
}

/// A generated key: 64 characters of `wp_generate_password( 64, true, true )`'s alphabet, fresh each time.
#[test]
fn generated_shape() {
    assert_eq!(
        PASSWORD_CHARS,
        b"abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789!@#$%^&*()-_ []{}<>~`+=,.;:/?|"
    );
    assert_eq!(PASSWORD_CHARS.len(), 92);
    let a = generate_key(64).expect("a key");
    let b = generate_key(64).expect("a key");
    for key in [&a, &b] {
        assert_eq!(key.expose().len(), 64);
        assert!(key.expose().iter().all(|c| PASSWORD_CHARS.contains(c)));
    }
    assert_ne!(a.expose(), b.expose());

    // Over many draws every character turns up: no part of the alphabet is cut off.
    let many = generate_key(92 * 200).expect("a key");
    for c in PASSWORD_CHARS {
        assert!(many.expose().contains(c), "{}", *c as char);
    }
}

/// The second call in a request reads no secret, but the `salt` filter runs every time.
#[test]
fn cached_for_the_request() {
    let world = World::new();
    let store = seeded();
    let request = Request::new(&world, &store);
    let seen = record(&request.hooks, "salt", "!");
    assert_eq!(request.salt("auth"), "S:auth_keyS:auth_salt!");
    let reads = store.gets.borrow().len();
    assert_eq!(reads, 2);
    assert_eq!(
        request.salt("auth"),
        "S:auth_keyS:auth_salt!",
        "the cache holds the value before the filter"
    );
    assert_eq!(store.gets.borrow().len(), reads);
    assert_eq!(
        *seen.borrow(),
        vec![
            vec![
                HookValue::Str("S:auth_keyS:auth_salt".into()),
                HookValue::Str("auth".into())
            ];
            2
        ]
    );

    // Another request reads again.
    Request::new(&world, &store).salt("auth");
    assert_eq!(store.gets.borrow().len(), reads + 2);
}

/// Review Focus 2: a failing Secrets API answers a fresh stand-in, never `''`, and logs once with no value.
#[test]
fn secrets_fail_closed() {
    let faults = || {
        vec![
            SecretsError::Unavailable("no SecretsStore is bound".into()),
            SecretsError::Unavailable("the vault is sealed".into()),
            SecretsError::KeyMismatch,
            SecretsError::Tampered,
        ]
    };
    for at in [At::Get, At::Create] {
        for fault in faults() {
            let world = World::new().with("AUTH_KEY", s("constant-auth-key"));
            let store = Store::failing(at, fault.clone());
            let request = Request::new(&world, &store);

            let (nonce, stand_in) = request.salt_of(&s("nonce"));
            assert!(stand_in, "{fault:?} at {at:?}");
            assert_eq!(nonce.len(), 128, "{fault:?}: never ''");
            assert!(in_alphabet(&nonce));
            assert_ne!(nonce[..64], nonce[64..], "a fresh key per type");

            // The same request answers the same stand-in; a key from a constant stays, and is still a stand-in.
            assert_eq!(request.salt_of(&s("nonce")), (nonce.clone(), true));
            let (auth, stand_in) = request.salt_of(&s("auth"));
            assert!(stand_in);
            assert!(auth.starts_with("constant-auth-key"));
            assert_eq!(auth.len(), "constant-auth-key".len() + 64);
            let (custom, stand_in) = request.salt_of(&s("custom"));
            assert!(stand_in);
            assert_eq!(custom.len(), 64 + 32);

            // Logged once, with the error's Display and no value.
            let log = request.log.borrow();
            assert_eq!(
                *log,
                [("users_keys_unavailable".to_owned(), fault.to_string())],
                "{fault:?}"
            );
            for (_, line) in log.iter() {
                for part in [
                    &nonce[..64],
                    &nonce[64..],
                    &auth[auth.len() - 64..],
                    &custom[..64],
                ] {
                    assert!(!line.contains(part));
                }
            }
            assert!(
                store.records.borrow().is_empty(),
                "a stand-in is never stored"
            );

            // Another request answers another stand-in.
            let other = Request::new(&world, &store);
            let (again, stand_in) = other.salt_of(&s("nonce"));
            assert!(stand_in);
            assert_ne!(again, nonce, "{fault:?}");
        }
    }
}

/// No `Debug` here holds a key byte, as text or as numbers.
#[test]
fn keys_debug_redacts() {
    const KEY: &str = "SECRETKEYMATERIAL";
    let numbers = |text: &str| {
        text.bytes()
            .take(4)
            .map(|b| b.to_string())
            .collect::<Vec<_>>()
            .join(", ")
    };
    let clean = |debug: String, what: &str| {
        assert!(!debug.contains(KEY), "{what}: {debug}");
        assert!(!debug.contains("CONSTANTKEY"), "{what}: {debug}");
        assert!(!debug.contains(&numbers(KEY)), "{what}: {debug}");
        assert!(!debug.contains(&numbers("CONSTANTKEY")), "{what}: {debug}");
    };

    let world = World::new().with("SECRET_KEY", s("CONSTANTKEY"));
    let store = Store::default();
    store.seed(SITE, "speedyspec.salt.auth_salt", KEY);
    let request = Request::new(&world, &store);
    request.salt("auth");
    let debug = format!("{:?}", request.cache);
    assert!(debug.contains("auth"), "the schemes are shown: {debug}");
    clean(debug, "SaltCache");

    let answer = SaltAnswer {
        value: Redacted::new(KEY.as_bytes().to_vec()),
        stand_in: false,
    };
    clean(format!("{answer:?}"), "SaltAnswer");

    // The errors: an unsupported algorithm and an illegal scheme, with a secret salt answered.
    let mut world = World::new();
    world.salt_answer = HookValue::Str(KEY.into());
    let request = Request::new(&world, &store);
    let error = request
        .hash(s("data"), s("auth"), s("nope"))
        .expect_err("unsupported");
    clean(format!("{error:?}"), "the algorithm error");
    clean(error.to_string(), "the algorithm error's Display");
    let error = request
        .with_ports(|ports| salt(&PhpValue::Array(Vec::new()), &request.cache, ports))
        .expect_err("an array scheme");
    clean(format!("{error:?}"), "the scheme error");
}

/// `hash_hmac()` byte for byte for md5, sha1 and sha256; the port for the rest; RC2's exception otherwise.
#[test]
fn hash_algorithms() {
    // PHP 8.5: hash_hmac( 'md5', 'data', 'key' ), hash_hmac( 'sha1', 'data', 'key' ),
    // hash_hmac( 'sha256', 'data', 'key' ), hash_hmac( 'md5', '', '' ).
    let hex = |algo: &str, data: &str, key: &str| {
        hmac_hex(algo.as_bytes(), data.as_bytes(), key.as_bytes())
    };
    assert_eq!(
        hex("md5", "data", "key").as_deref(),
        Some("9d5c73ef85594d34ec4438b7c97e51d8")
    );
    assert_eq!(
        hex("sha1", "data", "key").as_deref(),
        Some("104152c5bfdca07bc633eebd46199f0255c9f49d")
    );
    assert_eq!(
        hex("sha256", "data", "key").as_deref(),
        Some("5031fe3d989c6d1537a013fa6e739da23463fdaec3b70137d828e36ace221bd0")
    );
    assert_eq!(
        hex("md5", "", "").as_deref(),
        Some("74e6f7298a9c2d168935f58c001bad88")
    );
    assert_eq!(hex("whirlpool", "data", "key"), None);
    assert_eq!(hex("MD5", "data", "key"), None);

    // Through wp_hash(), with the salt port answering str_repeat( 'k', 100 ) (longer than a block, so hashed):
    // hash_hmac( 'md5', '5', $k ), hash_hmac( 'sha1', '', $k ), hash_hmac( 'sha256', 'The quick brown fox', $k ).
    let mut world = World::new();
    world.translations.insert(
        FORMAT.into(),
        "Algorithme %1$s inconnu. Connus : %2$s".into(),
    );
    let store = Store::default();
    let request = Request::new(&world, &store);
    let wp_hash = |data: &str, algo: &str| {
        request
            .hash(s(data), s("auth"), s(algo))
            .expect("wp_hash()")
    };
    assert_eq!(wp_hash("5", "md5"), s("86780c91617e958cef17db41701e07ea"));
    assert_eq!(
        wp_hash("", "sha1"),
        s("10e662acd95fe69433326f84609dcfad9e5cb1d1")
    );
    assert_eq!(
        wp_hash("The quick brown fox", "sha256"),
        s("4932d9be9aab7ee4618b6390795b1c7468d4cb30043784bac4d195907d9433d9")
    );
    assert!(world.hmac_calls.borrow().is_empty(), "Rust computes these");

    // Another algorithm of hash_hmac_algos() goes through PHP's hash_hmac().
    assert_eq!(wp_hash("data", "whirlpool"), s("from-the-port"));
    assert_eq!(
        *world.hmac_calls.borrow(),
        [(b"whirlpool".to_vec(), s("data"), s(&"k".repeat(100)))]
    );

    // The check is strict: 'MD5' and an int fail, with RC2's sprintf( __( … ) ) message.
    for (algo, shown) in [
        (s("MD5"), "MD5"),
        (s("invalid"), "invalid"),
        (PhpValue::Int(5), "5"),
        (PhpValue::Array(Vec::new()), "Array"),
    ] {
        match request.hash(s("data"), s("auth"), algo) {
            Err(UserError::Thrown { class, message }) => {
                assert_eq!(class, "InvalidArgumentException");
                assert_eq!(
                    message,
                    format!("Algorithme {shown} inconnu. Connus : md5, sha1, sha256, whirlpool")
                );
            }
            other => panic!("{shown}: {other:?}"),
        }
    }
    let untranslated = World::new();
    let request = Request::new(&untranslated, &store);
    match request.hash(s("data"), s("auth"), s("MD5")) {
        Err(UserError::Thrown { message, .. }) => assert_eq!(
            message,
            "Unsupported hashing algorithm: MD5. Supported algorithms are: md5, sha1, sha256, whirlpool"
        ),
        other => panic!("{other:?}"),
    }

    // A salt or data that isn't a string reaches PHP's hash_hmac(), which converts it as PHP does.
    let mut odd = World::new();
    odd.salt_answer = HookValue::Int(12345);
    let request = Request::new(&odd, &store);
    assert_eq!(
        request
            .hash(PhpValue::Null, s("auth"), s("md5"))
            .expect("wp_hash()"),
        s("from-the-port")
    );
    assert_eq!(
        *odd.hmac_calls.borrow(),
        [(b"md5".to_vec(), PhpValue::Null, PhpValue::Int(12345))]
    );
}

/// `wp_hash()` keys with what the `SaltSource` port answers, called first with the scheme as passed.
#[test]
fn hash_calls_the_salt_port() {
    let mut world = World::new();
    world.salt_answer = HookValue::Str("fake-salt".into());
    let store = Store::default();
    let request = Request::new(&world, &store);
    // PHP 8.5: hash_hmac( 'md5', 'the data', 'fake-salt' ), hash_hmac( 'sha256', '5', 'fake-salt' ).
    assert_eq!(
        request
            .hash(s("the data"), s("nonce"), s("md5"))
            .expect("wp_hash()"),
        s("9a31be560841831495dd3d39cd6b10bb")
    );
    assert_eq!(
        request
            .hash(s("5"), PhpValue::Int(7), s("sha256"))
            .expect("wp_hash()"),
        s("54b4039cbf547905c7cae35024b44b5ef1b00d029260d6d043dd65a20fcd40de")
    );
    // The salt comes first, even for an algorithm that then throws.
    request
        .hash(s("x"), s("auth"), s("MD5"))
        .expect_err("unsupported");
    assert_eq!(
        *world.salt_calls.borrow(),
        [
            HookValue::Str("nonce".into()),
            HookValue::Int(7),
            HookValue::Str("auth".into())
        ]
    );
    assert!(
        store.gets.borrow().is_empty(),
        "no secret is read: the port answers"
    );
}

/// A stored salt PHP finds falsy (`''` or `'0'`) is never a key: RC2 regenerates one (`! $values[ $type ]`), and
/// the port, which can't replace a stored record, fails closed. Whether `get` answers it or the record
/// `get_or_create` finds (another replica's) does.
#[test]
fn falsy_secret_fails_closed() {
    for falsy in ["", "0"] {
        for raced in [false, true] {
            let world = World::new();
            let store = Store::default();
            let name = (SITE, "speedyspec.salt.nonce_key".to_owned());
            if raced {
                *store.race.borrow_mut() = Some((name, falsy.as_bytes().to_vec()));
            } else {
                store.seed(SITE, "speedyspec.salt.nonce_key", falsy);
            }
            store.seed(SITE, "speedyspec.salt.nonce_salt", "S:nonce_salt");
            let request = Request::new(&world, &store);

            let (value, stand_in) = request.salt_of(&s("nonce"));
            assert!(stand_in, "{falsy:?} (raced: {raced}) is a stand-in");
            assert_eq!(
                value.len(),
                64 + "S:nonce_salt".len(),
                "{falsy:?}: never ''"
            );
            let key = &value[..64];
            assert!(in_alphabet(key));
            assert!(value.ends_with("S:nonce_salt"));
            assert_eq!(request.salt_of(&s("nonce")), (value.clone(), true));

            let log = request.log.borrow();
            assert_eq!(log.len(), 1, "logged once");
            assert_eq!(log[0].0, "users_keys_unavailable");
            assert!(!log[0].1.contains(key) && !log[0].1.contains("S:nonce_salt"));
            assert_eq!(
                store.stored(SITE, "speedyspec.salt.nonce_key").as_deref(),
                Some(falsy),
                "the stored record is left alone"
            );

            // Another request answers another stand-in.
            let (again, stand_in) = Request::new(&world, &store).salt_of(&s("nonce"));
            assert!(stand_in);
            assert_ne!(again, value);
        }
    }
}

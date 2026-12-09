//! `wp_salt()`'s key lookup and `wp_hash()` (pluggable.php L2594-L2746, WordPress 7.2-RC2) over the real Hook API,
//! a memory Secrets store and fakes of the other ports; then the nonces and the referer checks (L1380-L1464 and
//! L2451-L2558) over one site whose pluggable ports loop back into the Rust rules, as the natives do.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;

use speedyspec_php_serialize::{PhpKey, PhpValue, from_hook_value, to_hook_value};
use speedyspec_secrets_contracts::{
    Scope, Secret, SecretName, SecretsError, SecretsStore, Zeroizing,
};
use speedyspec_wp_hooks::{IgnoreDeprecations, WpHookApi};
use speedyspec_wp_hooks_contracts::{Callback, HookName, HookValue};
use speedyspec_wp_hooks_memory::MemoryHookStore;
use speedyspec_wp_options_contracts::{NetworkOptions, OptionsError};
use speedyspec_wp_users::{
    KeyPorts, PASSWORD_CHARS, PlainProperties, PropertyReader, SaltAnswer, SaltCache,
    check_admin_referer, check_ajax_referer, create_nonce, generate_key, hash, hmac_hex,
    nonce_tick, php_concat, salt, verify_nonce,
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

impl PropertyReader for World {
    fn prop(&self, _: &HookValue, name: &str) -> Result<PhpValue, UserError> {
        unreachable!("Task 5 reads no property: {name}")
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
            props: w,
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

// ---------------------------------------------------------------------------------------------------------------
// The nonces and the referer checks: one site whose pluggable ports (`wp_salt`, `wp_hash`, `wp_nonce_tick` and
// `wp_verify_nonce`) loop back into the Rust rules, as the natives do, with every call written down in order.

/// The recordings' frozen clock, 2026-01-01 00:00:00 UTC, which lies on a tick boundary (43200 × 40908).
const CLOCK: i64 = 1_767_225_600;
/// The recorder's fixed test session token (compat/users-keys/setup.php).
const TOKEN: &str = "CompatSessionToken0123456789abcdefghijklmno";
/// `wp_salt( 'nonce' )` under `keys_fixed`' constants, which the logs write as [`NONCE_SALT_SEEN`] so no failure
/// message prints a key.
const NONCE_SALT: &str = "compat-nonce-keycompat-nonce-salt";
const NONCE_SALT_SEEN: &str = "{nonce salt}";
/// `check_admin_referer()`'s and `check_ajax_referer()`'s `_doing_it_wrong()` message.
const SPECIFY: &str = "You should specify an action to be verified by using the first parameter.";
const ADMIN_URL: &str = "http://example.org/wp-admin/";

/// `keys_fixed`' eight constants.
fn keys_fixed() -> HashMap<String, PhpValue> {
    [
        ("AUTH_KEY", "compat-auth-key"),
        ("SECURE_AUTH_KEY", "compat-secure-auth-key"),
        ("LOGGED_IN_KEY", "compat-logged-in-key"),
        ("NONCE_KEY", "compat-nonce-key"),
        ("AUTH_SALT", "compat-auth-salt"),
        ("SECURE_AUTH_SALT", "compat-secure-auth-salt"),
        ("LOGGED_IN_SALT", "compat-logged-in-salt"),
        ("NONCE_SALT", "compat-nonce-salt"),
    ]
    .into_iter()
    .map(|(k, v)| (k.to_owned(), s(v)))
    .collect()
}

/// A `WP_User` as Rust holds one: an object with its `ID`.
fn wp_user(id: i64) -> HookValue {
    to_hook_value(&PhpValue::Object {
        class: "WP_User".into(),
        properties: vec![(PhpKey::Str(b"ID".to_vec()), PhpValue::Int(id))],
    })
}

/// A PHP list.
fn list(items: Vec<PhpValue>) -> PhpValue {
    PhpValue::Array(
        items
            .into_iter()
            .enumerate()
            .map(|(i, v)| (PhpKey::Int(i as i64), v))
            .collect(),
    )
}

fn plain(value: &HookValue) -> PhpValue {
    from_hook_value(value).expect("a plain value")
}

/// A hook value as the recorder writes it: lists as JSON arrays, a `WP_User` as its class and `ID`, and the
/// session token as `{token}` (and the nonce salt as [`NONCE_SALT_SEEN`]).
fn json_of(value: &HookValue) -> serde_json::Value {
    json_php(&plain(value))
}

fn json_php(value: &PhpValue) -> serde_json::Value {
    use serde_json::Value as J;
    match value {
        PhpValue::Null => J::Null,
        PhpValue::Bool(b) => J::Bool(*b),
        PhpValue::Int(i) => J::from(*i),
        PhpValue::Float(f) => serde_json::json!({ "float": f }),
        PhpValue::Str(b) => J::String(
            String::from_utf8_lossy(b)
                .replace(TOKEN, "{token}")
                .replace(NONCE_SALT, NONCE_SALT_SEEN),
        ),
        PhpValue::Array(items) => {
            let listed = items
                .iter()
                .enumerate()
                .all(|(i, (k, _))| *k == PhpKey::Int(i as i64));
            if listed {
                J::Array(items.iter().map(|(_, v)| json_php(v)).collect())
            } else {
                J::Object(
                    items
                        .iter()
                        .map(|(k, v)| {
                            let key = match k {
                                PhpKey::Int(i) => i.to_string(),
                                PhpKey::Str(s) => String::from_utf8_lossy(s).into_owned(),
                            };
                            (key, json_php(v))
                        })
                        .collect(),
                )
            }
        }
        PhpValue::Object { class, properties } => {
            let mut object = serde_json::Map::new();
            object.insert("class".into(), J::String(class.clone()));
            for (k, v) in properties {
                if let PhpKey::Str(name) = k {
                    object.insert(String::from_utf8_lossy(name).into_owned(), json_php(v));
                }
            }
            J::Object(object)
        }
        other => panic!("no JSON form here: {other:?}"),
    }
}

/// The hooks the site watches, as the recorder does.
const WATCHED: [&str; 6] = [
    "nonce_user_logged_out",
    "nonce_life",
    "salt",
    "wp_verify_nonce_failed",
    "check_admin_referer",
    "check_ajax_referer",
];

/// One site for one request.
struct Site {
    constants: HashMap<String, PhpValue>,
    translations: RefCell<HashMap<String, String>>,
    clock: Cell<i64>,
    user: RefCell<HookValue>,
    token: RefCell<PhpValue>,
    request: RefCell<HashMap<String, PhpValue>>,
    admin_url: RefCell<PhpValue>,
    referer: RefCell<PhpValue>,
    ajax: Cell<bool>,
    /// What `microtime()` answers instead of the clock, when set.
    microtime: RefCell<Option<Vec<u8>>>,
    hooks: WpHookApi,
    cache: SaltCache,
    store: Store,
    /// Every port call, notice and stop, in order.
    calls: RefCell<Vec<String>>,
    /// The watched hooks, notices and PHP warnings, as the recorder writes its `log`.
    log: RefCell<Vec<serde_json::Value>>,
    /// The raw arguments `wp_verify_nonce_failed` received.
    failed: RefCell<Vec<Vec<HookValue>>>,
    /// What `wp_hash()` was asked to hash.
    hashed: RefCell<Vec<String>>,
    /// Answers a rebinding PHP function would give instead of the Rust rule.
    tick_answer: RefCell<Option<HookValue>>,
    hash_answer: RefCell<Option<HookValue>>,
    verify_answer: RefCell<Option<HookValue>>,
    ports: Cell<Option<&'static KeyPorts<'static>>>,
}

/// What a step runs under: the recorder's context keys.
#[derive(Clone, Default)]
struct Ctx {
    /// The current user's ID, `0` logged out.
    user: i64,
    /// Whether the logged-in cookie (and so the session token) is set.
    cookie: bool,
    /// Seconds after [`CLOCK`].
    at: i64,
    /// The recorder's named filters.
    filters: Vec<String>,
    /// Whether the `nonce` key is a stand-in: no `NONCE_*` constant, and the Secrets API unavailable.
    stand_in: bool,
}

impl Ctx {
    fn admin() -> Ctx {
        Ctx {
            user: 1,
            ..Ctx::default()
        }
    }
    fn at(mut self, at: i64) -> Ctx {
        self.at = at;
        self
    }
    fn cookie(mut self) -> Ctx {
        self.cookie = true;
        self
    }
    fn stand_in(mut self) -> Ctx {
        self.stand_in = true;
        self
    }
    fn filter(mut self, name: &str) -> Ctx {
        self.filters.push(name.to_owned());
        self
    }
}

fn ignore_log(_: &str, _: &str) {}

impl Site {
    /// A site under `keys_fixed`' constants, its ports wired and leaked for the test's life.
    fn open(ctx: &Ctx) -> &'static Site {
        let site: &'static Site = Box::leak(Box::new(Site {
            constants: keys_fixed()
                .into_iter()
                .filter(|(name, _)| !(ctx.stand_in && name.starts_with("NONCE_")))
                .collect(),
            translations: RefCell::new(HashMap::new()),
            clock: Cell::new(CLOCK + ctx.at),
            user: RefCell::new(wp_user(ctx.user)),
            token: RefCell::new(s(if ctx.cookie { TOKEN } else { "" })),
            request: RefCell::new(HashMap::new()),
            admin_url: RefCell::new(s(ADMIN_URL)),
            referer: RefCell::new(PhpValue::Bool(false)),
            ajax: Cell::new(false),
            microtime: RefCell::new(None),
            hooks: hooks(),
            cache: SaltCache::new(),
            store: if ctx.stand_in {
                Store::failing(At::Get, SecretsError::Unavailable("test outage".into()))
            } else {
                Store::default()
            },
            calls: RefCell::new(Vec::new()),
            log: RefCell::new(Vec::new()),
            failed: RefCell::new(Vec::new()),
            hashed: RefCell::new(Vec::new()),
            tick_answer: RefCell::new(None),
            hash_answer: RefCell::new(None),
            verify_answer: RefCell::new(None),
            ports: Cell::new(None),
        }));
        let ports: &'static KeyPorts<'static> = Box::leak(Box::new(KeyPorts {
            hooks: &site.hooks,
            constants: site,
            translator: site,
            notices: site,
            sites: site,
            network: site,
            secrets: &site.store,
            salt: site,
            hasher: site,
            tick: site,
            verifier: site,
            current: site,
            token: site,
            hmac: site,
            redirects: site,
            stops: site,
            request: site,
            clock: site,
            props: site,
            log: Box::leak(Box::new(ignore_log)),
        }));
        site.ports.set(Some(ports));
        for hook in WATCHED {
            site.watch(hook);
        }
        for name in &ctx.filters {
            site.named_filter(name);
        }
        site
    }

    fn ports(&self) -> &'static KeyPorts<'static> {
        self.ports.get().expect("wired")
    }

    fn call(&self, what: impl Into<String>) {
        self.calls.borrow_mut().push(what.into());
    }

    fn calls(&self) -> Vec<String> {
        self.calls.borrow().clone()
    }

    fn log(&self) -> Vec<serde_json::Value> {
        self.log.borrow().clone()
    }

    /// The watched hooks' names, in order.
    fn hooks_run(&self) -> Vec<String> {
        self.log
            .borrow()
            .iter()
            .filter_map(|e| e.get("hook").and_then(|h| h.as_str()).map(str::to_owned))
            .collect()
    }

    fn watch(&'static self, hook: &'static str) {
        self.hooks
            .add_filter(
                &HookName::from(hook),
                Callback::rust("watch", move |args: &[HookValue]| {
                    let rendered: Vec<serde_json::Value> = args.iter().map(json_of).collect();
                    self.log
                        .borrow_mut()
                        .push(serde_json::json!({ "hook": hook, "args": rendered }));
                    if hook == "wp_verify_nonce_failed" {
                        self.failed.borrow_mut().push(args.to_vec());
                    }
                    if hook.starts_with("check_") {
                        self.call(format!("do_action {hook}"));
                    }
                    Ok(args.first().cloned().unwrap_or(HookValue::Null))
                }),
                &HookValue::Int(-1000),
                4,
            )
            .expect("add_filter");
    }

    /// A filter answering `value`, as the recorder's named filters do.
    fn answer(&self, hook: &str, value: PhpValue) {
        let value = to_hook_value(&value);
        self.hooks
            .add_filter(
                &HookName::from(hook),
                Callback::rust("answer", move |_: &[HookValue]| Ok(value.clone())),
                &HookValue::Int(10),
                1,
            )
            .expect("add_filter");
    }

    fn named_filter(&self, name: &str) {
        let (hook, value) = match name {
            "life_0" => ("nonce_life", PhpValue::Int(0)),
            "life_abc" => ("nonce_life", s("abc")),
            "life_5x" => ("nonce_life", s("5x")),
            "life_10" => ("nonce_life", s("10")),
            "life_float" => ("nonce_life", PhpValue::Float(1.5)),
            "life_null" => ("nonce_life", PhpValue::Null),
            "life_true" => ("nonce_life", PhpValue::Bool(true)),
            "life_hour" => ("nonce_life", PhpValue::Int(3600)),
            "logged_out_7" => ("nonce_user_logged_out", PhpValue::Int(7)),
            other => panic!("no such recorder filter: {other}"),
        };
        self.answer(hook, value);
    }

    fn set_request(&self, key: &str, value: PhpValue) {
        self.request.borrow_mut().insert(key.to_owned(), value);
    }

    fn tick(&self, action: &PhpValue) -> Result<PhpValue, UserError> {
        nonce_tick(action, self.ports())
    }

    fn create(&self, action: &PhpValue) -> Result<PhpValue, UserError> {
        create_nonce(action, self.ports())
    }

    fn verify(&self, nonce: &PhpValue, action: &PhpValue) -> Result<PhpValue, UserError> {
        verify_nonce(nonce, action, &self.cache, self.ports())
    }

    fn admin_referer(
        &self,
        action: &PhpValue,
        query_arg: &PhpValue,
    ) -> Result<PhpValue, UserError> {
        check_admin_referer(action, query_arg, self.ports())
    }

    fn ajax_referer(
        &self,
        action: &PhpValue,
        query_arg: &PhpValue,
        stop: &PhpValue,
    ) -> Result<PhpValue, UserError> {
        check_ajax_referer(action, query_arg, stop, self.ports())
    }
}

/// A nonce made in its own request under `ctx`.
fn made(action: &PhpValue, ctx: &Ctx) -> PhpValue {
    Site::open(ctx).create(action).expect("wp_create_nonce()")
}

impl Constants for Site {
    fn is_true(&self, name: &str) -> Result<bool, UserError> {
        unreachable!("is_true({name})")
    }
    fn value(&self, name: &str) -> Result<Option<PhpValue>, UserError> {
        Ok(self.constants.get(name).cloned())
    }
}

impl Translator for Site {
    fn translate(&self, text: &str, _: Option<&str>) -> Result<String, UserError> {
        Ok(self
            .translations
            .borrow()
            .get(text)
            .cloned()
            .unwrap_or_else(|| text.to_owned()))
    }
}

impl Notices for Site {
    fn doing_it_wrong(
        &self,
        function: &str,
        message: &str,
        version: &str,
    ) -> Result<(), UserError> {
        self.call(format!("_doing_it_wrong {function} {version}"));
        self.log
            .borrow_mut()
            .push(serde_json::json!({ "notice": [function, message, version] }));
        Ok(())
    }
    fn deprecated_function(&self, function: &str, _: &str, _: &str) -> Result<(), UserError> {
        unreachable!("no notice here: {function}")
    }
    fn deprecated_hook(&self, hook: &str, _: &str, _: &str) -> Result<(), UserError> {
        unreachable!("no notice here: {hook}")
    }
    fn trigger_error(&self, function: &str, message: &str, level: i64) -> Result<(), UserError> {
        assert_eq!(function, "", "PHP's own notices name no function");
        let level = match level {
            2 => "E_WARNING",
            8192 => "E_DEPRECATED",
            other => panic!("unexpected level {other}"),
        };
        self.call(format!("{level} {message}"));
        self.log
            .borrow_mut()
            .push(serde_json::json!({ "php": [level, message] }));
        Ok(())
    }
}

impl Sites for Site {
    fn is_multisite(&self) -> Result<bool, UserError> {
        Ok(false)
    }
    fn current_blog_id(&self) -> Result<u64, UserError> {
        Ok(1)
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
        Ok(1)
    }
}

impl NetworkOptions for Site {
    fn get_network_option(
        &self,
        _: Option<u64>,
        _: &str,
        _: Option<HookValue>,
    ) -> Result<HookValue, OptionsError> {
        Ok(HookValue::Bool(false))
    }
    fn add_network_option(
        &self,
        _: Option<u64>,
        _: &str,
        _: HookValue,
    ) -> Result<bool, OptionsError> {
        unreachable!("no row is written")
    }
    fn update_network_option(
        &self,
        _: Option<u64>,
        _: &str,
        _: HookValue,
    ) -> Result<bool, OptionsError> {
        unreachable!("no row is written")
    }
    fn delete_network_option(&self, _: Option<u64>, _: &str) -> Result<bool, OptionsError> {
        unreachable!("no row is written")
    }
}

impl SaltSource for Site {
    fn wp_salt(&self, scheme: &HookValue) -> Result<HookValue, UserError> {
        let (value, _) = salt(&plain(scheme), &self.cache, self.ports())?;
        Ok(to_hook_value(&value))
    }
}

impl HashHmac for Site {
    fn algos(&self) -> Result<Vec<Vec<u8>>, UserError> {
        Ok(vec![b"md5".to_vec(), b"sha1".to_vec(), b"sha256".to_vec()])
    }
    fn hmac(&self, algo: &[u8], _: &PhpValue, _: &PhpValue) -> Result<PhpValue, UserError> {
        unreachable!("Rust hashes {}", String::from_utf8_lossy(algo))
    }
}

impl KeyedHasher for Site {
    fn wp_hash(
        &self,
        data: &HookValue,
        scheme: &HookValue,
        algo: &HookValue,
    ) -> Result<HookValue, UserError> {
        self.call("wp_hash");
        assert_eq!(plain(scheme), s("nonce"));
        assert_eq!(plain(algo), s("md5"), "wp_hash()'s default algorithm");
        self.hashed.borrow_mut().push(text(&plain(data)));
        if let Some(answer) = self.hash_answer.borrow().clone() {
            return Ok(answer);
        }
        hash(&plain(data), &plain(scheme), &plain(algo), self.ports()).map(|v| to_hook_value(&v))
    }
}

impl NonceTick for Site {
    fn wp_nonce_tick(&self, action: &HookValue) -> Result<HookValue, UserError> {
        self.call("wp_nonce_tick");
        if let Some(answer) = self.tick_answer.borrow().clone() {
            return Ok(answer);
        }
        nonce_tick(&plain(action), self.ports()).map(|v| to_hook_value(&v))
    }
}

impl NonceVerifier for Site {
    fn wp_verify_nonce(
        &self,
        nonce: &HookValue,
        action: &HookValue,
    ) -> Result<HookValue, UserError> {
        self.call(format!("wp_verify_nonce {}", json_of(nonce)));
        if let Some(answer) = self.verify_answer.borrow().clone() {
            return Ok(answer);
        }
        self.verify(&plain(nonce), &plain(action))
            .map(|v| to_hook_value(&v))
    }
}

impl CurrentUserGetter for Site {
    fn wp_get_current_user(&self) -> Result<HookValue, UserError> {
        self.call("wp_get_current_user");
        Ok(self.user.borrow().clone())
    }
}

impl PropertyReader for Site {
    fn prop(&self, object: &HookValue, name: &str) -> Result<PhpValue, UserError> {
        self.call(format!("prop {name}"));
        PlainProperties.prop(object, name)
    }
}

impl SessionTokenSource for Site {
    fn token(&self) -> Result<PhpValue, UserError> {
        self.call("wp_get_session_token");
        Ok(self.token.borrow().clone())
    }
}

impl Redirects for Site {
    fn admin_url(&self) -> Result<PhpValue, UserError> {
        self.call("admin_url");
        Ok(self.admin_url.borrow().clone())
    }
    fn referer(&self) -> Result<PhpValue, UserError> {
        self.call("wp_get_referer");
        Ok(self.referer.borrow().clone())
    }
}

impl Die for Site {
    fn nonce_ays(&self, action: &HookValue) -> Result<(), UserError> {
        self.call(format!("wp_nonce_ays {}", json_of(action)));
        Ok(())
    }
    fn wp_die(&self, message: &PhpValue, status: i64) -> Result<(), UserError> {
        self.call(format!("wp_die {} {status}", json_php(message)));
        Ok(())
    }
    fn die(&self, status: &PhpValue) -> Result<(), UserError> {
        self.call(format!("die {}", json_php(status)));
        Ok(())
    }
    fn doing_ajax(&self) -> Result<bool, UserError> {
        self.call("wp_doing_ajax");
        Ok(self.ajax.get())
    }
}

impl RequestValues for Site {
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
    fn request(&self, key: &str) -> Result<Option<PhpValue>, UserError> {
        self.call(format!("$_REQUEST[{key}]"));
        Ok(self.request.borrow().get(key).cloned())
    }
}

impl Microtime for Site {
    fn microtime(&self) -> Result<Vec<u8>, UserError> {
        if let Some(answer) = self.microtime.borrow().clone() {
            return Ok(answer);
        }
        Ok(format!("0.50000000 {}", self.clock.get()).into_bytes())
    }
}

/// The error as `(class, message)`, `TypeError` included.
fn threw(result: Result<PhpValue, UserError>) -> (String, String) {
    match result {
        Err(UserError::Thrown { class, message }) => (class, message),
        Err(UserError::Type(message)) => ("TypeError".into(), message),
        other => panic!("expected a throwable, got {other:?}"),
    }
}

fn float(f: f64) -> PhpValue {
    PhpValue::Float(f)
}

/// A tick, or the class and message of what it throws.
type Outcome = Result<f64, (&'static str, &'static str)>;

/// Review Focus 4: `nonce_life`'s answers through PHP 8's `/` and `ceil()`, and `$action`'s concatenation.
#[test]
fn tick_arithmetic_as_php() {
    // The default life, a day: ceil( 1767225600 / 43200 ) = 40908, a float, then 40909 a second later.
    let site = Site::open(&Ctx::default());
    assert_eq!(site.tick(&PhpValue::Int(-1)).expect("tick"), float(40908.0));
    assert_eq!(
        site.log(),
        vec![serde_json::json!({ "hook": "nonce_life", "args": [86400, -1] })],
        "nonce_life gets DAY_IN_SECONDS and the action"
    );
    let site = Site::open(&Ctx::default().at(1));
    assert_eq!(site.tick(&PhpValue::Int(-1)).expect("tick"), float(40909.0));

    // Each answer, with the tick or the throwable `$P/bin/php -r 'ceil( 1767225600 / ( $life / 2 ) )'` gives.
    let ticks: Vec<(PhpValue, Outcome, Option<&str>)> = vec![
        (
            PhpValue::Int(0),
            Err(("DivisionByZeroError", "Division by zero")),
            None,
        ),
        (
            PhpValue::Null,
            Err(("DivisionByZeroError", "Division by zero")),
            None,
        ),
        (
            PhpValue::Bool(false),
            Err(("DivisionByZeroError", "Division by zero")),
            None,
        ),
        (
            s("abc"),
            Err(("TypeError", "Unsupported operand types: string / int")),
            None,
        ),
        (
            s(""),
            Err(("TypeError", "Unsupported operand types: string / int")),
            None,
        ),
        (
            s("  "),
            Err(("TypeError", "Unsupported operand types: string / int")),
            None,
        ),
        (
            list(vec![s("x")]),
            Err(("TypeError", "Unsupported operand types: array / int")),
            None,
        ),
        (
            list(vec![]),
            Err(("TypeError", "Unsupported operand types: array / int")),
            None,
        ),
        (
            PhpValue::Object {
                class: "stdClass".into(),
                properties: vec![],
            },
            Err(("TypeError", "Unsupported operand types: stdClass / int")),
            None,
        ),
        // '5x' warns, then counts as 5: ceil( 1767225600 / 2.5 ).
        (
            s("5x"),
            Ok(706_890_240.0),
            Some("A non-numeric value encountered"),
        ),
        (
            s("5 x"),
            Ok(706_890_240.0),
            Some("A non-numeric value encountered"),
        ),
        // '0x1A' is 0 after the warning, and so a division by zero.
        (
            s("0x1A"),
            Err(("DivisionByZeroError", "Division by zero")),
            Some("A non-numeric value encountered"),
        ),
        (s(" 5"), Ok(706_890_240.0), None),
        (s("5 "), Ok(706_890_240.0), None),
        (s("10"), Ok(353_445_120.0), None),
        (s("1e3"), Ok(3_534_452.0), None),
        (s(".5"), Ok(7_068_902_400.0), None),
        (PhpValue::Float(1.5), Ok(2_356_300_800.0), None),
        (PhpValue::Float(86400.0), Ok(40908.0), None),
        (PhpValue::Bool(true), Ok(3_534_451_200.0), None),
        (PhpValue::Int(3600), Ok(981_792.0), None),
        // 7 / 2 is 3.5, not 3: int division that doesn't divide is a float.
        (PhpValue::Int(7), Ok(504_921_600.0), None),
        (PhpValue::Int(-2), Ok(-1_767_225_600.0), None),
    ];
    for (life, expected, warning) in ticks {
        let site = Site::open(&Ctx::default());
        site.answer("nonce_life", life.clone());
        let answer = site.tick(&s("compat-action"));
        match expected {
            Ok(tick) => assert_eq!(answer.expect("tick"), float(tick), "life {life:?}"),
            Err((class, message)) => assert_eq!(
                threw(answer),
                (class.to_owned(), message.to_owned()),
                "life {life:?}"
            ),
        }
        let warnings: Vec<String> = site
            .calls()
            .into_iter()
            .filter(|c| c.starts_with("E_"))
            .collect();
        assert_eq!(
            warnings,
            warning
                .map(|w| vec![format!("E_WARNING {w}")])
                .unwrap_or_default(),
            "life {life:?}"
        );
    }

    // `.` prints a float as PHP's `precision` 14 does.
    let site = Site::open(&Ctx::default());
    let concat = |value: PhpValue| {
        php_concat(&value, site.ports()).map(|b| String::from_utf8(b).expect("UTF-8"))
    };
    for (value, printed) in [
        (float(40908.0), "40908"),
        (float(352_960_000.0), "352960000"),
        (float(40907.0), "40907"),
        (float(1.0e15), "1.0E+15"),
        (float(123_456_789_012_345.0), "1.2345678901234E+14"),
        (float(0.1), "0.1"),
        (float(-0.0), "-0"),
        (PhpValue::Int(-1), "-1"),
        (s("-1"), "-1"),
        (PhpValue::Int(0), "0"),
        (PhpValue::Bool(true), "1"),
        (PhpValue::Bool(false), ""),
        (PhpValue::Null, ""),
    ] {
        assert_eq!(concat(value.clone()).expect("concat"), printed, "{value:?}");
    }
    assert!(site.calls().is_empty(), "no warning for a scalar");
    assert_eq!(concat(list(vec![s("compat")])).expect("concat"), "Array");
    assert_eq!(site.calls(), vec!["E_WARNING Array to string conversion"]);
    assert_eq!(
        threw(
            php_concat(
                &PhpValue::Object {
                    class: "stdClass".into(),
                    properties: vec![],
                },
                site.ports(),
            )
            .map(PhpValue::Str)
        ),
        (
            "Error".to_owned(),
            "Object of class stdClass could not be converted to string".to_owned()
        )
    );

    // The actions, as admin: -1 and '-1' make one nonce; 0 its own; an array is `Array`, warned after
    // nonce_life and before the salt. Each literal is the recording's (keys_fixed steps 56-59).
    let admin = Ctx::admin();
    assert_eq!(made(&PhpValue::Int(-1), &admin), s("5d0b7dce75"));
    assert_eq!(made(&s("-1"), &admin), s("5d0b7dce75"));
    assert_eq!(made(&PhpValue::Int(0), &admin), s("227bb920db"));
    let site = Site::open(&admin);
    assert_eq!(
        site.create(&list(vec![s("compat")])).expect("create"),
        s("41a3766382")
    );
    assert_eq!(
        site.log(),
        vec![
            serde_json::json!({ "hook": "nonce_life", "args": [86400, ["compat"]] }),
            serde_json::json!({ "php": ["E_WARNING", "Array to string conversion"] }),
            serde_json::json!({ "hook": "salt", "args": [NONCE_SALT_SEEN, "nonce"] }),
        ]
    );
    assert_eq!(site.hashed.borrow()[0], "40908|Array|1|");
    // '5x' as admin: the tick 706890240 is printed without `.0` (keys_fixed step 55).
    assert_eq!(
        made(&s("compat-action"), &admin.clone().filter("life_5x")),
        s("b6e432f0d6")
    );

    // A throwing life stops wp_create_nonce() before any salt.
    let site = Site::open(&admin.clone().filter("life_0"));
    assert_eq!(
        threw(site.create(&s("compat-action"))),
        (
            "DivisionByZeroError".to_owned(),
            "Division by zero".to_owned()
        )
    );
    assert_eq!(site.hooks_run(), vec!["nonce_life"]);
}

/// Review Focus 5: the empty nonces, the hash path, the case, the two ticks, the logged-out filter and the token.
#[test]
fn verify_edges() {
    let admin = Ctx::admin();
    let action = s("compat-action");

    // '0', '' and null are false before any hash, with no failure action.
    for nonce in [s("0"), s(""), PhpValue::Null, PhpValue::Bool(false)] {
        let site = Site::open(&admin);
        assert_eq!(
            site.verify(&nonce, &action).expect("verify"),
            PhpValue::Bool(false)
        );
        assert!(site.log().is_empty(), "{nonce:?}: {:?}", site.log());
        assert_eq!(site.calls(), vec!["wp_get_current_user", "prop ID"]);
    }
    // Logged out, the filter still runs first.
    let site = Site::open(&Ctx::default());
    assert_eq!(
        site.verify(&PhpValue::Null, &action).expect("verify"),
        PhpValue::Bool(false)
    );
    assert_eq!(site.hooks_run(), vec!["nonce_user_logged_out"]);

    // 1 is '1': both hashes, then the failure action with the string.
    let site = Site::open(&admin);
    assert_eq!(
        site.verify(&PhpValue::Int(1), &action).expect("verify"),
        PhpValue::Bool(false)
    );
    assert_eq!(
        site.hooks_run(),
        vec!["nonce_life", "salt", "salt", "wp_verify_nonce_failed"]
    );
    assert_eq!(site.log()[3]["args"][0], "1");

    // An array nonce is 'Array', with the warning.
    let site = Site::open(&admin);
    assert_eq!(
        site.verify(&list(vec![s("x")]), &action).expect("verify"),
        PhpValue::Bool(false)
    );
    assert_eq!(site.calls()[0], "E_WARNING Array to string conversion");
    assert_eq!(site.log().last().expect("failed")["args"][0], "Array");

    // The nonce as made, then uppercased.
    let nonce = made(&action, &admin);
    assert_eq!(nonce, s("622f2557ad"));
    assert_eq!(
        Site::open(&admin).verify(&nonce, &action).expect("verify"),
        PhpValue::Int(1)
    );
    let site = Site::open(&admin);
    assert_eq!(
        site.verify(&s("622F2557AD"), &action).expect("verify"),
        PhpValue::Bool(false)
    );
    assert_eq!(
        site.hooks_run().last().map(String::as_str),
        Some("wp_verify_nonce_failed")
    );

    // Made at the clock (a tick boundary): 2 from the next second, to 12 hours later exactly; false at 24 hours.
    for (at, answer) in [
        (0, PhpValue::Int(1)),
        (1, PhpValue::Int(2)),
        (43_199, PhpValue::Int(2)),
        (43_200, PhpValue::Int(2)),
        (86_399, PhpValue::Bool(false)),
        (86_400, PhpValue::Bool(false)),
    ] {
        let site = Site::open(&admin.clone().at(at));
        assert_eq!(
            site.verify(&nonce, &action).expect("verify"),
            answer,
            "+{at}"
        );
        let salts = site.hooks_run().iter().filter(|h| *h == "salt").count();
        assert_eq!(
            salts,
            if answer == PhpValue::Int(1) { 1 } else { 2 },
            "+{at}"
        );
    }
    // Made a second later, inside the tick: 1, 1, 2, 2, false.
    let later = made(&action, &admin.clone().at(1));
    assert_eq!(later, s("5f7dbcf97f"));
    for (at, answer) in [
        (1, PhpValue::Int(1)),
        (43_200, PhpValue::Int(1)),
        (43_201, PhpValue::Int(2)),
        (86_400, PhpValue::Int(2)),
        (86_401, PhpValue::Bool(false)),
    ] {
        let site = Site::open(&admin.clone().at(at));
        assert_eq!(
            site.verify(&later, &action).expect("verify"),
            answer,
            "+{at}"
        );
    }

    // Another action or user fails.
    assert_eq!(
        Site::open(&admin)
            .verify(&nonce, &s("compat-other"))
            .expect("verify"),
        PhpValue::Bool(false)
    );
    let sub = Ctx {
        user: 2,
        ..Ctx::default()
    };
    assert_eq!(made(&action, &sub), s("77438bf08a"));
    assert_eq!(
        Site::open(&sub).verify(&nonce, &action).expect("verify"),
        PhpValue::Bool(false)
    );

    // Logged out with nonce_user_logged_out answering 7: it verifies only under the same filter.
    let seven = Ctx::default().filter("logged_out_7");
    let logged_out = made(&action, &seven);
    assert_eq!(logged_out, s("60b99b7da9"));
    assert_eq!(
        Site::open(&seven)
            .verify(&logged_out, &action)
            .expect("verify"),
        PhpValue::Int(1)
    );
    assert_eq!(
        Site::open(&Ctx::default())
            .verify(&logged_out, &action)
            .expect("verify"),
        PhpValue::Bool(false)
    );
    let plain_logged_out = made(&action, &Ctx::default());
    assert_eq!(plain_logged_out, s("e1391552fe"));
    assert_eq!(
        Site::open(&seven)
            .verify(&plain_logged_out, &action)
            .expect("verify"),
        PhpValue::Bool(false)
    );
    // A logged-in user never runs the filter.
    let site = Site::open(&admin.clone().filter("logged_out_7"));
    assert_eq!(site.create(&action).expect("create"), nonce);
    assert!(
        !site
            .hooks_run()
            .contains(&"nonce_user_logged_out".to_owned())
    );

    // A session token changes the nonce, which then verifies only with it.
    let tokened = made(&action, &admin.clone().cookie());
    assert_eq!(tokened, s("e6c77ae060"));
    assert_eq!(
        Site::open(&admin.clone().cookie())
            .verify(&tokened, &action)
            .expect("verify"),
        PhpValue::Int(1)
    );
    assert_eq!(
        Site::open(&admin)
            .verify(&tokened, &action)
            .expect("verify"),
        PhpValue::Bool(false)
    );
    assert_eq!(
        Site::open(&admin.clone().cookie())
            .verify(&nonce, &action)
            .expect("verify"),
        PhpValue::Bool(false)
    );
}

/// `{"array": [[k, v], …]}` as JSON: a list when the keys are 0, 1, 2…, else an object.
fn unwrap_recorded(value: &serde_json::Value) -> serde_json::Value {
    use serde_json::Value as J;
    match value {
        J::Object(map) if map.len() == 1 && map.get("array").is_some_and(J::is_array) => {
            let pairs = map["array"].as_array().expect("pairs");
            let listed = pairs
                .iter()
                .enumerate()
                .all(|(i, p)| p[0].as_i64() == Some(i as i64));
            if listed {
                J::Array(pairs.iter().map(|p| unwrap_recorded(&p[1])).collect())
            } else {
                J::Object(
                    pairs
                        .iter()
                        .map(|p| {
                            let key = match &p[0] {
                                J::String(s) => s.clone(),
                                other => other.to_string(),
                            };
                            (key, unwrap_recorded(&p[1]))
                        })
                        .collect(),
                )
            }
        }
        J::Object(map) => J::Object(
            map.iter()
                .map(|(k, v)| (k.clone(), unwrap_recorded(v)))
                .collect(),
        ),
        J::Array(items) => J::Array(items.iter().map(unwrap_recorded).collect()),
        J::String(text) => J::String(text.replace(NONCE_SALT, NONCE_SALT_SEEN)),
        other => other.clone(),
    }
}

/// A recorded argument as a PHP value.
fn php_of(value: &serde_json::Value) -> PhpValue {
    use serde_json::Value as J;
    match value {
        J::Null => PhpValue::Null,
        J::Bool(b) => PhpValue::Bool(*b),
        J::Number(n) => n
            .as_i64()
            .map(PhpValue::Int)
            .unwrap_or_else(|| PhpValue::Float(n.as_f64().expect("a number"))),
        J::String(t) => s(t),
        J::Array(items) => list(items.iter().map(php_of).collect()),
        J::Object(_) => panic!("a spec, not an argument: {value}"),
    }
}

/// A step's context: `current`, `cookie`, `clock` (or a make spec's `at`) and `filters`.
fn ctx_of(context: Option<&serde_json::Value>, clock_key: &str) -> Ctx {
    let Some(context) = context else {
        return Ctx::default();
    };
    let user = match context.get("current") {
        Some(serde_json::Value::String(name)) if name == "admin" => 1,
        Some(serde_json::Value::String(name)) if name == "sub" => 2,
        None | Some(serde_json::Value::Number(_)) => 0,
        Some(other) => panic!("no such user: {other}"),
    };
    Ctx {
        user,
        stand_in: false,
        cookie: context
            .get("cookie")
            .and_then(|c| c.as_bool())
            .unwrap_or(false),
        at: context.get(clock_key).and_then(|c| c.as_i64()).unwrap_or(0),
        filters: context
            .get("filters")
            .and_then(|f| f.as_array())
            .map(|f| {
                f.iter()
                    .map(|n| n.as_str().expect("a name").to_owned())
                    .collect()
            })
            .unwrap_or_default(),
    }
}

/// A verify step's nonce: a literal, or a `make` spec made in its own request (and uppercased, or its last digit
/// made an `A`, when it says `upper`).
fn nonce_of_spec(spec: &serde_json::Value) -> PhpValue {
    let Some(action) = spec.get("make") else {
        return php_of(spec);
    };
    let nonce = text(&made(&php_of(action), &ctx_of(Some(spec), "at")));
    if spec.get("upper").and_then(|u| u.as_bool()) == Some(true) {
        let upper = nonce.to_uppercase();
        if upper != nonce {
            return s(&upper);
        }
        let mut bytes = nonce.into_bytes();
        *bytes.last_mut().expect("a nonce") = b'A';
        return PhpValue::Str(bytes);
    }
    s(&nonce)
}

/// The recorder's `result`.
fn json_result(result: Result<PhpValue, UserError>) -> serde_json::Value {
    match result {
        Ok(value) => json_php(&value),
        Err(e) => {
            let (class, message) = threw(Err(e));
            serde_json::json!({ "threw": class, "message": message })
        }
    }
}

/// With `keys_fixed`' constants and the frozen clock, every recorded `wp_nonce_tick`, `wp_create_nonce` and
/// `wp_verify_nonce` step answers as 7.2-RC2 did, with the same watched hooks and warnings in the same order.
#[test]
fn nonce_matches_recording() {
    let root = concat!(env!("CARGO_MANIFEST_DIR"), "/../../compat/users-keys");
    let read = |name: &str| -> serde_json::Value {
        serde_json::from_str(&std::fs::read_to_string(format!("{root}/{name}")).expect(name))
            .expect("JSON")
    };
    let scenarios = read("scenarios.json");
    let mut checked = HashMap::<&str, usize>::new();
    for (file, name) in [
        ("wordpress-7.2-RC2.json", "keys_fixed"),
        ("wordpress-7.2-RC2-multisite.json", "keys_fixed_multisite"),
    ] {
        let scenario = scenarios["scenarios"]
            .as_array()
            .expect("scenarios")
            .iter()
            .find(|s| s["name"] == name)
            .expect(name);
        assert_eq!(scenario["clock"].as_i64(), Some(CLOCK));
        let constants = &scenario["steps"][0]["args"][0];
        for (constant, value) in keys_fixed() {
            assert_eq!(
                constants[&constant].as_str(),
                Some(text(&value).as_str()),
                "{constant}"
            );
        }
        let recording = read(file);
        let results = recording["results"][name].as_array().expect(name);
        assert_eq!(
            results.len(),
            scenario["steps"].as_array().expect("steps").len()
        );
        for (i, (step, result)) in scenario["steps"]
            .as_array()
            .expect("steps")
            .iter()
            .zip(results)
            .enumerate()
        {
            let args = step["args"].as_array().expect("args");
            let Some(function) = args[0].as_str() else {
                continue;
            };
            if !matches!(
                function,
                "wp_nonce_tick" | "wp_create_nonce" | "wp_verify_nonce"
            ) {
                continue;
            }
            let call = args[1].as_array().expect("call args");
            let ctx = ctx_of(args.get(2), "clock");
            let site = Site::open(&ctx);
            let default_action = || PhpValue::Int(-1);
            let answer = match function {
                "wp_nonce_tick" => {
                    site.tick(&call.first().map(php_of).unwrap_or_else(default_action))
                }
                "wp_create_nonce" => {
                    site.create(&call.first().map(php_of).unwrap_or_else(default_action))
                }
                "wp_verify_nonce" => {
                    let nonce = nonce_of_spec(&call[0]);
                    site.verify(
                        &nonce,
                        &call.get(1).map(php_of).unwrap_or_else(default_action),
                    )
                }
                _ => unreachable!(),
            };
            let recorded = unwrap_recorded(&result["returned"]);
            assert_eq!(json_result(answer), recorded["result"], "{file} step {i}");
            assert_eq!(
                serde_json::Value::Array(site.log()),
                recorded["log"],
                "{file} step {i}: the watched hooks"
            );
            *checked.entry(function).or_default() += 1;
        }
    }
    // Both files: 11 ticks, 13 creates and 34 verifies each.
    assert_eq!(checked.get("wp_nonce_tick"), Some(&22));
    assert_eq!(checked.get("wp_create_nonce"), Some(&26));
    assert_eq!(checked.get("wp_verify_nonce"), Some(&68));
}

/// The four ports a create reaches, each once and in RC2's order, and what each answer becomes.
#[test]
fn nonce_uses_ports() {
    let site = Site::open(&Ctx::admin());
    *site.token.borrow_mut() = s("tok");
    *site.tick_answer.borrow_mut() = Some(HookValue::Int(41));
    *site.hash_answer.borrow_mut() = Some(HookValue::Str("0123456789abcdefghij".into()));
    assert_eq!(
        site.create(&s("a")).expect("create"),
        s("89abcdefgh"),
        "substr( $hash, -12, 10 )"
    );
    assert_eq!(
        site.calls(),
        vec![
            "wp_get_current_user",
            "prop ID",
            "wp_get_session_token",
            "wp_nonce_tick",
            "wp_hash"
        ]
    );
    assert_eq!(*site.hashed.borrow(), vec!["41|a|1|tok"]);
    assert!(
        site.log().is_empty(),
        "the tick port, not the Rust tick, answered"
    );

    // Logged out, the filter's answer is concatenated as it is.
    let site = Site::open(&Ctx::default());
    site.answer("nonce_user_logged_out", s("guest"));
    *site.tick_answer.borrow_mut() = Some(HookValue::Float(5.0));
    site.create(&s("a")).expect("create");
    assert_eq!(*site.hashed.borrow(), vec!["5|a|guest|"]);
    assert_eq!(site.hooks_run(), vec!["nonce_user_logged_out", "salt"]);

    // Verify: the same order, the tick port's answer minus one for the second hash, and a short hash as it is.
    let site = Site::open(&Ctx::admin());
    *site.tick_answer.borrow_mut() = Some(HookValue::Str("10".into()));
    *site.hash_answer.borrow_mut() = Some(HookValue::Str("abc".into()));
    assert_eq!(
        site.verify(&s("zzz"), &s("a")).expect("verify"),
        PhpValue::Bool(false)
    );
    assert_eq!(
        site.calls(),
        vec![
            "wp_get_current_user",
            "prop ID",
            "wp_get_session_token",
            "wp_nonce_tick",
            "wp_hash",
            "wp_hash"
        ]
    );
    assert_eq!(*site.hashed.borrow(), vec!["10|a|1|", "9|a|1|"]);
    let site = Site::open(&Ctx::admin());
    *site.hash_answer.borrow_mut() = Some(HookValue::Str("abc".into()));
    assert_eq!(
        site.verify(&s("abc"), &s("a")).expect("verify"),
        PhpValue::Int(1)
    );
    // A float tick's predecessor prints without `.0`; a non-numeric one is PHP's TypeError.
    let site = Site::open(&Ctx::admin());
    *site.tick_answer.borrow_mut() = Some(HookValue::Float(40908.0));
    site.verify(&s("zzz"), &s("a")).expect("verify");
    assert_eq!(site.hashed.borrow()[1], "40907|a|1|");
    let site = Site::open(&Ctx::admin());
    *site.tick_answer.borrow_mut() = Some(HookValue::Str("soon".into()));
    assert_eq!(
        threw(site.verify(&s("zzz"), &s("a"))),
        (
            "TypeError".to_owned(),
            "Unsupported operand types: string - int".to_owned()
        )
    );
}

/// `wp_verify_nonce_failed` gets the nonce as a string, the action as passed, the very `WP_User` the getter
/// answered, and the token.
#[test]
fn failure_action_args() {
    let site = Site::open(&Ctx::admin().cookie());
    let action = list(vec![s("compat")]);
    assert_eq!(
        site.verify(&PhpValue::Int(42), &action).expect("verify"),
        PhpValue::Bool(false)
    );
    assert_eq!(
        site.log().last().expect("failed"),
        &serde_json::json!({
            "hook": "wp_verify_nonce_failed",
            "args": ["42", ["compat"], { "class": "WP_User", "ID": 1 }, "{token}"],
        })
    );
    let failed = site.failed.borrow();
    let (HookValue::Opaque(passed), HookValue::Opaque(answered)) =
        (&failed[0][2], &*site.user.borrow())
    else {
        panic!("a WP_User object");
    };
    assert!(
        Rc::ptr_eq(passed, answered),
        "the getter's own object, not a copy"
    );
    // The array action warned once per hash.
    let warnings = site
        .calls()
        .iter()
        .filter(|c| c.starts_with("E_WARNING"))
        .count();
    assert_eq!(warnings, 2);
}

/// When this request's `nonce` key is a stand-in, nothing verifies, and the trace is exactly a plain failure's:
/// the same `salt` calls in the same order, then `wp_verify_nonce_failed`. No extra `salt` call finds the flag.
#[test]
fn refused_when_stand_in() {
    let action = s("compat-action");
    // The spec: RC2's trace of a plain failure.
    let plain = Site::open(&Ctx::admin());
    assert_eq!(
        plain.verify(&s("bad"), &action).expect("verify"),
        PhpValue::Bool(false)
    );
    let failure = plain.hooks_run();
    assert_eq!(
        failure,
        vec!["nonce_life", "salt", "salt", "wp_verify_nonce_failed"]
    );

    // A nonce made and verified in one request whose `nonce` key is a stand-in: the hash matches (the same
    // stand-in both times), and it is refused.
    for at in [0, 43_200] {
        let site = Site::open(&Ctx::admin().stand_in());
        let nonce = site.create(&action).expect("create");
        let (_, stood_in) = salt(&s("nonce"), &site.cache, site.ports()).expect("salt");
        assert!(stood_in, "the nonce key is a stand-in");
        site.log.borrow_mut().clear();
        site.clock.set(CLOCK + at);
        assert_eq!(
            site.verify(&nonce, &action).expect("verify"),
            PhpValue::Bool(false),
            "+{at}"
        );
        assert_eq!(site.hooks_run(), failure, "+{at}");
        assert_eq!(site.failed.borrow().len(), 1, "+{at}");
    }

    // The control: the same round trip in one request with real keys answers RC2's 1 and 2, with RC2's trace.
    for (at, answer, trace) in [
        (0, PhpValue::Int(1), vec!["nonce_life", "salt"]),
        (43_200, PhpValue::Int(2), vec!["nonce_life", "salt", "salt"]),
    ] {
        let site = Site::open(&Ctx::admin());
        let nonce = site.create(&action).expect("create");
        site.log.borrow_mut().clear();
        site.clock.set(CLOCK + at);
        assert_eq!(
            site.verify(&nonce, &action).expect("verify"),
            answer,
            "+{at}"
        );
        assert_eq!(site.hooks_run(), trace, "+{at}");
    }

    // An empty nonce is still false before anything else.
    let site = Site::open(&Ctx::admin().stand_in());
    assert_eq!(
        site.verify(&s("0"), &action).expect("verify"),
        PhpValue::Bool(false)
    );
    assert!(site.log().is_empty());
}

/// `PlainProperties` reads a plain object's property and fails closed on a live object, which it can't read: a
/// misbinding never turns a logged-in user into uid 0.
#[test]
fn plain_properties_fail_closed() {
    assert_eq!(
        PlainProperties.prop(&wp_user(5), "ID").expect("ID"),
        PhpValue::Int(5)
    );
    assert_eq!(
        PlainProperties
            .prop(&wp_user(5), "user_login")
            .expect("missing"),
        PhpValue::Null
    );
    assert_eq!(
        PlainProperties
            .prop(&HookValue::Int(3), "ID")
            .expect("not an object"),
        PhpValue::Null
    );
    let live = HookValue::Opaque(Rc::new("payload-7f3a"));
    match PlainProperties.prop(&live, "ID") {
        Err(UserError::Hook(message)) => assert!(!message.contains("payload-7f3a")),
        other => panic!("expected a hook error, got {other:?}"),
    }
    // Through a create: an error, and never a logged-out nonce.
    let site = Site::open(&Ctx::admin());
    *site.user.borrow_mut() = live;
    assert!(matches!(
        site.create(&s("compat-action")),
        Err(UserError::Hook(_))
    ));
    assert!(site.hooks_run().is_empty());
}

/// A `microtime()` with no seconds is an error, never the tick of time 0.
#[test]
fn clock_must_parse() {
    for answer in ["garbage", "0.5", "0.5 soon", ""] {
        let site = Site::open(&Ctx::admin());
        *site.microtime.borrow_mut() = Some(answer.as_bytes().to_vec());
        assert!(
            matches!(site.tick(&s("a")), Err(UserError::Hook(_))),
            "{answer:?}"
        );
        assert!(site.create(&s("a")).is_err(), "{answer:?}");
    }
    let site = Site::open(&Ctx::admin());
    *site.microtime.borrow_mut() = Some(b"0.25000000 86400".to_vec());
    assert_eq!(site.tick(&s("a")).expect("tick"), float(2.0));
}

fn calls_from(site: &Site, first: &str) -> Vec<String> {
    let calls = site.calls();
    let at = calls.iter().position(|c| c == first).expect(first);
    calls[at..].to_vec()
}

/// `check_admin_referer()`'s branches (pluggable.php L1380-L1406).
#[test]
fn admin_referer_paths() {
    let action = s("compat-action");
    let wpnonce = s("_wpnonce");
    let nonce = made(&action, &Ctx::admin());
    let hook = |action: serde_json::Value, result: serde_json::Value| serde_json::json!({ "hook": "check_admin_referer", "args": [action, result] });

    // Valid: 1, the hook after the verify, no stop.
    let site = Site::open(&Ctx::admin());
    site.set_request("_wpnonce", nonce.clone());
    assert_eq!(
        site.admin_referer(&action, &wpnonce).expect("check"),
        PhpValue::Int(1)
    );
    assert_eq!(
        site.calls(),
        vec![
            "admin_url",
            "wp_get_referer",
            "$_REQUEST[_wpnonce]",
            "wp_verify_nonce \"622f2557ad\"",
            "wp_get_current_user",
            "prop ID",
            "wp_get_session_token",
            "wp_nonce_tick",
            "wp_hash",
            "do_action check_admin_referer"
        ]
    );
    assert_eq!(
        site.log().last(),
        Some(&hook("compat-action".into(), 1.into()))
    );

    // Twelve hours on: 2.
    let site = Site::open(&Ctx::admin().at(43_200));
    site.set_request("_wpnonce", nonce.clone());
    assert_eq!(
        site.admin_referer(&action, &wpnonce).expect("check"),
        PhpValue::Int(2)
    );

    // Invalid: the hook with false, then wp_nonce_ays( $action ) and die().
    let site = Site::open(&Ctx::admin());
    site.set_request("_wpnonce", s("bad"));
    assert_eq!(
        site.admin_referer(&action, &wpnonce).expect("check"),
        PhpValue::Bool(false)
    );
    assert_eq!(
        site.log().last(),
        Some(&hook("compat-action".into(), false.into()))
    );
    assert_eq!(
        calls_from(site, "do_action check_admin_referer"),
        [
            "do_action check_admin_referer",
            "wp_nonce_ays \"compat-action\"",
            "die 0"
        ]
    );

    // No nonce: no verify, false to the hook, the stop.
    let site = Site::open(&Ctx::admin());
    assert_eq!(
        site.admin_referer(&action, &wpnonce).expect("check"),
        PhpValue::Bool(false)
    );
    assert_eq!(
        site.calls(),
        vec![
            "admin_url",
            "wp_get_referer",
            "$_REQUEST[_wpnonce]",
            "do_action check_admin_referer",
            "wp_nonce_ays \"compat-action\"",
            "die 0"
        ]
    );
    assert_eq!(site.log(), vec![hook("compat-action".into(), false.into())]);
    // A null request value isn't set.
    let site = Site::open(&Ctx::admin());
    site.set_request("_wpnonce", PhpValue::Null);
    site.admin_referer(&action, &wpnonce).expect("check");
    assert!(
        !site
            .calls()
            .iter()
            .any(|c| c.starts_with("wp_verify_nonce"))
    );

    // -1: the notice (3.2.0, translated), then no stop when the lowercased referer starts with the lowercased
    // admin_url().
    let minus_one = PhpValue::Int(-1);
    for (admin_url, referer, stops) in [
        (
            ADMIN_URL,
            s("http://example.org/wp-admin/edit.php?updated=1"),
            false,
        ),
        (ADMIN_URL, s("http://example.org/WP-Admin/edit.php"), false),
        (
            "HTTP://Example.ORG/wp-admin/",
            s("http://example.org/wp-admin/"),
            false,
        ),
        (
            ADMIN_URL,
            s("https://elsewhere.example.com/wp-admin/edit.php"),
            true,
        ),
        (ADMIN_URL, s("http://example.org/"), true),
        (ADMIN_URL, PhpValue::Bool(false), true),
        // str_starts_with( $referer, '' ) is true.
        ("", PhpValue::Bool(false), false),
    ] {
        let site: &'static Site = Site::open(&Ctx::admin());
        *site.admin_url.borrow_mut() = s(admin_url);
        *site.referer.borrow_mut() = referer.clone();
        assert_eq!(
            site.admin_referer(&minus_one, &wpnonce).expect("check"),
            PhpValue::Bool(false),
            "{referer:?}"
        );
        assert_eq!(site.calls()[0], "_doing_it_wrong check_admin_referer 3.2.0");
        assert_eq!(
            site.log(),
            vec![
                serde_json::json!({ "notice": ["check_admin_referer", SPECIFY, "3.2.0"] }),
                hook((-1).into(), false.into()),
            ]
        );
        let stopped = site.calls().iter().any(|c| c == "wp_nonce_ays -1");
        assert_eq!(stopped, stops, "{admin_url} {referer:?}");
    }
    // The notice's message is translated.
    let site = Site::open(&Ctx::admin());
    site.translations
        .borrow_mut()
        .insert(SPECIFY.into(), "Nommez une action.".into());
    *site.referer.borrow_mut() = s(ADMIN_URL);
    site.admin_referer(&minus_one, &wpnonce).expect("check");
    assert_eq!(
        site.log()[0],
        serde_json::json!({ "notice": ["check_admin_referer", "Nommez une action.", "3.2.0"] })
    );

    // '-1' is not -1: no notice, and the admin referer doesn't save it.
    let site = Site::open(&Ctx::admin());
    *site.referer.borrow_mut() = s("http://example.org/wp-admin/edit.php?updated=1");
    assert_eq!(
        site.admin_referer(&s("-1"), &wpnonce).expect("check"),
        PhpValue::Bool(false)
    );
    assert!(
        !site
            .calls()
            .iter()
            .any(|c| c.starts_with("_doing_it_wrong"))
    );
    assert_eq!(site.calls().last().map(String::as_str), Some("die 0"));

    // -1 with a valid -1 nonce: the notice, then 1.
    let site = Site::open(&Ctx::admin());
    site.set_request("_wpnonce", made(&minus_one, &Ctx::admin()));
    assert_eq!(
        site.admin_referer(&minus_one, &wpnonce).expect("check"),
        PhpValue::Int(1)
    );
    assert_eq!(site.calls()[0], "_doing_it_wrong check_admin_referer 3.2.0");

    // A custom query_arg: read when present; when absent, _wpnonce isn't consulted.
    let compat_nonce = s("compat_nonce");
    let site = Site::open(&Ctx::admin());
    site.set_request("compat_nonce", nonce.clone());
    assert_eq!(
        site.admin_referer(&action, &compat_nonce).expect("check"),
        PhpValue::Int(1)
    );
    let site = Site::open(&Ctx::admin());
    site.set_request("_wpnonce", nonce.clone());
    assert_eq!(
        site.admin_referer(&action, &compat_nonce).expect("check"),
        PhpValue::Bool(false)
    );
    assert_eq!(site.calls().last().map(String::as_str), Some("die 0"));

    // A rebound wp_verify_nonce() answering 0 is falsy: the stop.
    let site = Site::open(&Ctx::admin());
    site.set_request("_wpnonce", nonce.clone());
    *site.verify_answer.borrow_mut() = Some(HookValue::Int(0));
    assert_eq!(
        site.admin_referer(&action, &wpnonce).expect("check"),
        PhpValue::Int(0)
    );
    assert_eq!(site.calls().last().map(String::as_str), Some("die 0"));

    // An array query_arg is PHP's TypeError, before the verify.
    let site = Site::open(&Ctx::admin());
    assert_eq!(
        threw(site.admin_referer(&action, &list(vec![s("x")]))),
        (
            "TypeError".to_owned(),
            "Cannot access offset of type array in isset or empty".to_owned()
        )
    );
    assert!(site.log().is_empty());
    // An int query_arg is the key '7'.
    let site = Site::open(&Ctx::admin());
    site.set_request("7", nonce.clone());
    assert_eq!(
        site.admin_referer(&action, &PhpValue::Int(7))
            .expect("check"),
        PhpValue::Int(1)
    );
}

/// `check_ajax_referer()`'s branches (pluggable.php L1427-L1464).
#[test]
fn ajax_referer_paths() {
    let action = s("compat-action");
    let nonce = made(&action, &Ctx::admin());
    let no = PhpValue::Bool(false);
    let yes = PhpValue::Bool(true);
    let hook = |result: serde_json::Value| serde_json::json!({ "hook": "check_ajax_referer", "args": ["compat-action", result] });
    let stops = |site: &Site| -> Vec<String> {
        site.calls()
            .into_iter()
            .filter(|c| c.starts_with("wp_die") || c.starts_with("die") || c == "wp_doing_ajax")
            .collect()
    };

    // A query_arg that is set wins over _ajax_nonce and _wpnonce.
    let site = Site::open(&Ctx::admin());
    site.set_request("compat_nonce", nonce.clone());
    site.set_request("_ajax_nonce", s("bad"));
    site.set_request("_wpnonce", s("bad"));
    assert_eq!(
        site.ajax_referer(&action, &s("compat_nonce"), &yes)
            .expect("check"),
        PhpValue::Int(1)
    );
    assert_eq!(
        site.calls()[..2],
        ["$_REQUEST[compat_nonce]", "wp_verify_nonce \"622f2557ad\""]
    );
    assert_eq!(site.log().last(), Some(&hook(1.into())));
    assert!(stops(site).is_empty());

    // Given but absent: _ajax_nonce, then _wpnonce.
    let site = Site::open(&Ctx::admin());
    site.set_request("_ajax_nonce", nonce.clone());
    site.set_request("_wpnonce", s("bad"));
    assert_eq!(
        site.ajax_referer(&action, &s("compat_nonce"), &yes)
            .expect("check"),
        PhpValue::Int(1)
    );
    assert_eq!(
        site.calls()[..3],
        [
            "$_REQUEST[compat_nonce]",
            "$_REQUEST[_ajax_nonce]",
            "wp_verify_nonce \"622f2557ad\""
        ]
    );
    let site = Site::open(&Ctx::admin());
    site.set_request("_wpnonce", nonce.clone());
    assert_eq!(
        site.ajax_referer(&action, &no, &yes).expect("check"),
        PhpValue::Int(1)
    );
    assert_eq!(
        site.calls()[..3],
        [
            "$_REQUEST[_ajax_nonce]",
            "$_REQUEST[_wpnonce]",
            "wp_verify_nonce \"622f2557ad\""
        ]
    );
    // A falsy query_arg ('' or '0') isn't read.
    for falsy in [s(""), s("0"), PhpValue::Null, list(vec![])] {
        let site = Site::open(&Ctx::admin());
        site.set_request("_ajax_nonce", nonce.clone());
        assert_eq!(
            site.ajax_referer(&action, &falsy, &yes).expect("check"),
            PhpValue::Int(1)
        );
        assert_eq!(site.calls()[0], "$_REQUEST[_ajax_nonce]", "{falsy:?}");
    }

    // _ajax_nonce comes before _wpnonce even when it is the bad one; with $stop false, false and no stop.
    let site = Site::open(&Ctx::admin());
    site.set_request("_ajax_nonce", s("bad"));
    site.set_request("_wpnonce", nonce.clone());
    assert_eq!(
        site.ajax_referer(&action, &no, &no).expect("check"),
        PhpValue::Bool(false)
    );
    assert_eq!(site.log().last(), Some(&hook(false.into())));
    assert!(stops(site).is_empty());

    // No nonce at all: wp_verify_nonce( '' ), which runs nothing, then the hook.
    let site = Site::open(&Ctx::admin());
    assert_eq!(
        site.ajax_referer(&action, &no, &no).expect("check"),
        PhpValue::Bool(false)
    );
    assert!(site.calls().contains(&"wp_verify_nonce \"\"".to_owned()));
    assert_eq!(site.log(), vec![hook(false.into())]);

    // -1: the notice with 4.7.0.
    let site = Site::open(&Ctx::admin());
    site.set_request("_wpnonce", made(&PhpValue::Int(-1), &Ctx::admin()));
    assert_eq!(
        site.ajax_referer(&PhpValue::Int(-1), &no, &no)
            .expect("check"),
        PhpValue::Int(1)
    );
    assert_eq!(
        site.log()[0],
        serde_json::json!({ "notice": ["check_ajax_referer", SPECIFY, "4.7.0"] })
    );
    // '-1' gets none.
    let site = Site::open(&Ctx::admin());
    site.ajax_referer(&s("-1"), &no, &no).expect("check");
    assert!(
        !site
            .calls()
            .iter()
            .any(|c| c.starts_with("_doing_it_wrong"))
    );

    // A failure with $stop: wp_die( -1, 403 ) in Ajax, else die( '-1' ), after the hook.
    let site = Site::open(&Ctx::admin());
    site.ajax.set(true);
    site.set_request("_wpnonce", s("bad"));
    assert_eq!(
        site.ajax_referer(&action, &no, &yes).expect("check"),
        PhpValue::Bool(false)
    );
    assert_eq!(stops(site), vec!["wp_doing_ajax", "wp_die -1 403"]);
    let site = Site::open(&Ctx::admin());
    site.set_request("_wpnonce", s("bad"));
    assert_eq!(
        site.ajax_referer(&action, &no, &yes).expect("check"),
        PhpValue::Bool(false)
    );
    assert_eq!(
        calls_from(site, "do_action check_ajax_referer"),
        [
            "do_action check_ajax_referer",
            "wp_doing_ajax",
            "die \"-1\""
        ]
    );

    // $stop is PHP-truthy: '0' doesn't stop, 'yes' does.
    let site = Site::open(&Ctx::admin());
    assert_eq!(
        site.ajax_referer(&action, &no, &s("0")).expect("check"),
        PhpValue::Bool(false)
    );
    assert!(stops(site).is_empty());
    let site = Site::open(&Ctx::admin());
    site.ajax_referer(&action, &no, &s("yes")).expect("check");
    assert_eq!(stops(site), vec!["wp_doing_ajax", "die \"-1\""]);

    // 2 doesn't stop, and neither does a rebound verifier's 0: only `false ===` stops.
    let site = Site::open(&Ctx::admin().at(43_200));
    site.ajax.set(true);
    site.set_request("_wpnonce", nonce.clone());
    assert_eq!(
        site.ajax_referer(&action, &no, &yes).expect("check"),
        PhpValue::Int(2)
    );
    assert_eq!(site.log().last(), Some(&hook(2.into())));
    assert!(stops(site).is_empty());
    let site = Site::open(&Ctx::admin());
    *site.verify_answer.borrow_mut() = Some(HookValue::Int(0));
    assert_eq!(
        site.ajax_referer(&action, &no, &yes).expect("check"),
        PhpValue::Int(0)
    );
    assert!(stops(site).is_empty());

    // A truthy array query_arg is PHP's TypeError.
    let site = Site::open(&Ctx::admin());
    assert_eq!(
        threw(site.ajax_referer(&action, &list(vec![s("x")]), &yes)),
        (
            "TypeError".to_owned(),
            "Cannot access offset of type array in isset or empty".to_owned()
        )
    );
}

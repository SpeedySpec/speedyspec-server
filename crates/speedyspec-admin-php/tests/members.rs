//! Connected installations at the hub's PHP edge: the members ports bound only in the admin API app, the connection
//! secrets kept by the Secrets API under the network scope, and a deleted hub user's grants and links removed.
//!
//! The repositories run over a `NativeWpdb` on in-memory SQLite. PHP boots once per process, so this file has its own
//! `main()` (`harness = false`): it runs the admin API worker's cases, then itself again as a public worker
//! (`SPEEDYSPEC_MEMBERS_TEST_ROLE=public`), where only the user-deletion cleanup runs.

use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap};
use std::path::Path;
use std::process::ExitCode;
use std::rc::Rc;

use speedyspec_admin_contracts::{AdminCall, RouteHandler, unavailable_reply};
use speedyspec_admin_members_contracts::{
    Access, CONNECTION_SECRETS, Connection, ConnectionSecrets, DatabaseConnection, Grant,
    InstallationId, Link, MEMBER_GRANTS, MEMBER_LINKS, MEMBER_REGISTRY, MemberGrants, MemberId,
    MemberLinks, MemberRegistry, MembersError, NewMember, SecretRef,
};
use speedyspec_admin_members_sql::{
    BlogSequence, MembersSchema, SqlMemberGrants, SqlMemberLinks, SqlMemberRegistry,
};
use speedyspec_admin_php::{AdminArea, MembersDatabase, MembersServices};
use speedyspec_container::Container;
use speedyspec_data::EngineConfig;
use speedyspec_data_query::EngineRegistry;
use speedyspec_data_sqlite::SqliteEngineFactory;
use speedyspec_hooks::Value;
use speedyspec_hooks_memory::MemoryHooks;
use speedyspec_php::{BootOptions, NativeArea, Php};
use speedyspec_secrets::{
    CurrentScope, LocalKeyring, MasterKeySource, MemorySecretStorage, SecretsApi, SystemClock,
};
use speedyspec_secrets_contracts::{Scope, Secret, SecretStorage, SecretVersion, SecretsError};
use speedyspec_secrets_sodium::SodiumCipher;
use speedyspec_wp_db::{MemoryWpdbHost, MemoryWpdbState, NativeWpdb, WpDbConfig, WpDbParts};
use speedyspec_wp_db_contracts::WpValue;
use speedyspec_wp_hooks::{IgnoreDeprecations, WpHookApi};
use speedyspec_wp_hooks_memory::MemoryHookStore;
use speedyspec_wp_hooks_php::WpHooksArea;
use speedyspec_wp_options_contracts::{NetworkOptions, OptionsError};

const HUB: &str = "00000000-0000-4000-8000-0000000000aa";
const MEMBER: &str = "00000000-0000-4000-8000-000000000001";
/// A test master key (32 bytes, base64).
const KEY: &str = "AAECAwQFBgcICQoLDA0ODxAREhMUFRYXGBkaGxwdHh8=";
const KEYS: [&str; 4] = [
    MEMBER_REGISTRY,
    MEMBER_GRANTS,
    MEMBER_LINKS,
    CONNECTION_SECRETS,
];

fn env(pairs: &[(&str, &str)]) -> Vec<(String, String)> {
    pairs
        .iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect()
}

fn admin_api_env() -> Vec<(String, String)> {
    env(&[
        ("SPEEDYSPEC_APP_ROLE", "admin-api"),
        ("SPEEDYSPEC_INSTALLATION_ID", HUB),
    ])
}

/// The Secrets API's Service Layer.
type SecretsApiSource = Rc<dyn Fn() -> Result<SecretsApi, SecretsError>>;

/// A test double of the composition root's adapter over a real Secrets API.
/// The fixed description of a secret store failure.
const SECRETS_FAILED: &str = "the connection secret store failed";

/// [`ConnectionSecrets`] over the Secrets API, in the current network's scope (Adapter). A secret is named by its
/// [`SecretRef`] (`member.{uuid}.db-password`, `member.{uuid}.token`). No error carries a value or a backend message.
pub struct SecretsConnectionSecrets {
    api: SecretsApiSource,
    scope: Rc<dyn CurrentScope>,
}

impl SecretsConnectionSecrets {
    /// The adapter over the Secrets API `api` builds, in the network `scope` names.
    pub fn new(api: SecretsApiSource, scope: Rc<dyn CurrentScope>) -> Self {
        Self { api, scope }
    }

    /// The Service Layer and the network scope; an unbound Secrets API is the `members` area unavailable.
    fn open(&self) -> Result<(SecretsApi, Scope), MembersError> {
        let api = (self.api)().map_err(secrets_error)?;
        let (network, _) = self.scope.current().map_err(secrets_error)?;
        Ok((api, Scope::Network { network }))
    }
}

/// The members error for a Secrets API error: unavailable is the `members` area unavailable, anything else a fixed
/// description.
fn secrets_error(e: SecretsError) -> MembersError {
    match e {
        SecretsError::Unavailable(_) => MembersError::Unavailable { area: "members" },
        _ => MembersError::Secrets(SECRETS_FAILED),
    }
}

impl ConnectionSecrets for SecretsConnectionSecrets {
    fn put(&self, secret: &SecretRef, value: &[u8], actor: u64) -> Result<(), MembersError> {
        let (api, scope) = self.open()?;
        api.set(&scope, secret.name(), value, actor)
            .map_err(secrets_error)
    }

    fn reveal(&self, secret: &SecretRef) -> Result<Option<Secret>, MembersError> {
        let (api, scope) = self.open()?;
        api.get(&scope, secret.name(), SecretVersion::Current)
            .map_err(secrets_error)
    }

    fn delete(&self, secret: &SecretRef, actor: u64) -> Result<bool, MembersError> {
        let (api, scope) = self.open()?;
        api.delete(&scope, secret.name(), actor)
            .map_err(secrets_error)
    }
}

/// Network 1, blog 1, a single site.
struct SingleSite;

impl CurrentScope for SingleSite {
    fn current(&self) -> Result<(u64, u64), SecretsError> {
        Ok((1, 1))
    }

    fn is_multisite(&self) -> Result<bool, SecretsError> {
        Ok(false)
    }
}

/// Network options as a map.
#[derive(Default)]
struct MapOptions(RefCell<HashMap<String, WpValue>>);

impl NetworkOptions for MapOptions {
    fn get_network_option(
        &self,
        _: Option<u64>,
        name: &str,
        default: Option<WpValue>,
    ) -> Result<WpValue, OptionsError> {
        Ok(self
            .0
            .borrow()
            .get(name)
            .cloned()
            .unwrap_or_else(|| default.unwrap_or(WpValue::Bool(false))))
    }

    fn add_network_option(
        &self,
        id: Option<u64>,
        name: &str,
        value: WpValue,
    ) -> Result<bool, OptionsError> {
        if self.0.borrow().contains_key(name) {
            return Ok(false);
        }
        self.update_network_option(id, name, value)
    }

    fn update_network_option(
        &self,
        _: Option<u64>,
        name: &str,
        value: WpValue,
    ) -> Result<bool, OptionsError> {
        self.0.borrow_mut().insert(name.to_string(), value);
        Ok(true)
    }

    fn delete_network_option(&self, _: Option<u64>, name: &str) -> Result<bool, OptionsError> {
        Ok(self.0.borrow_mut().remove(name).is_some())
    }
}

fn wpdb() -> Rc<NativeWpdb> {
    let registry = EngineRegistry::new();
    registry.register_factory(Rc::new(SqliteEngineFactory));
    registry
        .configure(EngineConfig {
            name: "default".into(),
            url: "sqlite://:memory:".into(),
            options: BTreeMap::from([("database".into(), "speedyspec_test".into())]),
        })
        .unwrap();
    let db = Rc::new(NativeWpdb::new(WpDbParts {
        store: registry.sql("default").unwrap(),
        hooks: hooks(),
        state: Rc::new(MemoryWpdbState::new()),
        host: Rc::new(MemoryWpdbHost::new()),
        config: WpDbConfig {
            user: String::new(),
            password: String::new(),
            name: "speedyspec_test".into(),
            host: "localhost".into(),
            charset: Some("utf8mb4".into()),
            collate: None,
            table_prefix: "wp_".into(),
        },
    }));
    db.db_connect(true).unwrap();
    db.set_prefix("wp_", true).unwrap();
    db
}

fn hooks() -> Rc<WpHookApi> {
    Rc::new(WpHookApi::new(
        Rc::new(MemoryHookStore::new()),
        Rc::new(IgnoreDeprecations),
    ))
}

/// The Secrets API over `storage`, a local keyring with a fixed master key, and libsodium.
fn secrets(storage: Rc<MemorySecretStorage>) -> SecretsApiSource {
    let cipher = Rc::new(SodiumCipher::new());
    let keys = MasterKeySource::new(cipher.clone())
        .resolve(
            &|name: &str| (name == "SPEEDYSPEC_SECRETS_KEY").then(|| KEY.to_owned()),
            Path::new(""),
        )
        .unwrap();
    let keyring = Rc::new(LocalKeyring::new(keys, cipher.clone(), cipher.clone()));
    let hooks = hooks();
    Rc::new(move || {
        Ok(SecretsApi::new(
            storage.clone(),
            keyring.clone(),
            cipher.clone(),
            hooks.clone(),
            Rc::new(SystemClock),
        ))
    })
}

fn services(storage: Rc<MemorySecretStorage>) -> MembersServices {
    services_over(wpdb(), Rc::new(MapOptions::default()), storage)
}

fn services_over(
    db: Rc<NativeWpdb>,
    options: Rc<MapOptions>,
    storage: Rc<MemorySecretStorage>,
) -> MembersServices {
    MembersServices {
        database: Some(MembersDatabase {
            wpdb: db,
            network_options: options,
            engine: BlogSequence::Sqlite,
        }),
        secrets: Rc::new(SecretsConnectionSecrets::new(
            secrets(storage),
            Rc::new(SingleSite),
        )),
        multisite: Rc::new(|| SingleSite.is_multisite()),
    }
}

fn area(container: &Rc<Container>) -> AdminArea {
    AdminArea::new(container.clone(), Rc::new(|_| Value::Null))
}

struct Hub {
    container: Rc<Container>,
    area: AdminArea,
    storage: Rc<MemorySecretStorage>,
    db: Rc<NativeWpdb>,
    options: Rc<MapOptions>,
}

impl Hub {
    fn registry(&self) -> Rc<dyn MemberRegistry> {
        self.container.make_port(MEMBER_REGISTRY).unwrap()
    }

    fn grants(&self) -> Rc<dyn MemberGrants> {
        self.container.make_port(MEMBER_GRANTS).unwrap()
    }

    fn links(&self) -> Rc<dyn MemberLinks> {
        self.container.make_port(MEMBER_LINKS).unwrap()
    }

    fn secrets(&self) -> Rc<dyn ConnectionSecrets> {
        self.container.make_port(CONNECTION_SECRETS).unwrap()
    }
}

fn check(ok: bool, why: impl FnOnce() -> String) -> Result<(), String> {
    if ok { Ok(()) } else { Err(why()) }
}

fn run(php: &Php, code: &str) -> Result<Value, String> {
    php.eval("case", code).map_err(|e| e.to_string())
}

/// A fresh request with WordPress's `is_multisite()` as `multisite` says.
fn request(php: &Php, multisite: bool) -> Result<(), String> {
    php.restart_request().map_err(|e| e.to_string())?;
    run(
        php,
        &format!(
            "if (!function_exists('is_multisite')) {{ function is_multisite() {{ return !empty($GLOBALS['multisite']); }} }} $GLOBALS['multisite'] = {multisite};"
        ),
    )?;
    Ok(())
}

fn member(n: u8) -> NewMember {
    NewMember {
        installation: InstallationId::parse(&format!("00000000-0000-4000-8000-0000000000{n:02x}"))
            .unwrap(),
        name: format!("Member {n}"),
        home: format!("https://m{n}.example.test"),
        site_url: format!("https://m{n}.example.test"),
        network: None,
        connection: Connection::Database(DatabaseConnection {
            host: "db.internal".into(),
            database: format!("m{n}"),
            user: "hub".into(),
            table_prefix: "wp_".into(),
            charset: None,
            collate: None,
            access: Access::ReadWrite,
        }),
    }
}

fn grant(user: u64, member: MemberId) -> Grant {
    Grant {
        user,
        member,
        role: Some("editor".into()),
        local_login: None,
        read_only: false,
        revision: 0,
    }
}

/// Users 5 and 6 each hold a grant and a link on a fresh member; its id.
fn grants_for_five_and_six(hub: &Hub, n: u8) -> Result<MemberId, String> {
    let id = hub.registry().add(&member(n)).map_err(|e| e.to_string())?;
    for user in [5, 6] {
        hub.grants()
            .put(&grant(user, id))
            .map_err(|e| e.to_string())?;
        hub.links()
            .put(&Link {
                user,
                member: id,
                local_user: 40 + i64::try_from(user).unwrap(),
            })
            .map_err(|e| e.to_string())?;
    }
    Ok(id)
}

/// Whether `user` still holds a grant and a link on `member`.
fn holds(hub: &Hub, user: u64, member: MemberId) -> Result<(bool, bool), String> {
    let grant = hub
        .grants()
        .get(user, member)
        .map_err(|e| e.to_string())?
        .is_some();
    let link = hub
        .links()
        .get(user, member)
        .map_err(|e| e.to_string())?
        .is_some();
    Ok((grant, link))
}

type Case = fn(&Php, &Hub) -> Result<(), String>;

const CASES: &[(&str, Case)] = &[
    ("keys_resolve_in_the_admin_api_app", case_keys_resolve),
    ("keys_unbound_in_a_public_worker", case_public_worker),
    (
        "no_database_registers_routes_but_binds_nothing",
        case_no_database,
    ),
    (
        "a_bad_installation_id_refuses_without_echoing_it",
        case_bad_installation,
    ),
    ("members_routes_registered", case_routes_registered),
    (
        "secret_round_trips_under_the_network_scope",
        case_secret_round_trip,
    ),
    ("cleanup_callbacks_are_named_actions", case_has_action),
    (
        "deleting_a_hub_user_drops_their_grants_and_links",
        case_deleted_user,
    ),
    (
        "multisite_removal_from_one_site_keeps_them",
        case_multisite_removal_keeps,
    ),
    (
        "multisite_network_deletion_drops_them",
        case_wpmu_delete_user,
    ),
];

fn case_keys_resolve(_: &Php, hub: &Hub) -> Result<(), String> {
    for key in KEYS {
        check(hub.container.has(key), || format!("{key} unbound"))?;
    }
    hub.registry();
    hub.grants();
    hub.links();
    hub.secrets();
    check(
        hub.area.hub_installation() == Some(InstallationId::parse(HUB).unwrap()),
        || format!("hub installation: {:?}", hub.area.hub_installation()),
    )
}

fn case_public_worker(_: &Php, _: &Hub) -> Result<(), String> {
    for role in [
        env(&[("SPEEDYSPEC_INSTALLATION_ID", HUB)]),
        env(&[("SPEEDYSPEC_APP_ROLE", "public")]),
    ] {
        let container = Rc::new(Container::new());
        let area = area(&container);
        area.serve_members(&role, services(Rc::new(MemorySecretStorage::new())))?;
        for key in KEYS {
            check(!container.has(key), || format!("{key} bound in {role:?}"))?;
        }
        check(area.hub_installation().is_none(), || {
            "a public worker has no hub installation".into()
        })?;
    }
    Ok(())
}

fn case_no_database(php: &Php, _: &Hub) -> Result<(), String> {
    let container = Rc::new(Container::new());
    let area = area(&container);
    let mut services = services(Rc::new(MemorySecretStorage::new()));
    services.database = None;
    area.serve_members(&env(&[("SPEEDYSPEC_APP_ROLE", "admin-api")]), services)?;
    for key in KEYS {
        check(!container.has(key), || {
            format!("{key} bound without a database")
        })?;
    }
    check(area.hub_installation().is_none(), || {
        "no SPEEDYSPEC_INSTALLATION_ID, no hub installation".into()
    })?;
    // The routes are registered as a request starts, and answer 501 area `members` (Ruling P22).
    request(php, false)?;
    run(
        php,
        "if (!function_exists('is_super_admin')) { function is_super_admin($user) { return 1 === $user; } }",
    )?;
    NativeArea::request_start(&area);
    let reply = area
        .routes()
        .routes()
        .into_iter()
        .find(|r| r.name.as_str() == "ss-admin-api/members")
        .map(|route| match route.handler {
            RouteHandler::Plain(handler) => handler
                .handle(&AdminCall {
                    route: route.name.clone(),
                    method: route.methods[0],
                    path_params: BTreeMap::new(),
                    query: BTreeMap::new(),
                    body: speedyspec_operation_contracts::Value::Null,
                    user: Some(1),
                    headers: BTreeMap::new(),
                    raw_body: Vec::new(),
                })
                .map_err(|e| format!("{e:?}")),
            RouteHandler::Operation(name) => Err(format!("an operation route: {name}")),
        });
    area.request_end();
    let reply = reply.ok_or("ss-admin-api/members not registered")??;
    check(reply == unavailable_reply("members"), || {
        format!("not 501 members: {reply:?}")
    })
}

fn case_bad_installation(_: &Php, _: &Hub) -> Result<(), String> {
    let container = Rc::new(Container::new());
    let err = area(&container)
        .serve_members(
            &env(&[
                ("SPEEDYSPEC_APP_ROLE", "admin-api"),
                ("SPEEDYSPEC_INSTALLATION_ID", "NOT-A-UUID-zzz"),
            ]),
            services(Rc::new(MemorySecretStorage::new())),
        )
        .err()
        .ok_or("a bad installation id was accepted")?;
    check(
        err.contains("SPEEDYSPEC_INSTALLATION_ID") && !err.contains("zzz"),
        || err.clone(),
    )
}

fn case_routes_registered(php: &Php, hub: &Hub) -> Result<(), String> {
    request(php, false)?;
    let names: Vec<String> = hub
        .area
        .routes()
        .routes()
        .iter()
        .map(|r| r.name.as_str().to_owned())
        .collect();
    for name in ["ss-admin-api/members", "ss-admin-api/member-grant-update"] {
        check(names.iter().any(|n| n == name), || {
            format!("{name} not registered: {names:?}")
        })?;
    }
    Ok(())
}

fn case_secret_round_trip(_: &Php, hub: &Hub) -> Result<(), String> {
    let installation = InstallationId::parse(MEMBER).unwrap();
    let secret = SecretRef::db_password(&installation);
    let secrets = hub.secrets();
    secrets
        .put(&secret, b"hunter2", 1)
        .map_err(|e| e.to_string())?;
    let revealed = secrets
        .reveal(&secret)
        .map_err(|e| e.to_string())?
        .ok_or("no secret")?;
    check(revealed.reveal() == b"hunter2", || "another value".into())?;
    let names: Vec<String> = hub
        .storage
        .names(&Scope::Network { network: 1 })
        .map_err(|e| e.to_string())?
        .iter()
        .map(|n| n.as_str().to_owned())
        .collect();
    let want = format!("member.{MEMBER}.db-password");
    check(names == [want.clone()], || {
        format!("network scope holds {names:?}, want {want}")
    })?;
    let site = hub
        .storage
        .names(&Scope::Site {
            network: 1,
            blog: 1,
        })
        .map_err(|e| e.to_string())?;
    check(site.is_empty(), || "a site-scope secret".into())?;
    check(
        secrets.delete(&secret, 1).map_err(|e| e.to_string())?,
        || "deleted nothing".into(),
    )?;
    check(
        secrets
            .reveal(&secret)
            .map_err(|e| e.to_string())?
            .is_none(),
        || "still there".into(),
    )
}

fn case_has_action(php: &Php, _: &Hub) -> Result<(), String> {
    request(php, false)?;
    for (hook, callback) in [
        ("deleted_user", "_ss_admin_members_deleted_user"),
        ("wpmu_delete_user", "_ss_admin_members_wpmu_delete_user"),
    ] {
        let got = run(php, &format!("return has_action('{hook}', '{callback}');"))?;
        check(got == Value::Int(10), || format!("{hook}: {got:?}"))?;
    }
    // Removable, as any named callback.
    let removed = run(
        php,
        "return remove_action('deleted_user', '_ss_admin_members_deleted_user') && false === has_action('deleted_user', '_ss_admin_members_deleted_user');",
    )?;
    check(removed == Value::Bool(true), || {
        format!("removed: {removed:?}")
    })
}

fn case_deleted_user(php: &Php, hub: &Hub) -> Result<(), String> {
    let id = grants_for_five_and_six(hub, 2)?;
    request(php, false)?;
    run(php, "do_action('deleted_user', 5, null, null);")?;
    check(holds(hub, 5, id)? == (false, false), || {
        "user 5 kept a grant or link".into()
    })?;
    check(
        hub.grants()
            .for_user(5)
            .map_err(|e| e.to_string())?
            .is_empty(),
        || "user 5 kept grants".into(),
    )?;
    check(holds(hub, 6, id)? == (true, true), || {
        "user 6 lost a grant or link".into()
    })
}

fn case_multisite_removal_keeps(php: &Php, hub: &Hub) -> Result<(), String> {
    let id = grants_for_five_and_six(hub, 3)?;
    request(php, true)?;
    run(php, "do_action('deleted_user', 5, null, null);")?;
    check(holds(hub, 5, id)? == (true, true), || {
        "removing user 5 from one site dropped a grant or link".into()
    })
}

fn case_wpmu_delete_user(php: &Php, hub: &Hub) -> Result<(), String> {
    let id = grants_for_five_and_six(hub, 4)?;
    request(php, true)?;
    run(php, "do_action('wpmu_delete_user', 5, null);")?;
    check(holds(hub, 5, id)? == (false, false), || {
        "user 5 kept a grant or link".into()
    })?;
    check(holds(hub, 6, id)? == (true, true), || {
        "user 6 lost a grant or link".into()
    })
}

/// The worker role variable: this binary runs the admin API cases, then itself again as a public worker.
const ROLE: &str = "SPEEDYSPEC_MEMBERS_TEST_ROLE";

const PUBLIC_CASES: &[(&str, Case)] = &[
    (
        "public_worker_binds_no_key_and_no_route",
        case_public_no_keys_no_routes,
    ),
    (
        "public_worker_adds_the_cleanup_callbacks",
        case_public_has_action,
    ),
    (
        "no_members_tables_deletion_does_nothing",
        case_public_no_tables,
    ),
    (
        "public_worker_deletion_drops_grants_and_links",
        case_public_deleted_user,
    ),
];

fn case_public_no_keys_no_routes(php: &Php, hub: &Hub) -> Result<(), String> {
    for key in KEYS {
        check(!hub.container.has(key), || format!("{key} bound"))?;
    }
    request(php, false)?;
    let routes = hub.area.routes().routes();
    check(routes.is_empty(), || format!("{} routes", routes.len()))?;
    check(hub.area.hub_installation().is_none(), || {
        "a public worker has no hub installation".into()
    })
}

fn case_public_has_action(php: &Php, _: &Hub) -> Result<(), String> {
    request(php, false)?;
    for (hook, callback) in [
        ("deleted_user", "_ss_admin_members_deleted_user"),
        ("wpmu_delete_user", "_ss_admin_members_wpmu_delete_user"),
    ] {
        let got = run(php, &format!("return has_action('{hook}', '{callback}');"))?;
        check(got == Value::Int(10), || format!("{hook}: {got:?}"))?;
    }
    Ok(())
}

const TABLES: [&str; 3] = [
    "wp_speedyspec_members",
    "wp_speedyspec_member_grants",
    "wp_speedyspec_member_links",
];

fn case_public_no_tables(php: &Php, hub: &Hub) -> Result<(), String> {
    for multisite in [false, true] {
        request(php, multisite)?;
        run(
            php,
            "do_action('deleted_user', 5, null, null); do_action('wpmu_delete_user', 5, null);",
        )?;
    }
    for table in TABLES {
        let read = hub
            .db
            .query_bytes(format!("SELECT 1 FROM {table} LIMIT 1").as_bytes());
        check(read.is_err(), || format!("{table} was created"))?;
    }
    check(hub.options.0.borrow().is_empty(), || {
        format!("options written: {:?}", hub.options.0.borrow().keys())
    })
}

fn case_public_deleted_user(php: &Php, hub: &Hub) -> Result<(), String> {
    let db: Rc<dyn speedyspec_wp_db_contracts::Wpdb> = hub.db.clone();
    MembersSchema::ensure_for(db.as_ref(), hub.options.as_ref(), BlogSequence::Sqlite)
        .map_err(|e| e.to_string())?;
    let registry = SqlMemberRegistry::new(db.clone(), false, BlogSequence::Sqlite);
    let grants = SqlMemberGrants::new(db.clone());
    let links = SqlMemberLinks::new(db);
    let id = registry.add(&member(7)).map_err(|e| e.to_string())?;
    for user in [5, 6] {
        grants.put(&grant(user, id)).map_err(|e| e.to_string())?;
        links
            .put(&Link {
                user,
                member: id,
                local_user: 40 + i64::try_from(user).unwrap(),
            })
            .map_err(|e| e.to_string())?;
    }
    request(php, false)?;
    run(php, "do_action('deleted_user', 5, null, null);")?;
    let held = |user| -> Result<(bool, bool), String> {
        Ok((
            grants.get(user, id).map_err(|e| e.to_string())?.is_some(),
            links.get(user, id).map_err(|e| e.to_string())?.is_some(),
        ))
    };
    check(held(5)? == (false, false), || {
        "user 5 kept a grant or link".into()
    })?;
    check(held(6)? == (true, true), || {
        "user 6 lost a grant or link".into()
    })
}

/// Runs this binary again as a public worker; whether its cases passed.
fn run_as_public_worker() -> bool {
    let Ok(exe) = std::env::current_exe() else {
        println!("FAILED: public worker: no test binary path");
        return false;
    };
    match std::process::Command::new(exe).env(ROLE, "public").status() {
        Ok(status) => status.success(),
        Err(err) => {
            println!("FAILED: public worker: {err}");
            false
        }
    }
}

fn main() -> ExitCode {
    let public = std::env::var(ROLE).is_ok_and(|role| role == "public");
    let role_env = if public {
        env(&[
            ("SPEEDYSPEC_APP_ROLE", "public"),
            ("SPEEDYSPEC_INSTALLATION_ID", HUB),
        ])
    } else {
        admin_api_env()
    };
    let container = Rc::new(Container::new());
    let hooks = WpHooksArea::new(container.clone(), Rc::new(MemoryHookStore::new()));
    let admin = area(&container);
    let storage = Rc::new(MemorySecretStorage::new());
    let db = wpdb();
    let options = Rc::new(MapOptions::default());
    let services = services_over(db.clone(), options.clone(), storage.clone());
    if let Err(err) = admin.serve_members(&role_env, services) {
        println!("FAILED: serve_members: {err}");
        return ExitCode::FAILURE;
    }
    let areas: Vec<Rc<dyn NativeArea>> = vec![Rc::new(hooks), Rc::new(admin.clone())];
    let php = match Php::boot(BootOptions {
        hooks: Rc::new(MemoryHooks::new()),
        preload: &[],
        areas,
        strip_native_under: Vec::new(),
    }) {
        Ok(php) => php,
        Err(err) => {
            println!("FAILED: boot: {err}");
            return ExitCode::FAILURE;
        }
    };
    let hub = Hub {
        container,
        area: admin,
        storage,
        db,
        options,
    };
    let mut failed = 0;
    for (name, case) in if public { PUBLIC_CASES } else { CASES } {
        match case(&php, &hub) {
            Ok(()) => println!("ok: {name}"),
            Err(why) => {
                failed += 1;
                println!("FAILED: {name}: {why}");
            }
        }
    }
    drop(php);
    if !public && !run_as_public_worker() {
        failed += 1;
    }
    if failed == 0 {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}

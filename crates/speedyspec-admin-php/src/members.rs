//! Connected installations at the hub's PHP edge: the members ports bound in the admin API worker, the connection
//! secrets kept by the Secrets API, and the cleanup when a hub user is deleted.
//!
//! Only the admin API app (`SPEEDYSPEC_APP_ROLE=admin-api`) binds the ports and registers the routes
//! ([`AdminArea::serve_members`]): its `members` and `members/{member}/grants` routes are the only callers, and a public
//! worker leaves every key unbound. Without a database the routes still register and answer 501 area `members`.
//!
//! The cleanup when a hub user is deleted runs in every worker with a database (Ruling P24), since WP-CLI and plugins
//! delete users through any worker. It holds its own repositories, not the container's keys, and does nothing while
//! the members tables do not exist: it never creates them.
//!
//! Patterns: Adapter ([`SecretsConnectionSecrets`]: the contracts' `ConnectionSecrets` over the Secrets API's Service
//! Layer); Decorator (the hub's repositories run the schema's one-time `ensure` before the SQL repositories they
//! wrap, and the registry asks PHP whether the hub is a multisite as each call runs, since WordPress is not loaded
//! when the worker boots); Registrar (the management routes, over ports resolved as each request starts); Observer
//! (the named `deleted_user` and `wpmu_delete_user` callbacks).
//!
//! [`AdminArea::serve_members`]: crate::AdminArea::serve_members

use std::cell::Cell;
use std::rc::Rc;

use speedyspec_admin::optional_port;
use speedyspec_admin_contracts::Registrar;
use speedyspec_admin_members::{MembersPorts, MembersStore, is_read_only, member_kind};
use speedyspec_admin_members_contracts::{
    CONNECTION_SECRETS, Connection, ConnectionSecrets, Grant, InstallationId, Link, MEMBER_GRANTS,
    MEMBER_LINKS, MEMBER_REGISTRY, Member, MemberGrants, MemberId, MemberLinks, MemberRegistry,
    MembersError, NewMember, SecretRef,
};
pub use speedyspec_admin_members_sql::BlogSequence;
use speedyspec_admin_members_sql::{
    MembersSchema, SqlMemberGrants, SqlMemberLinks, SqlMemberRegistry,
};
use speedyspec_admin_shell::{MemberSite, MemberSites, MemberSitesError};
use speedyspec_container::Container;
use speedyspec_hooks::Value;
use speedyspec_php::native::NativeError;
use speedyspec_secrets::{CurrentScope, SecretsApi};
use speedyspec_secrets_contracts::{Scope, Secret, SecretVersion, SecretsError};
use speedyspec_wp_db_contracts::Wpdb;
use speedyspec_wp_options_contracts::NetworkOptions;
use speedyspec_wp_users_contracts::{USER_LOOKUP, UserLookup};

use crate::wp::{call, error_log, php_int, truthy};

/// The `deleted_user` callback.
pub(crate) const DELETED_USER: &str = "_ss_admin_members_deleted_user";
/// The `wpmu_delete_user` callback.
pub(crate) const WPMU_DELETE_USER: &str = "_ss_admin_members_wpmu_delete_user";

/// The worker environment variable that holds the hub's own installation id (a lowercase hyphenated UUID).
pub const INSTALLATION_ID_ENV: &str = "SPEEDYSPEC_INSTALLATION_ID";

/// The Secrets API's Service Layer over the storage and keyring bound when it is called; an error when none is.
pub type SecretsApiSource = Rc<dyn Fn() -> Result<SecretsApi, SecretsError>>;

/// The hub's database, as the members tables need it.
pub struct MembersDatabase {
    /// The worker's wpdb.
    pub wpdb: Rc<dyn Wpdb>,
    /// The network options, where the schema's version is kept.
    pub network_options: Rc<dyn NetworkOptions>,
    /// The engine the wpdb runs on, for the blogs sequence and the tables' charset.
    pub engine: BlogSequence,
}

/// What the members area is built over.
pub struct MembersServices {
    /// The hub's database; `None` binds no members port (every route answers 501 area `members`).
    pub database: Option<MembersDatabase>,
    /// The Secrets API, for the connection secrets.
    pub secrets: SecretsApiSource,
    /// The current network, and whether the hub is a multisite.
    pub scope: Rc<dyn CurrentScope>,
}

/// The hub's installation id from `env`'s [`INSTALLATION_ID_ENV`]: `None` when it is unset or empty.
///
/// # Errors
///
/// A message naming the variable, never its value, when it is not a lowercase hyphenated UUID.
pub fn installation_from_env(env: &[(String, String)]) -> Result<Option<InstallationId>, String> {
    let Some((_, value)) = env
        .iter()
        .find(|(k, v)| k == INSTALLATION_ID_ENV && !v.is_empty())
    else {
        return Ok(None);
    };
    InstallationId::parse(value)
        .map(Some)
        .map_err(|_| format!("{INSTALLATION_ID_ENV} must be a lowercase hyphenated UUID"))
}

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

/// The members tables, created once per worker before the first call that needs them.
struct Schema {
    db: Rc<MembersDatabase>,
    ready: Cell<bool>,
}

impl Schema {
    fn ensure(&self) -> Result<(), MembersError> {
        if !self.ready.get() {
            MembersSchema::ensure_for(
                self.db.wpdb.as_ref(),
                self.db.network_options.as_ref(),
                self.db.engine,
            )?;
            self.ready.set(true);
        }
        Ok(())
    }
}

/// The member registry, after the schema, asking whether the hub is a multisite as each call runs.
struct HubRegistry {
    schema: Rc<Schema>,
    scope: Rc<dyn CurrentScope>,
}

impl HubRegistry {
    fn registry(&self) -> Result<SqlMemberRegistry, MembersError> {
        self.schema.ensure()?;
        let multisite = self
            .scope
            .is_multisite()
            .map_err(|_| MembersError::Storage("whether the hub is a multisite is unknown"))?;
        let db = &self.schema.db;
        Ok(SqlMemberRegistry::new(
            db.wpdb.clone(),
            multisite,
            db.engine,
        ))
    }
}

impl MemberRegistry for HubRegistry {
    fn list(&self) -> Result<Vec<Member>, MembersError> {
        self.registry()?.list()
    }

    fn get(&self, id: MemberId) -> Result<Option<Member>, MembersError> {
        self.registry()?.get(id)
    }

    fn add(&self, member: &NewMember) -> Result<MemberId, MembersError> {
        self.registry()?.add(member)
    }

    fn update(&self, member: &Member) -> Result<Member, MembersError> {
        self.registry()?.update(member)
    }

    fn remove(&self, id: MemberId) -> Result<bool, MembersError> {
        self.registry()?.remove(id)
    }

    fn is_member(&self, id: u64) -> Result<bool, MembersError> {
        self.registry()?.is_member(id)
    }
}

/// The grants, after the schema.
struct HubGrants {
    schema: Rc<Schema>,
    grants: SqlMemberGrants,
}

impl MemberGrants for HubGrants {
    fn for_user(&self, user: u64) -> Result<Vec<Grant>, MembersError> {
        self.schema.ensure()?;
        self.grants.for_user(user)
    }

    fn for_member(&self, member: MemberId) -> Result<Vec<Grant>, MembersError> {
        self.schema.ensure()?;
        self.grants.for_member(member)
    }

    fn get(&self, user: u64, member: MemberId) -> Result<Option<Grant>, MembersError> {
        self.schema.ensure()?;
        self.grants.get(user, member)
    }

    fn put(&self, grant: &Grant) -> Result<Grant, MembersError> {
        self.schema.ensure()?;
        self.grants.put(grant)
    }

    fn remove(&self, user: u64, member: MemberId) -> Result<bool, MembersError> {
        self.schema.ensure()?;
        self.grants.remove(user, member)
    }
}

/// The links, after the schema.
struct HubLinks {
    schema: Rc<Schema>,
    links: SqlMemberLinks,
}

impl MemberLinks for HubLinks {
    fn get(&self, user: u64, member: MemberId) -> Result<Option<i64>, MembersError> {
        self.schema.ensure()?;
        self.links.get(user, member)
    }

    fn put(&self, link: &Link) -> Result<(), MembersError> {
        self.schema.ensure()?;
        self.links.put(link)
    }

    fn remove_member(&self, member: MemberId) -> Result<(), MembersError> {
        self.schema.ensure()?;
        self.links.remove_member(member)
    }

    fn remove_user(&self, user: u64) -> Result<(), MembersError> {
        self.schema.ensure()?;
        self.links.remove_user(user)
    }
}

/// Binds the members ports in `container`: the repositories over the hub's database (when there is one) and the
/// connection secrets over the Secrets API. Without a database nothing is bound, so the store is unavailable as a
/// whole (Ruling P22).
pub(crate) fn bind(
    container: &Container,
    database: Rc<MembersDatabase>,
    secrets: SecretsApiSource,
    scope: Rc<dyn CurrentScope>,
) {
    let wpdb = database.wpdb.clone();
    let schema = Rc::new(Schema {
        db: database,
        ready: Cell::new(false),
    });
    let registry: Rc<dyn MemberRegistry> = Rc::new(HubRegistry {
        schema: schema.clone(),
        scope: scope.clone(),
    });
    let grants: Rc<dyn MemberGrants> = Rc::new(HubGrants {
        schema: schema.clone(),
        grants: SqlMemberGrants::new(wpdb.clone()),
    });
    let links: Rc<dyn MemberLinks> = Rc::new(HubLinks {
        schema,
        links: SqlMemberLinks::new(wpdb),
    });
    let secrets: Rc<dyn ConnectionSecrets> = Rc::new(SecretsConnectionSecrets::new(secrets, scope));
    container.bind_port::<dyn MemberRegistry>(MEMBER_REGISTRY, move |_, _| Ok(registry.clone()));
    container.bind_port::<dyn MemberGrants>(MEMBER_GRANTS, move |_, _| Ok(grants.clone()));
    container.bind_port::<dyn MemberLinks>(MEMBER_LINKS, move |_, _| Ok(links.clone()));
    container
        .bind_port::<dyn ConnectionSecrets>(CONNECTION_SECRETS, move |_, _| Ok(secrets.clone()));
}

/// The store, when all four of its ports resolve; otherwise `None` (Ruling P22).
pub(crate) fn store(container: &Container) -> Option<MembersStore> {
    macro_rules! port {
        ($t:ty, $key:expr) => {
            optional_port::<$t>(container, $key).ok().flatten()?
        };
    }
    Some(MembersStore {
        registry: port!(dyn MemberRegistry, MEMBER_REGISTRY),
        grants: port!(dyn MemberGrants, MEMBER_GRANTS),
        links: port!(dyn MemberLinks, MEMBER_LINKS),
        secrets: port!(dyn ConnectionSecrets, CONNECTION_SECRETS),
    })
}

/// The shell's `MemberSites` port, when the members store is bound.
pub(crate) fn member_sites(container: &Container) -> Option<Rc<dyn MemberSites>> {
    let store = store(container)?;
    Some(Rc::new(HubMemberSites {
        registry: store.registry,
        grants: store.grants,
    }))
}

/// [`MemberSites`] over the member registry and the grants (Adapter): which members a user sees, and how `My Sites`
/// shows them. The kind and the read-only rule are the members crate's own.
struct HubMemberSites {
    registry: Rc<dyn MemberRegistry>,
    grants: Rc<dyn MemberGrants>,
}

fn sites_error(e: MembersError) -> MemberSitesError {
    match e {
        MembersError::Unavailable { area } => MemberSitesError::Unavailable { area },
        _ => MemberSitesError::Failed,
    }
}

impl MemberSites for HubMemberSites {
    fn visible_to(
        &self,
        user: u64,
        super_admin: bool,
        admin_base: &str,
    ) -> Result<Vec<MemberSite>, MemberSitesError> {
        // A grant narrows access even for a super admin who holds one.
        let grants = self.grants.for_user(user).map_err(sites_error)?;
        let mut members = self.registry.list().map_err(sites_error)?;
        members.sort_by_key(|m| m.id.get());
        Ok(members
            .into_iter()
            .filter_map(|member| {
                let grant = grants.iter().find(|g| g.member == member.id);
                if !super_admin && grant.is_none() {
                    return None;
                }
                let id = member.id.get();
                let (access, rest_root) = match &member.connection {
                    Connection::Database(_) => (
                        if is_read_only(&member, grant) {
                            "read-only"
                        } else {
                            "read-write"
                        },
                        format!("{}/wp-json/", member.home.trim_end_matches('/')),
                    ),
                    Connection::Token(token) => {
                        ("token", format!("{}{}", token.admin_api, token.rest_root))
                    }
                };
                Some(MemberSite {
                    id,
                    kind: member_kind(&member),
                    access,
                    rest_root,
                    admin_root: format!("{admin_base}sites/{id}/"),
                    name: member.name,
                    home: member.home,
                })
            })
            .collect())
    }
}

/// WordPress's `is_super_admin( $user )`.
fn is_super_admin(user: u64) -> bool {
    let Ok(user) = i64::try_from(user) else {
        return false;
    };
    call("is_super_admin", &[Value::Int(user)]).is_ok_and(|v| truthy(&v))
}

/// The management routes, over the ports bound as each request starts: a PHP object bound at a key for the request
/// answers for it.
pub(crate) fn registrar(container: Rc<Container>) -> Registrar {
    Rc::new(move |pages, routes| {
        let ports = MembersPorts {
            store: store(&container),
            is_super_admin: Rc::new(is_super_admin),
            users: optional_port::<dyn UserLookup>(&container, USER_LOOKUP)
                .ok()
                .flatten(),
        };
        speedyspec_admin_members::registrar(ports)(pages, routes);
    })
}

/// The request started: the cleanup callbacks go on their actions.
pub(crate) fn request_start() {
    if !call("function_exists", &[Value::Str("add_action".into())]).is_ok_and(|v| truthy(&v)) {
        return;
    }
    for (hook, callback) in [
        ("deleted_user", DELETED_USER),
        ("wpmu_delete_user", WPMU_DELETE_USER),
    ] {
        let _ = call(
            "add_action",
            &[
                Value::Str(hook.into()),
                Value::Str(callback.into()),
                Value::Int(10),
                Value::Int(1),
            ],
        );
    }
}

/// A deleted hub user's grants and links, removed over the worker's own repositories (not the container's keys, which
/// only the admin API app binds).
pub(crate) struct Cleanup {
    options: Rc<dyn NetworkOptions>,
    grants: SqlMemberGrants,
    links: SqlMemberLinks,
}

impl Cleanup {
    pub(crate) fn new(database: &MembersDatabase) -> Self {
        Self {
            options: database.network_options.clone(),
            grants: SqlMemberGrants::new(database.wpdb.clone()),
            links: SqlMemberLinks::new(database.wpdb.clone()),
        }
    }

    /// Removes every grant and link `user` holds. Nothing while the tables do not exist. Every grant is tried; the
    /// first failure is returned.
    fn forget(&self, user: u64) -> Result<(), MembersError> {
        if !MembersSchema::is_installed(self.options.as_ref())? {
            return Ok(());
        }
        let mut result = Ok(());
        for grant in self.grants.for_user(user)? {
            if let Err(e) = self.grants.remove(user, grant.member) {
                result = result.and(Err(e));
            }
        }
        let links = self.links.remove_user(user);
        result.and(links)
    }
}

/// `deleted_user`: on a single site the user is gone, so their grants and links go too. On a multisite the action
/// also fires when a user is only removed from one site; there `wpmu_delete_user` cleans up instead.
pub(crate) fn deleted_user(
    cleanup: Option<&Cleanup>,
    args: &[Value],
) -> Result<Value, NativeError> {
    let multisite = call("is_multisite", &[]).is_ok_and(|v| truthy(&v));
    if !multisite {
        forget_user(cleanup, args);
    }
    Ok(Value::Null)
}

/// `wpmu_delete_user`: the user is being deleted from the network, so their grants and links go.
pub(crate) fn wpmu_delete_user(
    cleanup: Option<&Cleanup>,
    args: &[Value],
) -> Result<Value, NativeError> {
    forget_user(cleanup, args);
    Ok(Value::Null)
}

/// Removes every grant and link the hub user in `args[0]` holds. Without a database nothing happens; a failure is
/// logged with a fixed message, never stopping the user's deletion.
fn forget_user(cleanup: Option<&Cleanup>, args: &[Value]) {
    let Some(cleanup) = cleanup else {
        return;
    };
    let Ok(user) = u64::try_from(args.first().map_or(0, php_int)) else {
        return;
    };
    if user != 0 && cleanup.forget(user).is_err() {
        error_log(
            "SpeedySpec: the connected-site grants or links of a deleted user could not be removed.",
        );
    }
}

#[cfg(test)]
mod member_sites_tests {
    use std::cell::RefCell;

    use speedyspec_admin_members_contracts::{
        Access, DatabaseConnection, Grant, InstallationId, MemberId, NetworkFacts, NewMember,
        TokenConnection,
    };

    use super::*;

    #[derive(Default)]
    struct Fake {
        members: RefCell<Vec<Member>>,
        grants: RefCell<Vec<Grant>>,
        failure: RefCell<Option<MembersError>>,
    }

    impl MemberRegistry for Fake {
        fn list(&self) -> Result<Vec<Member>, MembersError> {
            if let Some(e) = self.failure.borrow().clone() {
                return Err(e);
            }
            let mut all = self.members.borrow().clone();
            all.reverse();
            Ok(all)
        }
        fn get(&self, _: MemberId) -> Result<Option<Member>, MembersError> {
            unimplemented!()
        }
        fn add(&self, _: &NewMember) -> Result<MemberId, MembersError> {
            unimplemented!()
        }
        fn update(&self, _: &Member) -> Result<Member, MembersError> {
            unimplemented!()
        }
        fn remove(&self, _: MemberId) -> Result<bool, MembersError> {
            unimplemented!()
        }
        fn is_member(&self, _: u64) -> Result<bool, MembersError> {
            unimplemented!()
        }
    }

    impl MemberGrants for Fake {
        fn for_user(&self, user: u64) -> Result<Vec<Grant>, MembersError> {
            Ok(self
                .grants
                .borrow()
                .iter()
                .filter(|g| g.user == user)
                .cloned()
                .collect())
        }
        fn for_member(&self, _: MemberId) -> Result<Vec<Grant>, MembersError> {
            unimplemented!()
        }
        fn get(&self, _: u64, _: MemberId) -> Result<Option<Grant>, MembersError> {
            unimplemented!()
        }
        fn put(&self, _: &Grant) -> Result<Grant, MembersError> {
            unimplemented!()
        }
        fn remove(&self, _: u64, _: MemberId) -> Result<bool, MembersError> {
            unimplemented!()
        }
    }

    fn member(id: u64, network: bool, connection: Connection) -> Member {
        Member {
            id: MemberId::new(id).unwrap(),
            installation: InstallationId::parse(&format!("00000000-0000-4000-8000-{id:012}"))
                .unwrap(),
            name: format!("M{id}"),
            home: format!("https://member{id}.test/"),
            site_url: format!("https://member{id}.test/"),
            network: network.then(|| NetworkFacts {
                subdomain_install: false,
                domain: "member.test".into(),
                path: "/".into(),
                site_id: 1,
                blog_id: 1,
            }),
            connection,
            revision: 1,
        }
    }

    fn database(access: Access) -> Connection {
        Connection::Database(DatabaseConnection {
            host: "db.internal".into(),
            database: "m".into(),
            user: "u".into(),
            table_prefix: "wp_".into(),
            charset: None,
            collate: None,
            access,
        })
    }

    fn grant(user: u64, member: u64, read_only: bool) -> Grant {
        Grant {
            user,
            member: MemberId::new(member).unwrap(),
            role: None,
            local_login: None,
            read_only,
            revision: 1,
        }
    }

    fn adapter() -> (Rc<Fake>, HubMemberSites) {
        let fake = Rc::new(Fake::default());
        fake.members.borrow_mut().extend([
            member(20, false, database(Access::ReadWrite)),
            member(22, false, database(Access::ReadOnly)),
            member(25, true, database(Access::ReadWrite)),
            member(
                31,
                false,
                Connection::Token(TokenConnection {
                    admin_api: "https://member31.test".into(),
                    rest_root: "/wp-json/".into(),
                }),
            ),
        ]);
        let sites = HubMemberSites {
            registry: fake.clone(),
            grants: fake.clone(),
        };
        (fake, sites)
    }

    const BASE: &str = "https://hub.test/wp-json/ss-admin-api/v1/";

    fn rows(
        sites: &HubMemberSites,
        user: u64,
        super_admin: bool,
    ) -> Vec<(u64, &'static str, &'static str)> {
        sites
            .visible_to(user, super_admin, BASE)
            .unwrap()
            .iter()
            .map(|m| (m.id, m.kind, m.access))
            .collect()
    }

    #[test]
    fn a_super_admin_sees_every_member_by_id() {
        let (_, sites) = adapter();
        assert_eq!(
            rows(&sites, 7, true),
            [
                (20, "installation", "read-write"),
                (22, "installation", "read-only"),
                (25, "network", "read-write"),
                (31, "token", "token"),
            ]
        );
        let all = sites.visible_to(7, true, BASE).unwrap();
        assert_eq!(all[0].admin_root, format!("{BASE}sites/20/"));
        assert_eq!(all[0].rest_root, "https://member20.test/wp-json/");
        assert_eq!(all[3].rest_root, "https://member31.test/wp-json/");
    }

    #[test]
    fn other_users_see_only_their_grants_and_read_only_narrows() {
        let (fake, sites) = adapter();
        fake.grants.borrow_mut().extend([
            grant(9, 20, true),
            grant(9, 31, true),
            grant(9, 22, false),
            grant(7, 25, true),
        ]);
        assert_eq!(
            rows(&sites, 9, false),
            [
                (20, "installation", "read-only"),
                (22, "installation", "read-only"),
                (31, "token", "token"),
            ]
        );
        assert!(rows(&sites, 8, false).is_empty());
        // A super admin's own read-only grant narrows them on that member.
        assert_eq!(rows(&sites, 7, true)[2], (25, "network", "read-only"));
    }

    #[test]
    fn store_errors_map_to_unavailable_or_failed() {
        let (fake, sites) = adapter();
        *fake.failure.borrow_mut() = Some(MembersError::Unavailable { area: "members" });
        assert_eq!(
            sites.visible_to(7, true, BASE),
            Err(MemberSitesError::Unavailable { area: "members" })
        );
        *fake.failure.borrow_mut() = Some(MembersError::Storage("x"));
        assert_eq!(
            sites.visible_to(7, true, BASE),
            Err(MemberSitesError::Failed)
        );
    }
}

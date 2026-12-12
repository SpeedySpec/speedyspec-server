//! The hub worker's side of the runtime front's admit: the front key from the worker's environment, the front proof
//! read from the request's params and checked, and the front's routes (`member-admit`, `member-launch`,
//! `member-link`) over the members ports.
//!
//! A token member's call the admit route forwards itself, over https ([`UreqRemoteAdminApi`]), under the member root
//! and with the query the front sent.
//!
//! On a request an API token authenticated, the admit route holds the request to the token's scopes
//! ([`crate::request_token_scopes`]) against the site and the hub's own admin route that serves the forwarded path
//! (found by an [`AdminRouter`] over the app's route registry).
//!
//! The front signs a proof (`Hs256` under [`FRONT_PROOF_CONTEXT`], claims [`ProofClaims`]: `iat`, `jti`, a purpose
//! and its target) with the key it gave this worker, and sends it in [`FRONT_PROOF_PARAM`], a param the front strips
//! from every client request. A proof is good for `PROOF_TTL_SECS` after its `iat` (and up to `PROOF_LEEWAY_SECS`
//! before it, for clock steps), for the one route and target it names. A `jti` is not remembered: a proof never
//! leaves the front's private sockets, the hub's workers share nothing, and a proof's purpose and target keep a
//! replay to the very request it was made for.
//!
//! The launch route seals the member's password to the front ([`seal_launch_secret`]): `Sealer` under
//! [`LAUNCH_SEAL_CONTEXT`] from the front key, so a hub plugin that sees the REST response sees only ciphertext.
//!
//! Patterns: Adapter ([`PhpFrontRequest`]: the members crate's `FrontRequest` port over `$_SERVER`), Registrar (the
//! front's routes, over ports resolved as each request starts).

use std::rc::Rc;
use std::time::{SystemTime, UNIX_EPOCH};

use speedyspec_admin::{AdminRouter, optional_port};
use speedyspec_admin_contracts::{Registrar, RouteRegistry};
use speedyspec_admin_members::{
    AdmitService, FrontPorts, FrontRequest, HmacAssertionSigner, MembersStore, RemoteAdminApi,
    ScopedAssertionSigner, Viewer, front_registrar,
};
use speedyspec_admin_members_contracts::InstallationId;
use speedyspec_admin_members_http::UreqRemoteAdminApi;
use speedyspec_container::Container;
use speedyspec_front_wire::{
    ADMIT_PARAM, FRONT_KEY_ENV, FRONT_PROOF_PARAM, MAX_PROOF_LEN, MEMBER_BLOG_PARAM,
    MEMBER_ROOT_PARAM, ProofClaims, rest_origin,
};
use speedyspec_hooks::Value;
use speedyspec_jws::{FRONT_PROOF_CONTEXT, Hs256, LAUNCH_SEAL_CONTEXT, Sealer};
use speedyspec_wp_sites_contracts::{MySites, keys::MY_SITES};
use zeroize::Zeroizing;

use crate::wp::{call, text_of, truthy};

/// The front key's length, in bytes.
const FRONT_KEY_LEN: usize = 32;

/// The key the front gave this worker: zeroized on drop, never shown.
pub struct FrontKey(Zeroizing<Vec<u8>>);

impl FrontKey {
    /// The key's bytes.
    pub fn bytes(&self) -> &[u8] {
        &self.0
    }
}

impl std::fmt::Debug for FrontKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("FrontKey(<redacted>)")
    }
}

/// The front key from `env`'s [`FRONT_KEY_ENV`]: `None` when it is unset or empty (no front started this worker).
///
/// # Errors
///
/// A message naming the variable, never its value, when it is not 64 hex characters.
pub fn front_key_from_env(env: &[(String, String)]) -> Result<Option<FrontKey>, String> {
    Ok(hex_key_from_env(env, FRONT_KEY_ENV)?.map(FrontKey))
}

/// The 32-byte key `env`'s `name` holds as 64 hex characters, zeroized on drop: `None` when it is unset or empty.
///
/// # Errors
///
/// A message naming the variable, never its value, when it is not 64 hex characters.
pub(crate) fn hex_key_from_env(
    env: &[(String, String)],
    name: &str,
) -> Result<Option<Zeroizing<Vec<u8>>>, String> {
    let Some((_, hex)) = env.iter().rev().find(|(k, v)| k == name && !v.is_empty()) else {
        return Ok(None);
    };
    let refused = || format!("{name} must be {} hex characters", FRONT_KEY_LEN * 2);
    if hex.len() != FRONT_KEY_LEN * 2 {
        return Err(refused());
    }
    let mut key = Zeroizing::new(Vec::with_capacity(FRONT_KEY_LEN));
    for pair in hex.as_bytes().chunks(2) {
        let digit = |b: u8| char::from(b).to_digit(16);
        match (digit(pair[0]), digit(pair[1])) {
            (Some(high), Some(low)) => key.push((high * 16 + low) as u8),
            _ => return Err(refused()),
        }
    }
    Ok(Some(key))
}

/// The claims of `token`, when it is a proof signed under `key` and fresh at `now` (Unix seconds).
pub fn verify_proof(key: &FrontKey, token: &str, now: i64) -> Option<ProofClaims> {
    Hs256::derive(key.bytes(), FRONT_PROOF_CONTEXT)
        .verify::<ProofClaims>(token, MAX_PROOF_LEN)
        .ok()
        .filter(|claims| claims.fresh_at(now))
}

/// `secret` sealed to the front under `key` with `associated` bound to it (the launch answer's password).
pub fn seal_launch_secret(key: &FrontKey, secret: &[u8], associated: &[u8]) -> Option<String> {
    Sealer::derive(key.bytes(), LAUNCH_SEAL_CONTEXT)
        .seal(secret, associated)
        .ok()
}

/// Unix seconds now.
fn now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_secs()).unwrap_or(i64::MAX))
}

/// A `$_SERVER` entry, read through the compiler so the JIT `$_SERVER` is filled.
fn server_var(name: &str) -> Option<String> {
    let code = format!("return $_SERVER['{name}'] ?? null;");
    match speedyspec_php::eval("speedyspec://admin/front", &code) {
        Ok(Value::Str(value)) => Some(value),
        _ => None,
    }
}

/// [`FrontRequest`] over the request's `$_SERVER` (Adapter).
pub struct PhpFrontRequest {
    key: Rc<FrontKey>,
}

impl FrontRequest for PhpFrontRequest {
    fn proof(&self) -> Option<ProofClaims> {
        verify_proof(&self.key, &server_var(FRONT_PROOF_PARAM)?, now())
    }

    fn admitting(&self) -> bool {
        server_var(ADMIT_PARAM).as_deref() == Some("1")
    }

    fn member_blog(&self) -> Option<u64> {
        let blog = server_var(MEMBER_BLOG_PARAM)?;
        speedyspec_admin_members_contracts::MemberId::parse(&blog)
            .ok()
            .map(speedyspec_admin_members_contracts::MemberId::get)
    }

    fn admin_base(&self) -> Option<String> {
        crate::hosting::request_admin_base()
    }

    fn member_root(&self) -> Option<String> {
        server_var(MEMBER_ROOT_PARAM)
    }

    fn query(&self) -> String {
        server_var("QUERY_STRING").unwrap_or_default()
    }

    fn seal(&self, secret: &[u8], associated: &[u8]) -> Option<String> {
        seal_launch_secret(&self.key, secret, associated)
    }
}

/// The hub user `user` as a [`Viewer`], from WordPress's `get_userdata()` and `is_super_admin()`.
fn viewer(user: u64) -> Option<Viewer> {
    let id = i64::try_from(user).ok()?;
    let code = format!(
        "$u = function_exists('get_userdata') ? get_userdata({id}) : false; return $u ? array((string) $u->user_login, (string) $u->user_email, (string) $u->display_name) : null;"
    );
    let Ok(Value::Array(items)) = speedyspec_php::eval("speedyspec://admin/viewer", &code) else {
        return None;
    };
    let field = |i: usize| items.get(i).map(|(_, v)| text_of(v)).unwrap_or_default();
    let super_admin = call("is_super_admin", &[Value::Int(id)]).is_ok_and(|v| truthy(&v));
    Some(Viewer {
        user,
        super_admin,
        login: field(0),
        email: field(1),
        display_name: field(2),
    })
}

/// The front's routes, over the ports bound as each request starts. `key` is `None` when no front started this
/// worker; `hub` is the hub's own installation id, without which nothing is admitted (501 area `members`). `routes`
/// is the app's route registry, whose route serving a forwarded path the admit route holds a token request to.
pub(crate) fn registrar(
    container: Rc<Container>,
    key: Option<Rc<FrontKey>>,
    hub: Option<InstallationId>,
    routes: Rc<dyn RouteRegistry>,
) -> Registrar {
    let remote: Rc<dyn RemoteAdminApi> = Rc::new(UreqRemoteAdminApi::new());
    let router = Rc::new(AdminRouter::new(routes));
    Rc::new(move |pages, routes| {
        let store = crate::members::store(&container);
        let admit = match (&store, &key, hub) {
            (Some(store), Some(key), Some(hub)) => Some(admit_service(&container, store, key, hub)),
            _ => None,
        };
        let ports = FrontPorts {
            front: key
                .clone()
                .map(|key| -> Rc<dyn FrontRequest> { Rc::new(PhpFrontRequest { key }) }),
            store,
            admit,
            viewer: Rc::new(viewer),
            rest_origin: Rc::new(hub_rest_origin),
            remote: remote.clone(),
            token_scopes: Rc::new(crate::auth::request_token_scopes),
            route_name: {
                let router = router.clone();
                Rc::new(move |method, path| {
                    router
                        .find(method, path)
                        .map(|found| found.route.name.as_str().to_owned())
                })
            },
        };
        front_registrar(ports)(pages, routes);
    })
}

/// The origin of the hub's `rest_url()` (WordPress builds it from `home`), when it is a plain origin.
fn hub_rest_origin() -> Option<String> {
    let url = crate::wp::call("rest_url", &[]).ok()?;
    rest_origin(&crate::wp::text_of(&url))
}

fn admit_service(
    container: &Container,
    store: &MembersStore,
    key: &FrontKey,
    hub: InstallationId,
) -> AdmitService {
    let signer: Rc<dyn ScopedAssertionSigner> = Rc::new(HmacAssertionSigner::new(key.bytes(), hub));
    AdmitService::new(
        store.registry.clone(),
        store.grants.clone(),
        store.links.clone(),
        signer,
        optional_port::<dyn MySites>(container, MY_SITES)
            .ok()
            .flatten(),
        hub,
        Rc::new(now),
    )
}

#[cfg(test)]
mod tests {
    use speedyspec_front_wire::Purpose;

    use super::*;

    fn key(byte: u8) -> FrontKey {
        FrontKey(Zeroizing::new(vec![byte; FRONT_KEY_LEN]))
    }

    fn proof(key: &FrontKey, iat: i64) -> String {
        Hs256::derive(key.bytes(), FRONT_PROOF_CONTEXT).sign(&ProofClaims {
            iat,
            jti: "abc".into(),
            purpose: Purpose::Launch,
            site: 12,
            user: None,
        })
    }

    #[test]
    fn a_fresh_proof_under_the_key_verifies_with_its_claims() {
        let k = key(7);
        let claims = verify_proof(&k, &proof(&k, 1000), 1000).unwrap();
        assert!(claims.is_for(Purpose::Launch, 12, None));
        assert!(verify_proof(&k, &proof(&k, 1000), 1030).is_some());
        assert!(verify_proof(&k, &proof(&k, 1005), 1000).is_some());
    }

    #[test]
    fn an_old_early_foreign_or_purposeless_proof_does_not() {
        let k = key(7);
        assert!(verify_proof(&k, &proof(&k, 1000), 1031).is_none());
        assert!(verify_proof(&k, &proof(&k, 1006), 1000).is_none());
        assert!(verify_proof(&k, &proof(&key(8), 1000), 1000).is_none());
        assert!(verify_proof(&k, "", 1000).is_none());
        // A token for another purpose under the same key.
        let other = Hs256::derive(k.bytes(), speedyspec_jws::ASSERTION_CONTEXT).sign(
            &serde_json::json!({ "iat": 1000, "jti": "abc", "purpose": "launch", "site": 12 }),
        );
        assert!(verify_proof(&k, &other, 1000).is_none());
        // The proof of before P31, with no purpose and no site.
        let bare = Hs256::derive(k.bytes(), FRONT_PROOF_CONTEXT)
            .sign(&serde_json::json!({ "iat": 1000, "jti": "abc" }));
        assert!(verify_proof(&k, &bare, 1000).is_none());
    }

    #[test]
    fn the_launch_secret_opens_under_the_front_key_and_its_associated_data_only() {
        let k = key(7);
        let sealed = seal_launch_secret(&k, b"pw", b"ad").unwrap();
        assert!(!sealed.contains("pw"));
        let opener = Sealer::derive(k.bytes(), LAUNCH_SEAL_CONTEXT);
        assert_eq!(opener.open(&sealed, b"ad").unwrap().as_slice(), b"pw");
        assert!(opener.open(&sealed, b"other").is_err());
        assert!(
            Sealer::derive(k.bytes(), FRONT_PROOF_CONTEXT)
                .open(&sealed, b"ad")
                .is_err()
        );
    }

    #[test]
    fn the_key_is_64_hex_characters_and_never_echoed() {
        let env = |v: &str| vec![(FRONT_KEY_ENV.to_string(), v.to_string())];
        assert!(front_key_from_env(&[]).unwrap().is_none());
        assert!(front_key_from_env(&env("")).unwrap().is_none());
        let good = "0f".repeat(32);
        assert_eq!(
            front_key_from_env(&env(&good)).unwrap().unwrap().bytes(),
            [0x0f; 32]
        );
        for bad in ["zz".repeat(32), "0f".repeat(31), "0f".repeat(33)] {
            let err = front_key_from_env(&env(&bad)).unwrap_err();
            assert!(err.contains(FRONT_KEY_ENV) && !err.contains(&bad), "{err}");
        }
        let shown = format!("{:?}", front_key_from_env(&env(&good)).unwrap().unwrap());
        assert_eq!(shown, "FrontKey(<redacted>)");
    }
}

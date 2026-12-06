//! The hub worker's side of the runtime front's admit: the front key from the worker's environment, the front proof
//! read from the request's params and checked, and the front's routes (`member-admit`, `member-launch`,
//! `member-link`) over the members ports.
//!
//! The front signs a proof (`Hs256` under [`FRONT_PROOF_CONTEXT`], claims `{iat, jti}`) with the key it gave this
//! worker, and sends it in `SPEEDYSPEC_FRONT_PROOF`, a param the front strips from every client request. A proof is
//! good for [`PROOF_TTL_SECS`] after its `iat` (and up to [`PROOF_LEEWAY_SECS`] before it, for clock steps). A `jti`
//! is not remembered: a proof never leaves the front's private sockets, and the hub's workers share nothing.
//!
//! Patterns: Adapter ([`PhpFrontRequest`]: the members crate's `FrontRequest` port over `$_SERVER`), Registrar (the
//! front's routes, over ports resolved as each request starts).

use std::rc::Rc;
use std::time::{SystemTime, UNIX_EPOCH};

use serde::Deserialize;
use speedyspec_admin::optional_port;
use speedyspec_admin_contracts::Registrar;
use speedyspec_admin_members::{
    AdmitService, FrontPorts, FrontRequest, HmacAssertionSigner, MembersStore, Viewer,
    front_registrar,
};
use speedyspec_admin_members_contracts::{AssertionSigner, InstallationId};
use speedyspec_container::Container;
use speedyspec_hooks::Value;
use speedyspec_jws::{FRONT_PROOF_CONTEXT, Hs256};
use speedyspec_wp_sites_contracts::{MySites, keys::MY_SITES};
use zeroize::Zeroizing;

use crate::wp::{call, text_of, truthy};

/// The worker environment variable that holds the front key, 64 hex characters.
pub const FRONT_KEY_ENV: &str = "SPEEDYSPEC_FRONT_KEY";
/// The param that carries the front's proof.
pub const FRONT_PROOF_PARAM: &str = "SPEEDYSPEC_FRONT_PROOF";
/// The param that marks the front's admit request.
pub const ADMIT_PARAM: &str = "SPEEDYSPEC_ADMIT";
/// The param that names the addressed blog of a connected network.
pub const MEMBER_BLOG_PARAM: &str = "SPEEDYSPEC_MEMBER_BLOG";
/// How long a proof is good for after it was issued, in seconds.
pub const PROOF_TTL_SECS: i64 = 30;
/// How far ahead of this worker's clock a proof may be issued, in seconds.
pub const PROOF_LEEWAY_SECS: i64 = 5;
/// The longest proof read.
const MAX_PROOF_LEN: usize = 512;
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
    let Some((_, hex)) = env
        .iter()
        .rev()
        .find(|(k, v)| k == FRONT_KEY_ENV && !v.is_empty())
    else {
        return Ok(None);
    };
    let refused = || {
        format!(
            "{FRONT_KEY_ENV} must be {} hex characters",
            FRONT_KEY_LEN * 2
        )
    };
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
    Ok(Some(FrontKey(key)))
}

/// The proof's claims.
#[derive(Deserialize)]
struct ProofClaims {
    iat: i64,
    /// Required, though not remembered (see the module's note).
    #[serde(rename = "jti")]
    _jti: String,
}

/// Whether `token` is a proof signed under `key` and fresh at `now` (Unix seconds).
pub fn verify_proof(key: &FrontKey, token: &str, now: i64) -> bool {
    let Ok(claims) =
        Hs256::derive(key.bytes(), FRONT_PROOF_CONTEXT).verify::<ProofClaims>(token, MAX_PROOF_LEN)
    else {
        return false;
    };
    claims.iat <= now + PROOF_LEEWAY_SECS && now - claims.iat <= PROOF_TTL_SECS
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
    fn proven(&self) -> bool {
        server_var(FRONT_PROOF_PARAM).is_some_and(|proof| verify_proof(&self.key, &proof, now()))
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
/// worker; `hub` is the hub's own installation id, without which nothing is admitted (501 area `members`).
pub(crate) fn registrar(
    container: Rc<Container>,
    key: Option<Rc<FrontKey>>,
    hub: Option<InstallationId>,
) -> Registrar {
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
        };
        front_registrar(ports)(pages, routes);
    })
}

fn admit_service(
    container: &Container,
    store: &MembersStore,
    key: &FrontKey,
    hub: InstallationId,
) -> AdmitService {
    let signer: Rc<dyn AssertionSigner> = Rc::new(HmacAssertionSigner::new(key.bytes(), hub));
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
    use super::*;

    fn key(byte: u8) -> FrontKey {
        FrontKey(Zeroizing::new(vec![byte; FRONT_KEY_LEN]))
    }

    fn proof(key: &FrontKey, iat: i64) -> String {
        Hs256::derive(key.bytes(), FRONT_PROOF_CONTEXT)
            .sign(&serde_json::json!({ "iat": iat, "jti": "abc" }))
    }

    #[test]
    fn a_fresh_proof_under_the_key_verifies() {
        let k = key(7);
        assert!(verify_proof(&k, &proof(&k, 1000), 1000));
        assert!(verify_proof(&k, &proof(&k, 1000), 1030));
        assert!(verify_proof(&k, &proof(&k, 1005), 1000));
    }

    #[test]
    fn an_old_early_or_foreign_proof_does_not() {
        let k = key(7);
        assert!(!verify_proof(&k, &proof(&k, 1000), 1031));
        assert!(!verify_proof(&k, &proof(&k, 1006), 1000));
        assert!(!verify_proof(&k, &proof(&key(8), 1000), 1000));
        assert!(!verify_proof(&k, "", 1000));
        // A token for another purpose under the same key.
        let other = Hs256::derive(k.bytes(), speedyspec_jws::ASSERTION_CONTEXT)
            .sign(&serde_json::json!({ "iat": 1000, "jti": "abc" }));
        assert!(!verify_proof(&k, &other, 1000));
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

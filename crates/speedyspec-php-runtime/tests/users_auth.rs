//! A worker signs people in across requests, as WordPress 7.2-RC2 does, with the users area's sessions and sign-in:
//!
//! - [`cookie_sign_in_round_trip`]: `wp_signon()` sends WordPress's cookies; sent back, they sign the user in on the
//!   next request; after `wp_logout()` the same cookies sign nobody in, since their session is gone.
//! - [`bearer_sign_in_round_trip`]: the admin API's `POST ss-admin-api/v1/session` answers a JWT, and a REST request
//!   with it as `Authorization: Bearer` is that user's. That needs `SessionTokensArea`'s tokens, bound only when
//!   `Authentication` is.
//! - [`revoked_session_refuses_bearer`]: after `wp_destroy_all_sessions()` the same bearer is refused with 401.
//! - [`spam_user_is_refused`]: on a network, `wp_signon()` refuses a user marked spam (`spammer_account`), so the
//!   area's `is_user_spammy()` call is bound, never the contracts' fail-open default.
//! - [`logged_in_cookie_alone_is_refused_in_admin`]: in the blog admin a valid `logged_in` cookie alone signs nobody
//!   in, as `wp_validate_logged_in_cookie()` refuses it there, so the area's `is_blog_admin()` call is bound.
//! - [`bare_boot_signs_in`]: in the admin API's role, where wp-settings.php never runs and nothing fires
//!   `muplugins_loaded`, `get_current_user_id()` answers without an error, and a cookie and a bearer still sign in:
//!   the users area defined the cookie constants as the request started.
//! - [`failed_sign_in_fails_closed`]: with load.php's `is_wp_error()` undeclared, a wrong password and an unknown user
//!   are still refused: no cookies, `wp_login_failed` fired and `wp_login` not.
//!
//! The fixture is `tests/fixtures/users-auth-app/`, over MySQL (`SPEEDYSPEC_TEST_MYSQL_URL`, each test under its own
//! table prefix), with the Secrets API sealing the keys in the options storage under a fixed master key, so one
//! request's cookies verify in the next.
//!
//! No assertion message here holds a cookie, a token, a password or a `Set-Cookie` line: a failure reports only the
//! step, its status, and the ids, codes and booleans the fixture answered.

mod support;

use std::collections::BTreeMap;
use std::path::PathBuf;

use support::{Answer, Worker, mysql_env, spawn};

/// The Secrets API's master key: fixed, so the keys a worker seals open in its next request.
const MASTER_KEY: &str = "AAECAwQFBgcICQoLDA0ODxAREhMUFRYXGBkaGxwdHh8=";

fn fixture() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/users-auth-app")
}

/// The test MySQL under `prefix`, with the keys sealed in the options storage; `extra` added.
fn env(prefix: &str, extra: &[(&str, &str)]) -> Option<Vec<(String, String)>> {
    let mut env = mysql_env(prefix)?;
    env.push(("SPEEDYSPEC_SECRETS_STORAGE".into(), "options".into()));
    env.push(("SPEEDYSPEC_SECRETS_KEY".into(), MASTER_KEY.into()));
    env.extend(extra.iter().map(|(k, v)| (k.to_string(), v.to_string())));
    Some(env)
}

/// The cookies a browser keeps: name to value, as the `Set-Cookie` lines gave them. Never printed.
#[derive(Default, Clone)]
struct Jar(BTreeMap<String, String>);

impl Jar {
    /// Takes every `Set-Cookie` the answer sent: a later line for a name replaces an earlier one.
    fn take(&mut self, answer: &Answer) -> usize {
        let mut taken = 0;
        for line in answer.headers() {
            let Some((name, rest)) = line.split_once(':') else {
                continue;
            };
            if !name.trim().eq_ignore_ascii_case("set-cookie") {
                continue;
            }
            let pair = rest.trim().split(';').next().unwrap_or_default();
            if let Some((name, value)) = pair.split_once('=') {
                self.0.insert(name.to_owned(), value.to_owned());
                taken += 1;
            }
        }
        taken
    }

    /// The names held, which are not secret (`wordpress_logged_in_{COOKIEHASH}` and the like).
    fn names(&self) -> Vec<&str> {
        self.0.keys().map(String::as_str).collect()
    }

    /// The `Cookie` header a browser sends back.
    fn header(&self) -> String {
        self.0
            .iter()
            .map(|(name, value)| format!("{name}={value}"))
            .collect::<Vec<_>>()
            .join("; ")
    }
}

/// One step of the fixture: `method` with `query` and `extra` params. Its status and JSON answer; a failure shows
/// only the step, the status and the answer's error fields, never the head (it holds `Set-Cookie`) or a token.
async fn step(
    worker: &Worker,
    method: &str,
    query: &str,
    extra: &[(&str, &str)],
) -> (Answer, serde_json::Value) {
    let script = fixture().join("index.php");
    let mut params = vec![("QUERY_STRING", query)];
    params.extend_from_slice(extra);
    let answer = worker.request(method, &script, "/", &params).await;
    let state: serde_json::Value = serde_json::from_str(answer.body()).unwrap_or_else(|_| {
        // The body is not JSON: PHP failed. Only the stderr records are shown, never the answer.
        let errors: Vec<String> = answer
            .stderr
            .iter()
            .map(|b| String::from_utf8_lossy(b).into_owned())
            .collect();
        panic!(
            "{query}: status {}, no JSON answer: {errors:?}",
            answer.status()
        )
    });
    assert!(
        answer.status() == 200,
        "{query}: status {}: {}",
        answer.status(),
        shown(&state)
    );
    (answer, state)
}

/// What a failure may show of a step's answer: everything but `token`.
fn shown(state: &serde_json::Value) -> serde_json::Value {
    let mut state = state.clone();
    if let Some(object) = state.as_object_mut()
        && object.get("token").is_some_and(|t| !t.is_null())
    {
        object.insert("token".into(), "{token}".into());
    }
    state
}

/// A worker over the fixture with a seeded site.
struct Site {
    worker: Worker,
    /// `guide_signer`'s id.
    signer: i64,
    /// `guide_spammer`'s id, on a network.
    spammer: i64,
    /// `AUTH_COOKIE`'s name.
    auth: String,
    /// `LOGGED_IN_COOKIE`'s name.
    logged_in: String,
    _dir: tempfile::TempDir,
}

async fn seeded(prefix: &str, extra: &[(&str, &str)], ms: bool) -> Option<Site> {
    let env = env(prefix, extra)?;
    let dir = tempfile::tempdir().unwrap();
    let mut worker = spawn(dir.path(), &fixture(), None, &env);
    worker.ready().await;
    let query = if ms { "step=seed&ms=1" } else { "step=seed" };
    let (_, seed) = step(&worker, "GET", query, &[]).await;
    assert!(
        seed["native"] == serde_json::json!(true),
        "wp_signon() is not the users area's: {seed}"
    );
    let signer = seed["signer"].as_i64().unwrap_or_default();
    assert!(signer > 0, "the fixture made no user: {seed}");
    let text = |key: &str| seed[key].as_str().unwrap_or_default().to_owned();
    Some(Site {
        signer,
        spammer: seed["spammer"].as_i64().unwrap_or_default(),
        auth: text("auth"),
        logged_in: text("logged_in"),
        worker,
        _dir: dir,
    })
}

/// `wp_signon()` for `login` in a POST: the cookies it sent, and what it answered.
async fn sign_on(worker: &Worker, login: &str, ms: bool) -> (Jar, serde_json::Value) {
    sign_on_with(worker, login, if ms { "&ms=1" } else { "" }).await
}

/// `wp_signon()` for `login` in a POST, with `more` query: the cookies it sent, and what it answered.
async fn sign_on_with(worker: &Worker, login: &str, more: &str) -> (Jar, serde_json::Value) {
    let query = format!("step=signon&login={login}{more}");
    let (answer, state) = step(worker, "POST", &query, &[]).await;
    let mut jar = Jar::default();
    jar.take(&answer);
    (jar, state)
}

/// `get_current_user_id()` for a request carrying `cookie` (and `more` query).
async fn whoami(worker: &Worker, cookie: &str, more: &str) -> i64 {
    let query = format!("step=whoami{more}");
    let (_, state) = step(worker, "GET", &query, &[("HTTP_COOKIE", cookie)]).await;
    state["id"].as_i64().unwrap_or(-1)
}

#[tokio::test(flavor = "current_thread")]
async fn cookie_sign_in_round_trip() {
    let Some(site) = seeded("usersauthcookie_", &[], false).await else {
        println!("skip: SPEEDYSPEC_TEST_MYSQL_URL is not set");
        return;
    };
    let (worker, signer) = (&site.worker, site.signer);
    // Signed out before signing in.
    assert_eq!(whoami(worker, "", "").await, 0, "a request without cookies");
    let (jar, signed) = sign_on(worker, "guide_signer", false).await;
    assert!(
        signed["id"].as_i64() == Some(signer),
        "wp_signon() answered {signed}"
    );
    let names = jar.names();
    assert!(
        names.contains(&site.logged_in.as_str()) && names.contains(&site.auth.as_str()),
        "wp_signon() sent no auth and logged_in cookies: {names:?}"
    );
    let cookies = jar.header();
    // The cookies sign the user in on the next request, and the one after.
    assert_eq!(whoami(worker, &cookies, "").await, signer, "signed in");
    assert_eq!(
        whoami(worker, &cookies, "").await,
        signer,
        "still signed in"
    );
    // Signing out destroys the session the cookies name, and sends the clearing cookies.
    let (answer, out) = step(
        worker,
        "GET",
        "step=logout",
        &[("HTTP_COOKIE", cookies.as_str())],
    )
    .await;
    assert_eq!(
        out,
        serde_json::json!({ "before": signer, "after": 0 }),
        "wp_logout()"
    );
    let mut cleared = jar.clone();
    assert!(cleared.take(&answer) > 0, "wp_logout() sent no cookies");
    // The browser's cookies after signing out sign nobody in; nor do the old ones, replayed: their session is gone.
    assert_eq!(whoami(worker, &cleared.header(), "").await, 0, "cleared");
    assert_eq!(
        whoami(worker, &cookies, "").await,
        0,
        "replayed after sign-out"
    );
}

/// The admin API's sign-in for `guide_signer`: the JWT it answered, and the cookies it sent. Never printed.
async fn admin_session(worker: &Worker, signer: i64) -> (String, Jar) {
    let (answer, session) = step(worker, "POST", "step=session", &[]).await;
    assert!(
        session["status"] == 200 && session["user"].as_i64() == Some(signer),
        "POST ss-admin-api/v1/session: {}",
        shown(&session)
    );
    let token = session["token"].as_str().unwrap_or_default().to_owned();
    assert!(token.split('.').count() == 3, "the session answered no JWT");
    let mut jar = Jar::default();
    jar.take(&answer);
    (token, jar)
}

/// A REST request carrying `bearer`: the current user, and what `rest_authentication_errors` answered.
async fn rest_with(worker: &Worker, bearer: &str) -> (i64, serde_json::Value) {
    let authorization = format!("Bearer {bearer}");
    let (_, state) = step(
        worker,
        "GET",
        "step=whoami&rest=1",
        &[("HTTP_AUTHORIZATION", authorization.as_str())],
    )
    .await;
    (state["id"].as_i64().unwrap_or(-1), state["errors"].clone())
}

fn admin_env() -> [(&'static str, &'static str); 1] {
    [("SPEEDYSPEC_APP_ROLE", "admin-api")]
}

#[tokio::test(flavor = "current_thread")]
async fn bearer_sign_in_round_trip() {
    let Some(site) = seeded("usersauthbearer_", &admin_env(), false).await else {
        println!("skip: SPEEDYSPEC_TEST_MYSQL_URL is not set");
        return;
    };
    let (worker, signer) = (&site.worker, site.signer);
    let (token, jar) = admin_session(worker, signer).await;
    let (id, errors) = rest_with(worker, &token).await;
    assert_eq!(id, signer, "the bearer's user: errors {errors}");
    // A verified bearer answers true, so the cookie nonce check is skipped.
    assert_eq!(
        errors,
        serde_json::json!(true),
        "rest_authentication_errors"
    );
    // And again on the next request: the bearer is the session, not this worker's memory of it.
    assert_eq!(
        rest_with(worker, &token).await.0,
        signer,
        "the next request"
    );
    // Without the bearer, nobody.
    assert_eq!(whoami(worker, "", "&rest=1").await, 0, "no bearer");
    // The admin's carrier cookie (a same-site sign-in gets one) signs nobody in inside WordPress.
    let carrier = Jar(jar
        .0
        .iter()
        .filter(|(name, _)| name.starts_with("ss_admin_session_"))
        .map(|(n, v)| (n.clone(), v.clone()))
        .collect());
    assert_eq!(
        carrier.names().len(),
        1,
        "one carrier cookie: {:?}",
        jar.names()
    );
    let carrier = carrier.header();
    assert_eq!(whoami(worker, &carrier, "").await, 0, "carrier cookie");
    assert_eq!(
        whoami(worker, &carrier, "&rest=1").await,
        0,
        "carrier cookie, REST"
    );
}

#[tokio::test(flavor = "current_thread")]
async fn revoked_session_refuses_bearer() {
    let Some(site) = seeded("usersauthrevoke_", &admin_env(), false).await else {
        println!("skip: SPEEDYSPEC_TEST_MYSQL_URL is not set");
        return;
    };
    let (worker, signer) = (&site.worker, site.signer);
    let (token, _) = admin_session(worker, signer).await;
    assert_eq!(rest_with(worker, &token).await.0, signer, "before");
    let (_, destroyed) = step(worker, "GET", "step=destroy_all", &[]).await;
    assert_eq!(
        destroyed,
        serde_json::json!({ "sessions": 0 }),
        "wp_destroy_all_sessions()"
    );
    let (id, errors) = rest_with(worker, &token).await;
    assert_eq!(id, 0, "a revoked bearer's user");
    assert_eq!(
        errors,
        serde_json::json!(["ss_admin_invalid_session", 401]),
        "rest_authentication_errors"
    );
}

#[tokio::test(flavor = "current_thread")]
async fn spam_user_is_refused() {
    let Some(site) = seeded("usersauthspam_", &[], true).await else {
        println!("skip: SPEEDYSPEC_TEST_MYSQL_URL is not set");
        return;
    };
    let (worker, signer, spammer) = (&site.worker, site.signer, site.spammer);
    assert!(spammer > 0, "the fixture made no spammer");
    let (jar, refused) = sign_on(worker, "guide_spammer", true).await;
    assert_eq!(
        refused,
        serde_json::json!({ "id": 0, "code": "spammer_account", "wp_login": 0, "wp_login_failed": 1 }),
        "wp_signon() for a spammer"
    );
    assert!(
        jar.names().is_empty(),
        "a spammer was sent cookies: {:?}",
        jar.names()
    );
    // The control: on the same network, a user not marked spam signs in.
    let (jar, signed) = sign_on(worker, "guide_signer", true).await;
    assert!(
        signed["id"].as_i64() == Some(signer),
        "wp_signon() for the control answered {signed}"
    );
    assert!(!jar.names().is_empty(), "the control was sent no cookies");
}

#[tokio::test(flavor = "current_thread")]
async fn logged_in_cookie_alone_is_refused_in_admin() {
    let Some(site) = seeded("usersauthadmin_", &[], false).await else {
        println!("skip: SPEEDYSPEC_TEST_MYSQL_URL is not set");
        return;
    };
    let (worker, signer) = (&site.worker, site.signer);
    let (jar, signed) = sign_on(worker, "guide_signer", false).await;
    assert!(
        signed["id"].as_i64() == Some(signer),
        "wp_signon() answered {signed}"
    );
    let logged_in: Jar = Jar(jar
        .0
        .iter()
        .filter(|(name, _)| name.starts_with("wordpress_logged_in_"))
        .map(|(n, v)| (n.clone(), v.clone()))
        .collect());
    assert_eq!(logged_in.names().len(), 1, "one logged_in cookie");
    let cookie = logged_in.header();
    // On the front end the logged_in cookie signs the user in; in the blog admin it alone does not.
    assert_eq!(whoami(worker, &cookie, "").await, signer, "front end");
    assert_eq!(whoami(worker, &cookie, "&admin=1").await, 0, "blog admin");
    // The control: in the blog admin, the auth cookie does.
    assert_eq!(
        whoami(worker, &jar.header(), "&admin=1").await,
        signer,
        "blog admin with the auth cookie"
    );
}

/// The admin API's role, booted as it is: wp-settings.php never runs, so nothing fires `muplugins_loaded`.
fn bare_admin_env() -> [(&'static str, &'static str); 2] {
    [admin_env()[0], ("GUIDE_BARE_BOOT", "1")]
}

#[tokio::test(flavor = "current_thread")]
async fn bare_boot_signs_in() {
    let Some(site) = seeded("usersauthbare_", &bare_admin_env(), false).await else {
        println!("skip: SPEEDYSPEC_TEST_MYSQL_URL is not set");
        return;
    };
    let (worker, signer) = (&site.worker, site.signer);
    // No cookie: nobody, answered (step() fails on any PHP error, such as an undefined AUTH_COOKIE).
    assert_eq!(whoami(worker, "", "").await, 0, "a request without cookies");
    assert_eq!(
        whoami(worker, "", "&rest=1").await,
        0,
        "a REST request without cookies"
    );
    // A cookie sign-in: the cookies are WordPress's, and sign the user in on the next request.
    let (jar, signed) = sign_on(worker, "guide_signer", false).await;
    assert!(
        signed["id"].as_i64() == Some(signer) && signed["wp_login"] == 1,
        "wp_signon() answered {signed}"
    );
    let names = jar.names();
    assert!(
        names.iter().any(|n| n.starts_with("wordpress_logged_in_"))
            && names
                .iter()
                .any(|n| n.starts_with("wordpress_") && !n.starts_with("wordpress_logged_in_")),
        "wp_signon() sent no auth and logged_in cookies: {names:?}"
    );
    assert_eq!(
        whoami(worker, &jar.header(), "").await,
        signer,
        "signed in by cookie"
    );
    // A bearer sign-in.
    let (token, _) = admin_session(worker, signer).await;
    let (id, errors) = rest_with(worker, &token).await;
    assert_eq!(id, signer, "the bearer's user: errors {errors}");
    assert_eq!(
        errors,
        serde_json::json!(true),
        "rest_authentication_errors"
    );
}

#[tokio::test(flavor = "current_thread")]
async fn failed_sign_in_fails_closed() {
    let Some(site) = seeded("usersauthfailed_", &[("GUIDE_NO_IS_WP_ERROR", "1")], false).await
    else {
        println!("skip: SPEEDYSPEC_TEST_MYSQL_URL is not set");
        return;
    };
    let (worker, signer) = (&site.worker, site.signer);
    for (login, more, code) in [
        ("guide_signer", "&wrong=1", "incorrect_password"),
        ("guide_nobody", "", "invalid_username"),
    ] {
        let (jar, refused) = sign_on_with(worker, login, more).await;
        assert_eq!(
            refused,
            serde_json::json!({ "id": 0, "code": code, "wp_login": 0, "wp_login_failed": 1 }),
            "wp_signon() for {login}{more}"
        );
        assert!(
            jar.names().is_empty(),
            "{login}{more} was sent cookies: {:?}",
            jar.names()
        );
    }
    // The control: the right password signs in.
    let (jar, signed) = sign_on(worker, "guide_signer", false).await;
    assert_eq!(
        signed,
        serde_json::json!({ "id": signer, "code": null, "wp_login": 1, "wp_login_failed": 0 }),
        "wp_signon() for the control"
    );
    assert!(!jar.names().is_empty(), "the control was sent no cookies");
}

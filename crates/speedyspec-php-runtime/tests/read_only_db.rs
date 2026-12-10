//! A read-only worker's database session refuses writes (R3), over a real MySQL:
//!
//! - with `SPEEDYSPEC_DB_READ_ONLY` set, or as a connected installation's member worker whose connection is not
//!   read-write (`SPEEDYSPEC_MEMBER_ACCESS`), every session is opened read-only (`SET SESSION TRANSACTION READ ONLY`,
//!   read back), on connect, after each request's reset and after a reconnect, so `$wpdb`'s writes fail;
//! - on a read-write member worker, a read-only grant locks the session read-only once its assertion is verified,
//!   before the request's screen runs, and the request's end restores read-write for the next one (P41).
//!
//! Needs `SPEEDYSPEC_TEST_MYSQL_URL`; skipped without it.

mod support;

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use speedyspec_admin_members::{GRANT_APPLIED_META, HmacAssertionSigner, LINK_META, link_mark};
use speedyspec_admin_members_contracts::{
    AssertedAccess, AssertionClaims, AssertionSigner, EffectiveRole, InstallationId, MemberId,
};
use speedyspec_admin_php::INSTALLATION_ID_ENV;
use speedyspec_admin_rest::{APP_ROLE_ENV, MEMBER_ROLE};
use speedyspec_front_wire::{
    ASSERTION_PARAM, DB_READ_ONLY_ENV, HUB_INSTALLATION_ID_ENV, MEMBER_ACCESS_ENV,
    MEMBER_ASSERTION_KEY_ENV,
};
use speedyspec_jws::member_assertion_secret;
use support::{Answer, Worker, mysql_env, release, spawn};

const PREFIX: &str = "readonly_";
const HUB: &str = "00000000-0000-4000-8000-0000000000aa";
const MEMBER: &str = "00000000-0000-4000-8000-000000000001";
const FRONT_KEY: [u8; 32] = [0x5a; 32];
/// The hub user the assertions name; local user 1 is linked to it.
const HUB_USER: u64 = 7;

fn stubs() -> String {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/wordpress-stubs.php")
        .display()
        .to_string()
}

fn now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs() as i64
}

fn id(text: &str) -> InstallationId {
    InstallationId::parse(text).unwrap()
}

/// A probe script: `body` after WordPress's database setup, `$table` naming the probe table.
fn probe(body: &str) -> String {
    format!(
        r#"<?php
require {stubs:?};
if ( ! function_exists( 'get_locale' ) ) {{ function get_locale() {{ return 'en_US'; }} }}
if ( ! function_exists( 'is_multisite' ) ) {{ function is_multisite() {{ return false; }} }}
global $wpdb;
$wpdb->set_prefix( getenv( 'TABLE_PREFIX' ) );
wp_cache_init();
$table = $wpdb->prefix . 'read_only_probe';
{body}
"#,
        stubs = stubs(),
    )
}

/// A release whose `index.php` is the probe `body`.
fn script(dir: &Path, name: &str, body: &str) -> PathBuf {
    release(dir, name, &probe(body))
}

/// Another probe, `file`, in `release`: a worker runs only its own release's scripts, so every probe a test sends to
/// one worker lives in that worker's release.
fn add_script(release: &Path, file: &str, body: &str) -> PathBuf {
    let path = release.join(file);
    std::fs::write(&path, probe(body)).unwrap();
    path
}

/// The admin API route a member worker runs a plugin screen on. A member worker serves the admin API and nothing
/// else, so a probe reaches it as that screen, with the hub's assertion; any other path answers `rest_no_route`.
const SCREEN: &str = "/wp-json/ss-admin-api/v1/screens/acme";

/// Runs `script` on a member `worker` as the screen, under an assertion granting `access`.
async fn as_member(worker: &Worker, script: &Path, access: AssertedAccess) -> Answer {
    let assertion = assertion(access);
    worker
        .get_with(script, SCREEN, &[(ASSERTION_PARAM, &assertion)])
        .await
}

/// A probe that writes row `id` through wpdb and answers whether it was refused and whether the row is there.
fn write_probe(id: u32) -> String {
    format!(
        r#"$wrote = $wpdb->query( "INSERT INTO {{$table}} (id) VALUES ({id})" );
$rows = $wpdb->get_var( "SELECT COUNT(*) FROM {{$table}} WHERE id = {id}" );
echo $wrote === false ? 'refused' : 'wrote', '|', $rows;"#
    )
}

/// Empties the probe table and seeds local user 1, linked to the hub's user 7 with the editor grant already applied
/// (so signing in writes nothing), through a worker that may write.
async fn seed(env: &[(String, String)], dir: &Path) {
    let applied = format!(r#"{{"grv":1,"role":"editor","iat":{}}}"#, now() - 60);
    let mark = link_mark(&id(HUB), HUB_USER);
    let app = script(
        dir,
        "seed",
        &format!(
            r#"$wpdb->query( "CREATE TABLE IF NOT EXISTS {{$table}} (id int NOT NULL, PRIMARY KEY (id))" );
$wpdb->query( "DELETE FROM {{$table}}" );
$wpdb->query( "CREATE TABLE IF NOT EXISTS {{$wpdb->options}} (option_id bigint(20) unsigned NOT NULL auto_increment, option_name varchar(191) NOT NULL default '', option_value longtext NOT NULL, autoload varchar(20) NOT NULL default 'yes', PRIMARY KEY (option_id), UNIQUE KEY option_name (option_name), KEY autoload (autoload)) DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_unicode_520_ci" );
$wpdb->query( "CREATE TABLE IF NOT EXISTS {{$wpdb->users}} (ID bigint(20) unsigned NOT NULL auto_increment, user_login varchar(60) NOT NULL default '', user_pass varchar(255) NOT NULL default '', user_nicename varchar(50) NOT NULL default '', user_email varchar(100) NOT NULL default '', user_url varchar(100) NOT NULL default '', user_registered datetime NOT NULL default '0000-00-00 00:00:00', user_activation_key varchar(255) NOT NULL default '', user_status int(11) NOT NULL default '0', display_name varchar(250) NOT NULL default '', PRIMARY KEY (ID), KEY user_login_key (user_login), KEY user_nicename (user_nicename), KEY user_email (user_email)) DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_unicode_520_ci" );
$wpdb->query( "CREATE TABLE IF NOT EXISTS {{$wpdb->usermeta}} (umeta_id bigint(20) unsigned NOT NULL auto_increment, user_id bigint(20) unsigned NOT NULL default '0', meta_key varchar(255) default NULL, meta_value longtext, PRIMARY KEY (umeta_id), KEY user_id (user_id), KEY meta_key (meta_key(191))) DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_unicode_520_ci" );
$wpdb->query( "DELETE FROM {{$wpdb->users}}" );
$wpdb->query( "DELETE FROM {{$wpdb->usermeta}}" );
$wpdb->insert( $wpdb->users, array( 'ID' => 1, 'user_login' => 'alice', 'user_nicename' => 'alice', 'user_email' => 'alice@hub.test', 'user_registered' => '2026-01-01 00:00:00', 'display_name' => 'Alice' ) );
$wpdb->insert( $wpdb->usermeta, array( 'user_id' => 1, 'meta_key' => $wpdb->prefix . 'capabilities', 'meta_value' => serialize( array( 'editor' => true ) ) ) );
$wpdb->insert( $wpdb->usermeta, array( 'user_id' => 1, 'meta_key' => {link:?}, 'meta_value' => {mark:?} ) );
$wpdb->insert( $wpdb->usermeta, array( 'user_id' => 1, 'meta_key' => {applied_key:?}, 'meta_value' => {applied:?} ) );
echo 'seeded';"#,
            link = LINK_META,
            applied_key = GRANT_APPLIED_META,
        ),
    );
    let mut worker = spawn(dir, &app, None, env);
    worker.ready().await;
    let answer = worker.get(&app.join("index.php"), "/").await;
    assert_eq!(answer.body(), "seeded", "{}", answer.stdout);
}

/// A member worker's environment over `env`, its connection `access`.
fn member(env: &[(String, String)], access: &str) -> Vec<(String, String)> {
    let key: String = member_assertion_secret(&FRONT_KEY, MEMBER)
        .as_slice()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    let mut env = env.to_vec();
    env.extend(
        [
            (APP_ROLE_ENV, MEMBER_ROLE.to_string()),
            (INSTALLATION_ID_ENV, MEMBER.to_string()),
            (HUB_INSTALLATION_ID_ENV, HUB.to_string()),
            (MEMBER_ASSERTION_KEY_ENV, key),
            (MEMBER_ACCESS_ENV, access.to_string()),
        ]
        .map(|(k, v)| (k.to_string(), v)),
    );
    env
}

/// The hub's assertion for local user 1 (hub user 7, editor), with `access`.
fn assertion(access: AssertedAccess) -> String {
    static SENT: AtomicU32 = AtomicU32::new(0);
    let issued = now();
    HmacAssertionSigner::new(&FRONT_KEY, id(HUB))
        .sign(&AssertionClaims {
            hub: id(HUB),
            audience: id(MEMBER),
            hub_user: HUB_USER,
            member: MemberId::new(12).unwrap(),
            blog: None,
            local_user: Some(1),
            link: None,
            role: EffectiveRole::Role("editor".into()),
            access,
            grant_revision: 1,
            admin_base: None,
            issued,
            expires: issued + 30,
            id: format!("read-only-db-{}", SENT.fetch_add(1, Ordering::Relaxed)),
        })
        .unwrap()
}

#[tokio::test(flavor = "current_thread")]
async fn a_read_only_worker_cannot_write_through_wpdb() {
    let Some(env) = mysql_env(PREFIX) else {
        println!("skip: SPEEDYSPEC_TEST_MYSQL_URL is not set");
        return;
    };
    let dir = tempfile::tempdir().unwrap();
    seed(&env, dir.path()).await;
    let reader = script(dir.path(), "reader", &write_probe(7));
    let mut read_only = env.clone();
    read_only.push((DB_READ_ONLY_ENV.into(), "1".into()));
    let mut worker = spawn(dir.path(), &reader, None, &read_only);
    worker.ready().await;
    for _ in 0..2 {
        // Twice: the session stays read-only after the connection is reset between requests.
        let answer = worker.get(&reader.join("index.php"), "/").await;
        assert_eq!(answer.body(), "refused|0", "{}", answer.stdout);
    }
}

#[tokio::test(flavor = "current_thread")]
async fn a_read_only_member_connection_cannot_write_even_after_a_reconnect() {
    let Some(env) = mysql_env(PREFIX) else {
        println!("skip: SPEEDYSPEC_TEST_MYSQL_URL is not set");
        return;
    };
    let dir = tempfile::tempdir().unwrap();
    seed(&env, dir.path()).await;
    // The member-access path: no SPEEDYSPEC_DB_READ_ONLY, only the member's read-only connection.
    let env = member(&env, "read-only");
    assert!(!env.iter().any(|(k, _)| k == DB_READ_ONLY_ENV));
    let member_release = script(dir.path(), "member", &write_probe(8));
    let reader = member_release.join("index.php");
    // The worker's session ends under it (a failover, a timeout): the store reconnects on a later request.
    let killer = add_script(
        &member_release,
        "killer.php",
        r#"$wpdb->query( "KILL CONNECTION_ID()" ); echo 'killed';"#,
    );
    let mode = add_script(
        &member_release,
        "mode.php",
        r#"echo $wpdb->get_var( "SELECT @@session.transaction_read_only" ) ?? $wpdb->get_var( "SELECT @@session.tx_read_only" );"#,
    );
    let mut worker = spawn(dir.path(), &member_release, None, &env);
    worker.ready().await;
    // A read-write grant: only the connection's own access makes the session read-only.
    let rw = AssertedAccess::ReadWrite;
    let answer = as_member(&worker, &reader, rw).await;
    assert_eq!(answer.body(), "refused|0", "{}", answer.stdout);
    let answer = as_member(&worker, &killer, rw).await;
    assert!(answer.body().contains("killed"), "{}", answer.stdout);
    for _ in 0..2 {
        // Whichever session serves these, the replaced one included, is read-only.
        let answer = as_member(&worker, &reader, rw).await;
        assert_eq!(answer.body(), "refused|0", "{}", answer.stdout);
    }
    let answer = as_member(&worker, &mode, rw).await;
    assert_eq!(answer.body(), "1", "{}", answer.stdout);
}

#[tokio::test(flavor = "current_thread")]
async fn a_read_only_grant_on_a_read_write_member_locks_the_session_before_its_screen() {
    let Some(env) = mysql_env(PREFIX) else {
        println!("skip: SPEEDYSPEC_TEST_MYSQL_URL is not set");
        return;
    };
    let dir = tempfile::tempdir().unwrap();
    seed(&env, dir.path()).await;
    let env = member(&env, "read-write");
    // A plugin screen that writes on GET, run once WordPress knows the user (as `GET screens/{page}` runs it).
    let screen = |id: u32| {
        format!(
            "$user = apply_filters( 'determine_current_user', false );\necho $user, '|';\n{}",
            write_probe(id)
        )
    };
    let screens = script(dir.path(), "screens", &screen(9));
    let read_only = screens.join("index.php");
    let read_write = add_script(&screens, "screen-rw.php", &screen(10));
    let check = add_script(
        &screens,
        "check.php",
        r#"echo $wpdb->get_var( "SELECT COUNT(*) FROM {$table} WHERE id = 9" );"#,
    );
    let mut worker = spawn(dir.path(), &screens, None, &env);
    worker.ready().await;
    let answer = as_member(&worker, &read_only, AssertedAccess::ReadOnly).await;
    assert_eq!(answer.body(), "1|refused|0", "{}", answer.stdout);
    // The request's end restores the connection's own access mode: a read-write grant writes.
    let answer = as_member(&worker, &read_write, AssertedAccess::ReadWrite).await;
    assert_eq!(answer.body(), "1|wrote|1", "{}", answer.stdout);
    // And the read-only request's row never landed.
    let answer = as_member(&worker, &check, AssertedAccess::ReadWrite).await;
    assert_eq!(answer.body(), "0", "{}", answer.stdout);
}
